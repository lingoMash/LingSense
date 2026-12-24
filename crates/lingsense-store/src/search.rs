//! 关键字搜索（Meilisearch）访问。
//!
//! 建索引与写入文档都是异步任务：本模块只保证任务已入队并返回任务句柄，
//! 任务进度由 Meilisearch 管理。

use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::StoreError;

/// 异步任务句柄。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchTask {
    /// 任务 ID。
    pub task_uid: u64,
    /// 目标索引；创建索引与写入文档时返回。
    #[serde(default)]
    pub index_uid: Option<String>,
    /// 任务状态。
    pub status: String,
}

/// 关键字检索结果。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    /// 命中文档。
    pub hits: Vec<Value>,
    /// 估算命中总数。
    #[serde(default)]
    pub estimated_total_hits: u64,
}

/// 异步任务详情，对应 `GET /tasks/{uid}`。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchTaskDetail {
    /// 任务 ID。
    pub uid: u64,
    /// 任务状态：enqueued / processing / succeeded / failed / canceled。
    pub status: String,
    /// 目标索引。
    #[serde(default)]
    pub index_uid: Option<String>,
    /// 失败原因；仅失败任务返回。
    #[serde(default)]
    pub error: Option<SearchTaskError>,
}

/// 任务失败原因。
#[derive(Debug, Clone, Deserialize)]
pub struct SearchTaskError {
    /// 面向调用方的说明。
    pub message: String,
    /// Meilisearch 错误码。
    #[serde(default)]
    pub code: String,
}

