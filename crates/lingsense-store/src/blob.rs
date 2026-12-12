//! 对象存储连接。
//!
//! 启动阶段用凭据建立 S3 客户端并校验桶可访问；`/readyz` 复用同一次列桶探测。

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as ObjectPath;
use object_store::{ClientOptions, ObjectStore};

use crate::error::StoreError;

/// 探活前缀：不指向真实对象，避免每次就绪检查拉取桶内容。
const PROBE_PREFIX: &str = "__probe__";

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
            .map_err(|err| StoreError::Blob(err.to_string()))?;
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
}
