//! 对象存储连接与文件内容读写。
//!
//! 启动阶段用凭据建立 S3 客户端并校验桶可访问；`/readyz` 复用同一次列桶探测。
//! 文件内容按 SHA-256 内容寻址，键布局由本模块统一生成，上层不直接拼装对象键。

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::stream::BoxStream;
use lingsense_core::id::SnowflakeId;
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as ObjectPath;
use object_store::{ClientOptions, MultipartUpload, ObjectStore, ObjectStoreExt, PutPayload};

use crate::error::StoreError;

/// 探活前缀：不指向真实对象，避免每次就绪检查拉取桶内容。
const PROBE_PREFIX: &str = "__probe__";
/// 分片上传的缓冲阈值；S3 兼容实现要求除最后一片外不小于 5 MiB。
const UPLOAD_PART_SIZE: usize = 8 * 1024 * 1024;

/// MinIO/S3 对象存储连接句柄。
#[derive(Clone)]
pub struct BlobClient {
    store: Arc<dyn ObjectStore>,
    bucket: String,
}

impl BlobClient {
    /// 建立 S3 客户端并立即校验端点、凭据与桶。
    pub async fn connect(
        endpoint: &str,
        bucket: &str,
        access_key: &str,
        secret_key: &str,
        timeout: Duration,
    ) -> Result<Self, StoreError> {
        let endpoint = endpoint.trim_end_matches('/');
        // 本地 compose 走 HTTP；生产端点必须为 HTTPS，因此只对 http:// 端点显式放行。
        let options = ClientOptions::new()
            .with_allow_http(endpoint.starts_with("http://"))
            .with_timeout(timeout);
        let store = AmazonS3Builder::new()
            .with_endpoint(endpoint)
            .with_bucket_name(bucket)
            .with_access_key_id(access_key)
            .with_secret_access_key(secret_key)
            .with_client_options(options)
            .build()
            .map_err(blob_error)?;
        let client = Self {
            store: Arc::new(store),
            bucket: bucket.to_owned(),
        };
        match tokio::time::timeout(timeout, client.check()).await {
            Ok(result) => result?,
            Err(_) => {
                return Err(StoreError::Blob(format!(
                    "connecting to {endpoint} timed out after {timeout:?}"
                )));
            }
        }
        Ok(client)
    }

    /// 校验端点、凭据与桶：按探活前缀列一次对象，空结果也视为成功。
    pub async fn check(&self) -> Result<(), StoreError> {
        let mut objects = self.store.list(Some(&ObjectPath::from(PROBE_PREFIX)));
        match objects.next().await {
            None | Some(Ok(_)) => Ok(()),
            Some(Err(err)) => Err(StoreError::Blob(format!(
                "bucket {} is not accessible: {err}",
                self.bucket
            ))),
        }
    }

    /// 打开一个流式上传写入器；调用方写满缓冲区后由本模块自动分片。
    pub async fn writer(&self, key: &str) -> Result<BlobWriter, StoreError> {
        let location = ObjectPath::from(key);
        let upload = self
            .store
            .put_multipart(&location)
            .await
            .map_err(blob_error)?;
        Ok(BlobWriter {
            store: Arc::clone(&self.store),
            location,
            upload: Some(upload),
            buffer: Vec::with_capacity(UPLOAD_PART_SIZE),
            written: 0,
        })
    }

    /// 读取对象流；对象不存在时返回 [`StoreError::BlobNotFound`]。
    pub async fn download(&self, key: &str) -> Result<BlobDownload, StoreError> {
        let result = self
            .store
            .get(&ObjectPath::from(key))
            .await
            .map_err(blob_error)?;
        let size = result.meta.size;
        let stream = result
            .into_stream()
            .map(|item| item.map(|bytes| bytes.to_vec()).map_err(blob_error))
            .boxed();
        Ok(BlobDownload { size, stream })
    }

