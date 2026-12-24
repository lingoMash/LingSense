//! 向量数据库（Qdrant）访问。
//!
//! 提供知识索引所需的最小操作：探活、集合管理、批量写入与相似度检索。
//! 禁用时不装配本模块，其余链路不受影响。

use std::time::Duration;

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::StoreError;

/// 向量距离度量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum VectorDistance {
    /// 余弦距离。
    #[serde(rename = "Cosine")]
    Cosine,
    /// 点积。
    #[serde(rename = "Dot")]
    Dot,
    /// 欧氏距离。
    #[serde(rename = "Euclid")]
    Euclid,
    /// 曼哈顿距离。
    #[serde(rename = "Manhattan")]
    Manhattan,
}

/// 待写入的向量点。
#[derive(Debug, Clone, Serialize)]
pub struct VectorPoint {
    /// 点 ID；由共享 ID 生成器产生的雪花 ID。
    pub id: u64,
    /// 向量数据。
    pub vector: Vec<f32>,
    /// 随向量返回的负载。
    #[serde(skip_serializing_if = "Value::is_null")]
    pub payload: Value,
}

/// 向量检索命中。
#[derive(Debug, Clone, Deserialize)]
pub struct VectorHit {
    /// 点 ID。
    pub id: u64,
    /// 相似度分数。
    pub score: f32,
    /// 负载；写入时未提供则为 `null`。
    #[serde(default)]
    pub payload: Value,
}

#[derive(Deserialize)]
struct ApiResponse<T> {
    result: T,
}

#[derive(Deserialize)]
struct Collections {
    collections: Vec<Collection>,
}

#[derive(Deserialize)]
struct Collection {
    name: String,
}