/// Meilisearch 连接句柄；克隆共享同一 HTTP 客户端。
#[derive(Clone)]
pub struct MeilisearchClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl MeilisearchClient {
    /// 建立客户端并读取一次健康接口。
    pub async fn connect(url: &str, api_key: &str, timeout: Duration) -> Result<Self, StoreError> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|err| StoreError::Search(format!("failed to build the HTTP client: {err}")))?;
        let client = Self {
            http,
            base_url: url.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
        };
        match tokio::time::timeout(timeout, client.check()).await {
            Ok(result) => result?,
            Err(_) => {
                return Err(StoreError::Search(format!(
                    "connecting to {url} timed out after {timeout:?}"
                )));
            }
        }
        Ok(client)
    }

    /// 探活：读取 `/health`。
    pub async fn check(&self) -> Result<(), StoreError> {
        let (status, body) = self.send(self.http.get(self.url("/health"))).await?;
        if !status.is_success() {
            return Err(self.failure("health probe", status, &body));
        }
        let value: Value = Self::parse(&body, "health probe")?;
        if value.get("status").and_then(Value::as_str) == Some("available") {
            Ok(())
        } else {
            Err(StoreError::Search(format!(
                "health probe returned an unexpected payload: {body}"
            )))
        }
    }

    /// 确保索引存在；不存在时按主键创建。已存在时返回 `None`。
    pub async fn ensure_index(
        &self,
        uid: &str,
        primary_key: &str,
    ) -> Result<Option<SearchTask>, StoreError> {
        let path = format!("/indexes/{uid}");
        let (status, body) = self.send(self.http.get(self.url(&path))).await?;
        if status.is_success() {
            return Ok(None);
        }
        if status != StatusCode::NOT_FOUND {
            return Err(self.failure("read the index", status, &body));
        }
        let (status, body) = self
            .send(self.http.post(self.url("/indexes")).json(&json!({
                "uid": uid,
                "primaryKey": primary_key,
            })))
            .await?;
        if !status.is_success() {
            return Err(self.failure("create the index", status, &body));
        }
        Self::parse(&body, "create the index").map(Some)
    }

    /// 批量写入或覆盖文档，返回异步任务句柄。
    pub async fn upsert_documents(
        &self,
        index: &str,
        documents: &[Value],
    ) -> Result<SearchTask, StoreError> {
        let path = format!("/indexes/{index}/documents");
        let (status, body) = self
            .send(self.http.post(self.url(&path)).json(documents))
            .await?;
        if !status.is_success() {
            return Err(self.failure("upsert documents", status, &body));
        }
        Self::parse(&body, "upsert documents")
    }

    /// 关键字检索，返回命中文档。
    pub async fn search(
        &self,
        index: &str,
        query: &str,
        limit: u64,
    ) -> Result<SearchResults, StoreError> {
        self.search_with_filter(index, query, limit, None).await
    }

    /// 关键字检索，可附带 Meilisearch 过滤表达式（要求索引已配置对应可过滤属性）。
    pub async fn search_with_filter(
        &self,
        index: &str,
        query: &str,
        limit: u64,
        filter: Option<&str>,
    ) -> Result<SearchResults, StoreError> {
        let path = format!("/indexes/{index}/search");
        let mut payload = json!({
            "q": query,
            "limit": limit,
        });
        if let Some(filter) = filter {
            payload["filter"] = json!(filter);
        }
        let (status, body) = self
            .send(self.http.post(self.url(&path)).json(&payload))
            .await?;
        if !status.is_success() {
            return Err(self.failure("search documents", status, &body));
        }
        Self::parse(&body, "search documents")
    }

    /// 更新索引设置（如可过滤属性）；返回异步任务句柄。
    pub async fn update_settings(
        &self,
        index: &str,
        settings: &Value,
    ) -> Result<SearchTask, StoreError> {
        let path = format!("/indexes/{index}/settings");
        let (status, body) = self
            .send(self.http.patch(self.url(&path)).json(settings))
            .await?;
        if !status.is_success() {
            return Err(self.failure("update index settings", status, &body));
        }
        Self::parse(&body, "update index settings")
    }

    /// 按过滤表达式删除索引中的文档；索引不存在按 Meilisearch 任务语义处理。
    pub async fn delete_documents_by_filter(
        &self,
        index: &str,
        filter: &str,
    ) -> Result<SearchTask, StoreError> {
        let path = format!("/indexes/{index}/documents/delete");
        let (status, body) = self
            .send(
                self.http
                    .post(self.url(&path))
                    .json(&json!({ "filter": filter })),
            )
            .await?;
        if !status.is_success() {
            return Err(self.failure("delete documents", status, &body));
        }
        Self::parse(&body, "delete documents")
    }

    /// 读取异步任务状态，供写入后等待索引完成。
    pub async fn task(&self, uid: u64) -> Result<SearchTaskDetail, StoreError> {
        let path = format!("/tasks/{uid}");
        let (status, body) = self.send(self.http.get(self.url(&path))).await?;
        if !status.is_success() {
            return Err(self.failure("read the task", status, &body));
        }
        Self::parse(&body, "read the task")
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
            request.bearer_auth(&self.api_key)
        };
        let response = request
            .send()
            .await
            .map_err(|err| StoreError::Search(format!("request failed: {err}")))?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|err| StoreError::Search(format!("failed to read the response: {err}")))?;
        Ok((status, body))
    }

    /// 解析 JSON 响应。
    fn parse<T: serde::de::DeserializeOwned>(body: &str, action: &str) -> Result<T, StoreError> {
        serde_json::from_str(body).map_err(|err| {
            StoreError::Search(format!("{action} returned an invalid response: {err}"))
        })
    }

    /// 把 Meilisearch 错误信封整理成可读信息。
    fn failure(&self, action: &str, status: StatusCode, body: &str) -> StoreError {
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|value| {
                value
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| body.trim().to_owned());
        StoreError::Search(format!("{action} failed with HTTP {status}: {detail}"))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use wiremock::matchers::{bearer_token, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    async fn server_with_health() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/health"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "status": "available" })),
            )
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn connects_and_creates_index_when_missing() {
        let server = server_with_health().await;
        Mock::given(method("GET"))
            .and(path("/indexes/docs"))
            .respond_with(ResponseTemplate::new(404).set_body_json(json!({
                "message": "Index `docs` not found.",
                "code": "index_not_found"
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/indexes"))
            .and(bearer_token("secret"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({
                "taskUid": 1,
                "indexUid": "docs",
                "status": "enqueued",
                "type": "indexCreation"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = MeilisearchClient::connect(&server.uri(), "secret", Duration::from_secs(1))
            .await
            .expect("连接 Meilisearch 失败");
        let task = client
            .ensure_index("docs", "id")
            .await
            .expect("创建索引失败")
            .expect("应返回任务");
        assert_eq!(task.task_uid, 1);
        assert_eq!(task.index_uid.as_deref(), Some("docs"));
    }

    #[tokio::test]
    async fn searches_documents() {
        let server = server_with_health().await;
        Mock::given(method("POST"))
            .and(path("/indexes/docs/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "hits": [{ "id": 1, "title": "demo" }],
                "estimatedTotalHits": 1
            })))
            .mount(&server)
            .await;

        let client = MeilisearchClient::connect(&server.uri(), "", Duration::from_secs(1))
            .await
            .expect("连接 Meilisearch 失败");
        let results = client.search("docs", "demo", 5).await.expect("检索失败");
        assert_eq!(results.estimated_total_hits, 1);
        assert_eq!(results.hits[0]["title"], "demo");
    }

    #[tokio::test]
    async fn reads_task_detail() {
        let server = server_with_health().await;
        Mock::given(method("GET"))
            .and(path("/tasks/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "uid": 7,
                "indexUid": "docs",
                "status": "failed",
                "error": { "message": "invalid document", "code": "invalid_document" }
            })))
            .mount(&server)
            .await;

        let client = MeilisearchClient::connect(&server.uri(), "", Duration::from_secs(1))
            .await
            .expect("连接 Meilisearch 失败");
        let task = client.task(7).await.expect("读取任务失败");
        assert_eq!(task.uid, 7);
        assert_eq!(task.status, "failed");
        assert_eq!(
            task.error.as_ref().map(|error| error.message.as_str()),
            Some("invalid document")
        );
    }

    #[tokio::test]
    async fn reports_server_error_message() {
        let server = server_with_health().await;
        Mock::given(method("POST"))
            .and(path("/indexes/docs/search"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "message": "Invalid index uid",
                "code": "invalid_index_uid"
            })))
            .mount(&server)
            .await;

        let client = MeilisearchClient::connect(&server.uri(), "", Duration::from_secs(1))
            .await
            .expect("连接 Meilisearch 失败");
        let error = client
            .search("docs", "demo", 5)
            .await
            .expect_err("应返回错误");
        assert!(error.to_string().contains("Invalid index uid"));
    }
}