    /// 读取整个对象内容；声明大小或实际读取超过 `max_bytes` 时返回错误。
    pub async fn download_bytes(&self, key: &str, max_bytes: u64) -> Result<Vec<u8>, StoreError> {
        let download = self.download(key).await?;
        if download.size > max_bytes {
            return Err(StoreError::Blob(format!(
                "object {key} is {} bytes, exceeding limit {max_bytes}",
                download.size
            )));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(download.size).unwrap_or_default());
        let mut stream = download.stream;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if u64::try_from(bytes.len().saturating_add(chunk.len())).unwrap_or(u64::MAX)
                > max_bytes
            {
                return Err(StoreError::Blob(format!(
                    "object {key} exceeds size limit {max_bytes}"
                )));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    /// 服务端复制对象，用于上传落定后的内容寻址归档。
    pub async fn copy(&self, from: &str, to: &str) -> Result<(), StoreError> {
        self.store
            .copy(&ObjectPath::from(from), &ObjectPath::from(to))
            .await
            .map_err(blob_error)
    }

    /// 删除对象；对象已不存在视为成功。
    pub async fn delete(&self, key: &str) -> Result<(), StoreError> {
        match self.store.delete(&ObjectPath::from(key)).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(err) => Err(blob_error(err)),
        }
    }
}

/// 流式上传写入器：不足一个分片的尾部数据在 [`BlobWriter::finish`] 时提交。
pub struct BlobWriter {
    store: Arc<dyn ObjectStore>,
    location: ObjectPath,
    upload: Option<Box<dyn MultipartUpload>>,
    buffer: Vec<u8>,
    written: u64,
}

impl BlobWriter {
    /// 写入一段内容；累计到分片阈值时立即上传，内存占用不超过一个分片。
    pub async fn write(&mut self, chunk: &[u8]) -> Result<(), StoreError> {
        self.written = self
            .written
            .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        self.buffer.extend_from_slice(chunk);
        if self.buffer.len() >= UPLOAD_PART_SIZE {
            self.flush().await?;
        }
        Ok(())
    }

    /// 已写入的字节数。
    pub fn written(&self) -> u64 {
        self.written
    }

    /// 完成上传；空对象走单次 put，避免 S3 拒绝没有分片的 multipart。
    pub async fn finish(mut self) -> Result<(), StoreError> {
        let Some(mut upload) = self.upload.take() else {
            return Ok(());
        };
        if self.written == 0 {
            let _ = upload.abort().await;
            self.store
                .put(&self.location, PutPayload::new())
                .await
                .map_err(blob_error)?;
            return Ok(());
        }
        if !self.buffer.is_empty()
            && let Err(error) = upload
                .put_part(PutPayload::from(std::mem::take(&mut self.buffer)))
                .await
        {
            let _ = upload.abort().await;
            return Err(blob_error(error));
        }
        if let Err(error) = upload.complete().await {
            let _ = upload.abort().await;
            return Err(blob_error(error));
        }
        Ok(())
    }

    /// 放弃上传并尽力清理已提交的分片。
    pub async fn abort(mut self) {
        if let Some(mut upload) = self.upload.take() {
            let _ = upload.abort().await;
        }
    }

    /// 把缓冲内容作为一个分片提交；失败时尽力中止，避免残留分片。
    async fn flush(&mut self) -> Result<(), StoreError> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let payload = PutPayload::from(std::mem::take(&mut self.buffer));
        let result = match self.upload.as_mut() {
            Some(upload) => upload.put_part(payload).await,
            None => return Ok(()),
        };
        if let Err(error) = result {
            if let Some(mut upload) = self.upload.take() {
                let _ = upload.abort().await;
            }
            return Err(blob_error(error));
        }
        Ok(())
    }
}

/// 对象下载结果：大小与字节流；流错误统一为存储错误。
pub struct BlobDownload {
    /// 对象字节数。
    pub size: u64,
    /// 分块字节流。
    pub stream: BoxStream<'static, Result<Vec<u8>, StoreError>>,
}

/// 文件内容的最终对象键：`files/{workspace_id}/{hash 前两位}/{hash}`。
pub fn file_object_key(workspace_id: SnowflakeId, hash: &str) -> String {
    let shard = hash.get(..2).unwrap_or(hash);
    format!("files/{}/{shard}/{hash}", workspace_id.as_i64())
}

/// 上传过程中的临时对象键；落定后复制到最终键并删除。
pub fn pending_object_key(workspace_id: SnowflakeId, token: SnowflakeId) -> String {
    format!("files/{}/pending/{}", workspace_id.as_i64(), token.as_i64())
}

/// 把对象存储错误归一为存储层错误。
fn blob_error(error: object_store::Error) -> StoreError {
    match error {
        object_store::Error::NotFound { path, .. } => {
            StoreError::BlobNotFound(format!("object {path} does not exist"))
        }
        other => StoreError::Blob(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_keys_are_content_addressed_and_workspace_scoped() {
        let workspace = SnowflakeId::from_raw(4_190_209);
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            file_object_key(workspace, hash),
            "files/4190209/01/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
        assert_ne!(
            file_object_key(workspace, hash),
            file_object_key(SnowflakeId::from_raw(4_190_210), hash)
        );
    }

    #[test]
    fn pending_keys_are_unique_per_upload_token() {
        let workspace = SnowflakeId::from_raw(4_190_209);
        let first = pending_object_key(workspace, SnowflakeId::from_raw(1));
        let second = pending_object_key(workspace, SnowflakeId::from_raw(2));
        assert_ne!(first, second);
        assert!(first.starts_with("files/4190209/pending/"));
    }
}
