//! 测试用例：图数据库、向量库与关键字搜索的端到端演示接口。
//!
//! 只服务「测试用例」页面：每次调用先写入固定的演示数据，再立即读回，
//! 演示数据都带专属前缀，不触碰业务数据；依赖未启用或不可达时返回上游错误，
//! 由页面展示具体原因。

use std::collections::BTreeMap;
use std::future::Future;
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::extract::{Extension, State};
use axum::routing::{get, post};
use lingsense_auth::ToolCode;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_store::{MeilisearchClient, SearchTask, StoreError, VectorDistance, VectorPoint};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

/// 清理上次演示数据。
const GRAPH_CLEANUP: &str = "MATCH (node:LingSenseDemo) DETACH DELETE node";
/// 写入人物与主题两个节点及一条关系。
const GRAPH_CREATE: &str = "CREATE (person:LingSenseDemo {role: 'person', name: $name}) \
     CREATE (topic:LingSenseDemo {role: 'topic', name: $topic}) \
     CREATE (person)-[:INTERESTED_IN]->(topic)";
/// 读回演示路径。
const GRAPH_READ: &str = "MATCH (person:LingSenseDemo)-[relation:INTERESTED_IN]->(topic:LingSenseDemo) \
     RETURN person.name AS person, type(relation) AS relation, topic.name AS topic";

/// 向量库演示集合名。
const VECTOR_COLLECTION: &str = "lingsense_demo";
/// 演示向量维度；文本哈希展开到固定维度。
const VECTOR_DIMENSION: u64 = 64;
/// 固定写入的演示文档；与用户输入一起参与检索。
const VECTOR_DOCUMENTS: [&str; 6] = [
    "LingSense 把同一份脚本能力同时变成页面与 Agent 工具",
    "Qdrant 使用余弦距离检索最相近的向量点",
    "Memgraph 通过 Cypher 查询节点与关系",
    "Meilisearch 提供毫秒级的关键字检索",
    "Rhai 脚本在受限运行时中执行",
    "向量检索需要先写入向量，再按相似度查询",
];

/// 关键字搜索演示索引名。
const SEARCH_INDEX: &str = "lingsense_demo";
/// 等待 Meilisearch 异步任务完成的上限。
const SEARCH_TASK_TIMEOUT: Duration = Duration::from_secs(2);
/// 演示输入文本的长度上限。
const MAX_INPUT_CHARS: usize = 200;
/// 演示节点名称的长度上限。
const MAX_LABEL_CHARS: usize = 64;

/// 测试用例路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tests/stores", get(stores))
        .route("/api/v1/tests/graph", post(run_graph))
        .route("/api/v1/tests/vector", post(run_vector))
        .route("/api/v1/tests/search", post(run_search))
}

/// 单个外部存储的可用状态。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreStatus {
    /// 是否按配置启用。
    pub enabled: bool,
    /// 探活是否通过；未启用时为 `false`。
    pub reachable: bool,
    /// 启用但不可用时的原因。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 三个外部存储的状态汇总。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StoreStatusResponse {
    /// 图数据库。
    pub graph: StoreStatus,
    /// 向量数据库。
    pub vector: StoreStatus,
    /// 关键字搜索。
    pub search: StoreStatus,
}

/// 读取三个外部存储的启用与探活状态。
#[utoipa::path(
    get,
    path = "/api/v1/tests/stores",
    tag = "tests",
    responses((status = 200, description = "外部存储可用状态", body = StoreStatusResponse))
)]
pub async fn stores(
    State(state): State<AppState>,
    Authenticated(_principal): Authenticated,
) -> Json<StoreStatusResponse> {
    let timeout = state.probe_timeout;
    let (graph, vector, search) = tokio::join!(
        probe(timeout, state.graph.as_ref().map(|client| client.check())),
        probe(timeout, state.vector.as_ref().map(|client| client.check())),
        probe(timeout, state.search.as_ref().map(|client| client.check())),
    );
    Json(StoreStatusResponse {
        graph,
        vector,
        search,
    })
}

/// 执行一次带超时的探活；未启用的依赖标记为 `enabled = false`。
async fn probe<F, E>(timeout: Duration, future: Option<F>) -> StoreStatus
where
    F: Future<Output = Result<(), E>>,
    E: std::fmt::Display,
{
    let Some(future) = future else {
        return StoreStatus {
            enabled: false,
            reachable: false,
            detail: None,
        };
    };
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(())) => StoreStatus {
            enabled: true,
            reachable: true,
            detail: None,
        },
        Ok(Err(error)) => StoreStatus {
            enabled: true,
            reachable: false,
            detail: Some(error.to_string()),
        },
        Err(_) => StoreStatus {
            enabled: true,
            reachable: false,
            detail: Some("probe timed out".to_owned()),
        },
    }
}

