//! 对象存储端点探活。
//!
//! S02 只验证 MinIO 进程可达；S09 接入 `BlobStore` 后改为 `HEAD bucket` 并带凭据。

use std::time::Duration;

use reqwest::Client;

use crate::error::StoreError;

/// 对象存储探针。
#[derive(Clone)]
pub struct BlobProbe {
    client: Client,
    endpoint: String,
}

impl BlobProbe {
    /// 由内网端点构造探针。
    pub fn new(endpoint: &str, timeout: Duration) -> Result<Self, StoreError> {
        let client = Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|err| StoreError::Blob(err.to_string()))?;
        Ok(Self {
            client,
            endpoint: endpoint.trim_end_matches('/').to_owned(),
        })
    }

    /// 调用 MinIO 存活端点。
    pub async fn check(&self) -> Result<(), StoreError> {
        let url = format!("{}/minio/health/live", self.endpoint);
        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|err| StoreError::Blob(err.to_string()))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(StoreError::Blob(format!(
                "存活端点返回 HTTP {}",
                response.status()
            )))
        }
    }
}