/// Qdrant 连接句柄；克隆共享同一 HTTP 客户端。
#[derive(Clone)]
pub struct QdrantClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl QdrantClient {
    /// 建立客户端并读取一次就绪接口。
    pub async fn connect(url: &str, api_key: &str, timeout: Duration) -> Result<Self, StoreError> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|err| StoreError::Vector(format!("failed to build the HTTP client: {err}")))?;
        let client = Self {
            http,
            base_url: url.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
        };
        match tokio::time::timeout(timeout, client.check()).await {
            Ok(result) => result?,
            Err(_) => {
                return Err(StoreError::Vector(format!(
                    "connecting to {url} timed out after {timeout:?}"
                )));
            }
        }
        Ok(client)
    }

    /// 探活：读取 `/readyz`。
    pub async fn check(&self) -> Result<(), StoreError> {
        let (status, body) = self.send(self.http.get(self.url("/readyz"))).await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(self.failure("readiness probe", status, &body))
        }
    }

    /// 列出全部集合名称。
    pub async fn list_collections(&self) -> Result<Vec<String>, StoreError> {
        let (status, body) = self.send(self.http.get(self.url("/collections"))).await?;
        if !status.is_success() {
            return Err(self.failure("list collections", status, &body));
        }
        let response: ApiResponse<Collections> = Self::parse(&body, "list collections")?;
        Ok(response
            .result
            .collections
            .into_iter()
            .map(|collection| collection.name)
            .collect())
    }

    /// 确保集合存在；不存在时按维度与距离度量创建。
    pub async fn ensure_collection(
        &self,
        name: &str,
        size: u64,
        distance: VectorDistance,
    ) -> Result<(), StoreError> {
        let path = format!("/collections/{name}");
        let (status, body) = self.send(self.http.get(self.url(&path))).await?;
        if status.is_success() {
            return Ok(());
        }
        if status != StatusCode::NOT_FOUND {
            return Err(self.failure("read the collection", status, &body));
        }
        let (status, body) = self
            .send(self.http.put(self.url(&path)).json(&json!({
                "vectors": { "size": size, "distance": distance }
            })))
            .await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(self.failure("create the collection", status, &body))
        }
    }

    /// 批量写入或覆盖向量点，等待服务端完成后再返回。
    pub async fn upsert(&self, collection: &str, points: &[VectorPoint]) -> Result<(), StoreError> {
        let path = format!("/collections/{collection}/points");
        let (status, body) = self
            .send(
                self.http
                    .put(self.url(&path))
                    .query(&[("wait", "true")])
                    .json(&json!({ "points": points })),
            )
            .await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(self.failure("upsert points", status, &body))
        }
    }

    /// 按向量检索最相近的点。
    pub async fn search(
        &self,
        collection: &str,
        vector: &[f32],
        limit: u64,
    ) -> Result<Vec<VectorHit>, StoreError> {
        self.search_with_filter(collection, vector, limit, None)
            .await
    }

    /// 按向量检索最相近的点，可附带 Qdrant 过滤条件（如按知识库 / 分类 / 文档过滤）。
    pub async fn search_with_filter(
        &self,
        collection: &str,
        vector: &[f32],
        limit: u64,
        filter: Option<&Value>,
    ) -> Result<Vec<VectorHit>, StoreError> {
        let path = format!("/collections/{collection}/points/search");
        let mut payload = json!({
            "vector": vector,
            "limit": limit,
            "with_payload": true,
        });
        if let Some(filter) = filter {
            payload["filter"] = filter.clone();
        }
        let (status, body) = self
            .send(self.http.post(self.url(&path)).json(&payload))
            .await?;
        if !status.is_success() {
            return Err(self.failure("search points", status, &body));
        }
        let response: ApiResponse<Vec<VectorHit>> = Self::parse(&body, "search points")?;
        Ok(response.result)
    }

    /// 按过滤条件删除向量点；集合不存在视为成功。
    pub async fn delete_points(&self, collection: &str, filter: &Value) -> Result<(), StoreError> {
        let path = format!("/collections/{collection}/points/delete");
        let (status, body) = self
            .send(
                self.http
                    .post(self.url(&path))
                    .query(&[("wait", "true")])
                    .json(&json!({ "filter": filter })),
            )
            .await?;
        if status.is_success() || status == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(self.failure("delete points", status, &body))
        }
    }

    /// 拼接完整 URL。
    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// 发送请求并读取响应体；非 2xx 由调用方按场景处理。
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<(StatusCode, String), StoreError> {
        let request = if self.api_key.is_empty() {
            request
        } else {
            request.header("api-key", &self.api_key)
        };
        let response = request
            .send()
            .await
            .map_err(|err| StoreError::Vector(format!("request failed: {err}")))?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|err| StoreError::Vector(format!("failed to read the response: {err}")))?;
        Ok((status, body))
    }

    /// 解析 JSON 响应。
    fn parse<T: serde::de::DeserializeOwned>(body: &str, action: &str) -> Result<T, StoreError> {
        serde_json::from_str(body).map_err(|err| {
            StoreError::Vector(format!("{action} returned an invalid response: {err}"))
        })
    }

    /// 把 Qdrant 错误信封整理成可读信息。
    fn failure(&self, action: &str, status: StatusCode, body: &str) -> StoreError {
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|value| {
                value
                    .pointer("/status/error")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| body.trim().to_owned());
        StoreError::Vector(format!("{action} failed with HTTP {status}: {detail}"))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    async fn server_with_readyz() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/readyz"))
            .respond_with(ResponseTemplate::new(200).set_body_string("healthz check passed"))
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn connects_and_parses_search_results() {
        let server = server_with_readyz().await;
        Mock::given(method("POST"))
            .and(path("/collections/docs/points/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result": [{ "id": 7, "score": 0.9, "payload": { "title": "demo" } }],
                "status": "ok"
            })))
            .mount(&server)
            .await;

        let client = QdrantClient::connect(&server.uri(), "", Duration::from_secs(1))
            .await
            .expect("连接 Qdrant 失败");
        let hits = client
            .search("docs", &[0.1, 0.2], 3)
            .await
            .expect("检索失败");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, 7);
        assert_eq!(hits[0].payload["title"], "demo");
    }

    #[tokio::test]
    async fn ensure_collection_creates_when_missing() {
        let server = server_with_readyz().await;
        Mock::given(method("GET"))
            .and(path("/collections/docs"))
            .respond_with(ResponseTemplate::new(404).set_body_json(json!({
                "status": { "error": "Not found: Collection `docs` doesn't exist!" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/collections/docs"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result": true,
                "status": "ok"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = QdrantClient::connect(&server.uri(), "", Duration::from_secs(1))
            .await
            .expect("连接 Qdrant 失败");
        client
            .ensure_collection("docs", 4, VectorDistance::Cosine)
            .await
            .expect("创建集合失败");
    }

    #[tokio::test]
    async fn upsert_waits_and_sends_api_key() {
        let server = server_with_readyz().await;
        Mock::given(method("PUT"))
            .and(path("/collections/docs/points"))
            .and(query_param("wait", "true"))
            .and(header("api-key", "secret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result": { "operation_id": 1, "status": "completed" },
                "status": "ok"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = QdrantClient::connect(&server.uri(), "secret", Duration::from_secs(1))
            .await
            .expect("连接 Qdrant 失败");
        client
            .upsert(
                "docs",
                &[VectorPoint {
                    id: 1,
                    vector: vec![0.1, 0.2],
                    payload: json!({ "title": "demo" }),
                }],
            )
            .await
            .expect("写入失败");
    }

    #[tokio::test]
    async fn reports_server_error_detail() {
        let server = server_with_readyz().await;
        Mock::given(method("POST"))
            .and(path("/collections/docs/points/search"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "status": { "error": "Wrong vector dimension" }
            })))
            .mount(&server)
            .await;

        let client = QdrantClient::connect(&server.uri(), "", Duration::from_secs(1))
            .await
            .expect("连接 Qdrant 失败");
        let error = client
            .search("docs", &[0.1], 1)
            .await
            .expect_err("应返回错误");
        assert!(error.to_string().contains("Wrong vector dimension"));
    }
}