/// 图数据库演示入参。
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphDemoRequest {
    /// 人物节点名称；缺省为 `LingSense`。
    #[serde(default)]
    pub name: Option<String>,
    /// 关系目标名称；缺省为 `graph`。
    #[serde(default)]
    pub topic: Option<String>,
}

/// 图数据库演示结果。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphDemoResponse {
    /// 本次执行的 Cypher 语句。
    pub statements: Vec<String>,
    /// 读回的行，每行一个对象。
    #[schema(value_type = Vec<Object>)]
    pub rows: Vec<Value>,
    /// 总耗时（毫秒）。
    pub duration_ms: u64,
}

/// 清理并写入演示节点与关系，再读回路径。
#[utoipa::path(
    post,
    path = "/api/v1/tests/graph",
    tag = "tests",
    request_body = GraphDemoRequest,
    responses((status = 200, description = "演示结果", body = GraphDemoResponse))
)]
pub async fn run_graph(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<GraphDemoRequest>,
) -> Result<Json<GraphDemoResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TEST_GRAPH)?;
    let Some(client) = state.graph.as_ref() else {
        return Err(store_unavailable(&request_id, locale, "graph"));
    };
    let name = validate_input(
        &request_id,
        locale,
        "name",
        payload.name.as_deref().unwrap_or("LingSense"),
        MAX_LABEL_CHARS,
    )?;
    let topic = validate_input(
        &request_id,
        locale,
        "topic",
        payload.topic.as_deref().unwrap_or("graph"),
        MAX_LABEL_CHARS,
    )?;

    let started = Instant::now();
    let mut params = Map::new();
    params.insert("name".to_owned(), json!(name));
    params.insert("topic".to_owned(), json!(topic));
    for statement in [GRAPH_CLEANUP, GRAPH_CREATE] {
        client
            .run(statement, &params)
            .await
            .map_err(|error| store_failure(&request_id, locale, "graph", error))?;
    }
    let rows = client
        .run(GRAPH_READ, &params)
        .await
        .map_err(|error| store_failure(&request_id, locale, "graph", error))?;
    Ok(Json(GraphDemoResponse {
        statements: [GRAPH_CLEANUP, GRAPH_CREATE, GRAPH_READ]
            .iter()
            .map(|value| (*value).to_owned())
            .collect(),
        rows,
        duration_ms: elapsed_ms(started),
    }))
}

/// 向量库演示入参。
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorDemoRequest {
    /// 检索文本；缺省为「向量检索演示」。
    #[serde(default)]
    pub text: Option<String>,
    /// 返回条数；缺省 5，取值收敛到 `1..=20`。
    #[serde(default)]
    pub limit: Option<u64>,
}

/// 向量检索命中。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VectorDemoHit {
    /// 点 ID。
    pub id: u64,
    /// 相似度分数。
    pub score: f32,
    /// 写入时携带的负载。
    #[schema(value_type = Object)]
    pub payload: Value,
}

/// 向量库演示结果。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VectorDemoResponse {
    /// 演示集合名。
    pub collection: String,
    /// 向量维度。
    pub dimension: u64,
    /// 本次写入的点数。
    pub upserted: u64,
    /// 实际检索的文本。
    pub query: String,
    /// 相似度命中，按分数降序。
    pub hits: Vec<VectorDemoHit>,
    /// 总耗时（毫秒）。
    pub duration_ms: u64,
}

/// 写入演示向量并按相似度检索。
#[utoipa::path(
    post,
    path = "/api/v1/tests/vector",
    tag = "tests",
    request_body = VectorDemoRequest,
    responses((status = 200, description = "演示结果", body = VectorDemoResponse))
)]
pub async fn run_vector(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<VectorDemoRequest>,
) -> Result<Json<VectorDemoResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TEST_VECTOR)?;
    let Some(client) = state.vector.as_ref() else {
        return Err(store_unavailable(&request_id, locale, "vector"));
    };
    let text = validate_input(
        &request_id,
        locale,
        "text",
        payload.text.as_deref().unwrap_or("向量检索演示"),
        MAX_INPUT_CHARS,
    )?;
    let limit = normalize_limit(payload.limit);

    let started = Instant::now();
    client
        .ensure_collection(VECTOR_COLLECTION, VECTOR_DIMENSION, VectorDistance::Cosine)
        .await
        .map_err(|error| store_failure(&request_id, locale, "vector", error))?;
    // 同一文本的 ID 与向量都确定，重复写入会覆盖为同一个点。
    let mut points: BTreeMap<u64, VectorPoint> = BTreeMap::new();
    for document in VECTOR_DOCUMENTS {
        points.insert(point_id(document), vector_point(document));
    }
    points.insert(point_id(&text), vector_point(&text));
    let points: Vec<VectorPoint> = points.into_values().collect();
    let upserted = points.len() as u64;
    client
        .upsert(VECTOR_COLLECTION, &points)
        .await
        .map_err(|error| store_failure(&request_id, locale, "vector", error))?;
    let hits = client
        .search(VECTOR_COLLECTION, &embedding(&text), limit)
        .await
        .map_err(|error| store_failure(&request_id, locale, "vector", error))?;
    Ok(Json(VectorDemoResponse {
        collection: VECTOR_COLLECTION.to_owned(),
        dimension: VECTOR_DIMENSION,
        upserted,
        query: text,
        hits: hits
            .into_iter()
            .map(|hit| VectorDemoHit {
                id: hit.id,
                score: hit.score,
                payload: hit.payload,
            })
            .collect(),
        duration_ms: elapsed_ms(started),
    }))
}

/// 关键字搜索演示入参。
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchDemoRequest {
    /// 检索关键字；缺省为 `LingSense`。
    #[serde(default)]
    pub query: Option<String>,
    /// 返回条数；缺省 5，取值收敛到 `1..=20`。
    #[serde(default)]
    pub limit: Option<u64>,
}

/// 关键字搜索演示结果。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchDemoResponse {
    /// 演示索引名。
    pub index: String,
    /// 实际检索的关键字。
    pub query: String,
    /// 命中文档。
    #[schema(value_type = Vec<Object>)]
    pub hits: Vec<Value>,
    /// 估算命中总数。
    pub estimated_total_hits: u64,
    /// 最近一次写入任务 ID。
    pub task_uid: u64,
    /// 总耗时（毫秒）。
    pub duration_ms: u64,
}

/// 建立演示索引、写入文档并检索。
#[utoipa::path(
    post,
    path = "/api/v1/tests/search",
    tag = "tests",
    request_body = SearchDemoRequest,
    responses((status = 200, description = "演示结果", body = SearchDemoResponse))
)]
pub async fn run_search(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<SearchDemoRequest>,
) -> Result<Json<SearchDemoResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_TEST_SEARCH)?;
    let Some(client) = state.search.as_ref() else {
        return Err(store_unavailable(&request_id, locale, "search"));
    };
    let query = validate_input(
        &request_id,
        locale,
        "query",
        payload.query.as_deref().unwrap_or("LingSense"),
        MAX_INPUT_CHARS,
    )?;
    let limit = normalize_limit(payload.limit);

    let started = Instant::now();
    if let Some(task) = client
        .ensure_index(SEARCH_INDEX, "id")
        .await
        .map_err(|error| store_failure(&request_id, locale, "search", error))?
    {
        wait_for_task(client, &task)
            .await
            .map_err(|error| store_failure(&request_id, locale, "search", error))?;
    }
    let task = client
        .upsert_documents(SEARCH_INDEX, &search_documents())
        .await
        .map_err(|error| store_failure(&request_id, locale, "search", error))?;
    wait_for_task(client, &task)
        .await
        .map_err(|error| store_failure(&request_id, locale, "search", error))?;
    let results = client
        .search(SEARCH_INDEX, &query, limit)
        .await
        .map_err(|error| store_failure(&request_id, locale, "search", error))?;
    Ok(Json(SearchDemoResponse {
        index: SEARCH_INDEX.to_owned(),
        query,
        hits: results.hits,
        estimated_total_hits: results.estimated_total_hits,
        task_uid: task.task_uid,
        duration_ms: elapsed_ms(started),
    }))
}

/// 轮询异步任务，直到完成、失败或超时。
async fn wait_for_task(client: &MeilisearchClient, task: &SearchTask) -> Result<(), StoreError> {
    let deadline = Instant::now() + SEARCH_TASK_TIMEOUT;
    let mut delay = Duration::from_millis(20);
    loop {
        let detail = client.task(task.task_uid).await?;
        match detail.status.as_str() {
            "succeeded" => return Ok(()),
            "failed" | "canceled" => {
                let reason = detail
                    .error
                    .map(|error| error.message)
                    .unwrap_or_else(|| detail.status.clone());
                return Err(StoreError::Search(format!(
                    "indexing task {} failed: {reason}",
                    task.task_uid
                )));
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            return Err(StoreError::Search(format!(
                "indexing task {} timed out",
                task.task_uid
            )));
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_millis(200));
    }
}

/// 固定写入的演示文档；覆盖平台、向量、图、搜索与脚本五个主题。
fn search_documents() -> Vec<Value> {
    vec![
        json!({
            "id": 1,
            "title": "LingSense 平台概览",
            "content": "同一份 Rhai 脚本能力同时服务页面与 Agent 工具。",
            "tags": ["平台", "LingSense"],
        }),
        json!({
            "id": 2,
            "title": "向量检索",
            "content": "Qdrant 按余弦距离返回最相近的向量点。",
            "tags": ["向量", "Qdrant"],
        }),
        json!({
            "id": 3,
            "title": "图关系查询",
            "content": "Memgraph 通过 Cypher 在节点与关系上游走。",
            "tags": ["图数据库", "Memgraph"],
        }),
        json!({
            "id": 4,
            "title": "关键字搜索",
            "content": "Meilisearch 在索引上做毫秒级关键字匹配。",
            "tags": ["搜索", "Meilisearch"],
        }),
        json!({
            "id": 5,
            "title": "脚本运行时",
            "content": "Rhai 在限额与超时约束下执行业务脚本。",
            "tags": ["脚本", "Rhai"],
        }),
    ]
}

/// 由文本确定性地生成归一化向量；只用于验证读写链路，不代表语义。
fn embedding(text: &str) -> Vec<f32> {
    let dimension = VECTOR_DIMENSION as usize;
    let mut values = Vec::with_capacity(dimension);
    let mut block = Sha256::digest(text.as_bytes());
    while values.len() < dimension {
        for chunk in block.as_chunks::<4>().0 {
            let raw = u32::from_be_bytes(*chunk);
            values.push((raw as f32 / u32::MAX as f32) * 2.0 - 1.0);
            if values.len() == dimension {
                break;
            }
        }
        block = Sha256::digest(block);
    }
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in &mut values {
            *value /= norm;
        }
    }
    values
}

/// 由文本确定性地生成点 ID，并与 1 取或避免零值。
fn point_id(text: &str) -> u64 {
    let digest = Sha256::digest(text.as_bytes());
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes) | 1
}

/// 组装一个演示向量点。
fn vector_point(text: &str) -> VectorPoint {
    VectorPoint {
        id: point_id(text),
        vector: embedding(text),
        payload: json!({ "text": text, "demo": true }),
    }
}

/// 校验演示输入：去空白、限制长度并拒绝控制字符。
fn validate_input(
    request_id: &RequestId,
    locale: Locale,
    field: &str,
    value: &str,
    max_chars: usize,
) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        return Err(
            ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                .with_details(json!({ "field": field })),
        );
    }
    Ok(value.to_owned())
}

/// 检索条数收敛到 `1..=20`，未提供时取 5。
fn normalize_limit(limit: Option<u64>) -> u64 {
    limit.unwrap_or(5).clamp(1, 20)
}

/// 依赖未启用：页面通过状态接口提前提示，直接调用时按上游错误返回。
fn store_unavailable(request_id: &RequestId, locale: Locale, store: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::UpstreamError, locale)
        .with_details(json!({ "store": store, "reason": "disabled" }))
}

/// 依赖调用失败：把组件原始错误放进 details，供测试页面展示。
fn store_failure(
    request_id: &RequestId,
    locale: Locale,
    store: &str,
    error: StoreError,
) -> ApiError {
    tracing::warn!(store, error = %error, "store test demo failed");
    ApiError::new(request_id, ErrorCode::UpstreamError, locale)
        .with_details(json!({ "store": store, "reason": error.to_string() }))
}

/// 毫秒耗时。
fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_id() -> RequestId {
        RequestId("req-test".to_owned())
    }

    #[test]
    fn embedding_is_deterministic_and_normalized() {
        let first = embedding("向量检索");
        let second = embedding("向量检索");
        assert_eq!(first, second);
        assert_eq!(first.len(), VECTOR_DIMENSION as usize);
        let norm = first.iter().map(|value| value * value).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4, "向量应归一化，实际 {norm}");
        assert_ne!(first, embedding("图数据库"));
    }

    #[test]
    fn point_id_is_stable_and_non_zero() {
        let id = point_id("LingSense");
        assert_ne!(id, 0);
        assert_eq!(id, point_id("LingSense"));
        assert_ne!(id, point_id("LingSense "));
    }

    #[test]
    fn input_validation_rejects_blank_and_oversized_values() {
        let locale = Locale::ZhCn;
        for value in ["", "   ", "a\nb"] {
            assert!(
                validate_input(&request_id(), locale, "name", value, MAX_LABEL_CHARS).is_err(),
                "应拒绝：{value:?}"
            );
        }
        let oversized = "a".repeat(MAX_LABEL_CHARS + 1);
        assert!(
            validate_input(&request_id(), locale, "name", &oversized, MAX_LABEL_CHARS).is_err()
        );
        assert_eq!(
            validate_input(
                &request_id(),
                locale,
                "name",
                "  LingSense  ",
                MAX_LABEL_CHARS
            )
            .expect("应通过"),
            "LingSense"
        );
    }

    #[test]
    fn limits_are_normalized() {
        assert_eq!(normalize_limit(None), 5);
        assert_eq!(normalize_limit(Some(0)), 1);
        assert_eq!(normalize_limit(Some(100)), 20);
    }
}
