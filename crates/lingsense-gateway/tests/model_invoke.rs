//! 模型调用网关端口集成测试：业务编码解析、停用冲突原因、上游调用与用量台账回写。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-gateway --test model_invoke -- --ignored`

use std::sync::OnceLock;

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_gateway::{ChatRequest, GatewayError, ModelGateway, ModelInput, TokenUsage};
use lingsense_store::{
    Database, SysAuditEntry, SysModelBusinessInput, SysModelBusinessRepository,
    SysModelConnectionInput, SysModelConnectionRepository, SysModelInput, SysModelRepository,
    WorkspaceScope, WriteResult,
};
use serde_json::json;
use sqlx::Connection;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
const SECRET: &str = "sk-invoke-secret-1234";

/// 进程内共享的生成器，保证同一测试进程内 ID 不重复。
fn ids() -> IdGenerator {
    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn next_id() -> SnowflakeId {
    ids().next_id()
}

async fn test_workspace(url: &str, label: &str) -> (SnowflakeId, sqlx::PgConnection) {
    let workspace_id = next_id();
    let mut connection = sqlx::PgConnection::connect(url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind(label)
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    (workspace_id, connection)
}

async fn seed_model_type_dict(connection: &mut sqlx::PgConnection, workspace_id: SnowflakeId) {
    let type_id = next_id();
    sqlx::query(
        "INSERT INTO sys_dict_types (id, workspace_id, code, name, status, is_system)
         VALUES ($1, $2, 'model_type', '模型类型', 'active', false)",
    )
    .bind(type_id.as_i64())
    .bind(workspace_id.as_i64())
    .execute(&mut *connection)
    .await
    .expect("写入模型类型字典失败");
    for (value, label, sort) in [("chat", "对话", 10_i32), ("embedding", "嵌入", 20_i32)] {
        let item_id = next_id();
        sqlx::query(
            "INSERT INTO sys_dict_items
                 (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
             VALUES ($1, $2, $3, $4, $5, 'default', $6, 'active', false)",
        )
        .bind(item_id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(type_id.as_i64())
        .bind(label)
        .bind(value)
        .bind(sort)
        .execute(&mut *connection)
        .await
        .expect("写入模型类型字典项失败");
    }
}

async fn cleanup_workspace(connection: &mut sqlx::PgConnection, workspace_id: SnowflakeId) {
    for sql in [
        "DELETE FROM sys_usage_records WHERE workspace_id = $1",
        "DELETE FROM sys_model_businesses WHERE workspace_id = $1",
        "DELETE FROM sys_audit_logs WHERE workspace_id = $1",
        "DELETE FROM sys_models WHERE workspace_id = $1",
        "DELETE FROM sys_model_connections WHERE workspace_id = $1",
        "DELETE FROM sys_dict_items WHERE workspace_id = $1",
        "DELETE FROM sys_dict_types WHERE workspace_id = $1",
        "DELETE FROM sys_workspaces WHERE id = $1",
    ] {
        sqlx::query(sql)
            .bind(workspace_id.as_i64())
            .execute(&mut *connection)
            .await
            .expect("清理测试数据失败");
    }
}

fn sse_body(chunks: &[&str]) -> String {
    let mut body = String::new();
    for chunk in chunks {
        body.push_str("data: ");
        body.push_str(chunk);
        body.push_str("\n\n");
    }
    body.push_str("data: [DONE]\n\n");
    body
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn gateway_resolves_business_code_invokes_and_records_usage() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = test_workspace(&url, "model-gateway-invoke").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let audit = SysAuditEntry::new("test", "test.model.gateway");
    let gateway = ModelGateway::new();

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(body_partial_json(json!({ "model": "gateway-model" })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            sse_body(&[
                r#"{"id":"chatcmpl-gw","object":"chat.completion.chunk","created":1,"model":"gateway-model","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}"#,
                r#"{"id":"chatcmpl-gw","object":"chat.completion.chunk","created":1,"model":"gateway-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
                r#"{"id":"chatcmpl-gw","object":"chat.completion.chunk","created":1,"model":"gateway-model","choices":[],"usage":{"prompt_tokens":5,"completion_tokens":1,"total_tokens":6}}"#,
            ]),
            "text/event-stream",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let connections = SysModelConnectionRepository::new(&database, &scope);
    let created_conn = connections
        .create(
            SysModelConnectionInput {
                name: "gateway-conn".to_owned(),
                vendor: "openai".to_owned(),
                format: "openai".to_owned(),
                base_url: server.uri(),
                api_key: Some(SECRET.to_owned()),
                proxy_url: None,
                timeout_ms: 2_000,
            },
            &audit,
        )
        .await
        .expect("创建连接失败");
    let models = SysModelRepository::new(&database, &scope);
    let created_model = models
        .create(
            SysModelInput {
                connection_id: created_conn.id,
                model: "gateway-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: Some(64_000),
            },
            &audit,
        )
        .await
        .expect("创建模型失败");
    let businesses = SysModelBusinessRepository::new(&database, &scope);
    let created_business = businesses
        .create(
            SysModelBusinessInput {
                code: "kb.gateway".to_owned(),
                name: "网关测试".to_owned(),
                model_id: created_model.id,
            },
            &audit,
        )
        .await
        .expect("创建业务编码失败");

    let resolved = gateway
        .resolve_business(&database, &scope, "kb.gateway")
        .await
        .expect("解析业务编码失败");
    assert_eq!(resolved.biz_code, "kb.gateway");
    assert_eq!(resolved.model_type, "chat");
    assert_eq!(resolved.runtime.model, "gateway-model");
    assert_eq!(resolved.runtime.format, "openai");
    assert_eq!(resolved.runtime.base_url, server.uri());
    assert_eq!(resolved.runtime.api_key, SECRET);
    assert_eq!(resolved.runtime.proxy_url, None);
    assert_eq!(resolved.runtime.context_window, Some(64_000));

    let actor_id = next_id();
    let result = gateway
        .invoke(
            &database,
            &scope,
            &resolved,
            ModelInput::Chat(ChatRequest {
                prompt: "hi".to_owned(),
                images: Vec::new(),
                max_tokens: Some(16),
                temperature: Some(0.0),
            }),
            Some(actor_id),
        )
        .await
        .expect("调用应成功");
    assert_eq!(result.output.text.as_deref(), Some("Hello"));
    assert_eq!(result.output.finish_reason.as_deref(), Some("stop"));
    assert!(result.output.tool_calls.is_empty());
    assert_eq!(
        result.usage,
        TokenUsage {
            input_tokens: 5,
            output_tokens: 1,
            estimated: false
        }
    );

    let row: (
        String,
        i64,
        i64,
        bool,
        Option<String>,
        Option<i64>,
        Option<i64>,
    ) = sqlx::query_as(
        "SELECT model, input_tokens, output_tokens, estimated, biz_code, actor_id, run_id
         FROM sys_usage_records
         WHERE workspace_id = $1
         ORDER BY id DESC
         LIMIT 1",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询用量台账失败");
    assert_eq!(row.0, "gateway-model");
    assert_eq!(row.1, 5);
    assert_eq!(row.2, 1);
    assert!(!row.3);
    assert_eq!(row.4.as_deref(), Some("kb.gateway"));
    assert_eq!(row.5, Some(actor_id.as_i64()));
    assert_eq!(row.6, None);

    let disabled_business = match businesses
        .set_status(
            created_business.id,
            created_business.version,
            "disabled",
            &audit,
        )
        .await
        .expect("停用业务编码失败")
    {
        WriteResult::Ok(item) => item,
        _ => panic!("停用业务编码应成功"),
    };
    assert!(matches!(
        gateway
            .resolve_business(&database, &scope, "kb.gateway")
            .await,
        Err(GatewayError::BusinessDisabled)
    ));
    let _ = businesses
        .set_status(
            disabled_business.id,
            disabled_business.version,
            "active",
            &audit,
        )
        .await
        .expect("恢复业务编码失败");

    let disabled_model = match models
        .set_status(created_model.id, created_model.version, "disabled", &audit)
        .await
        .expect("停用模型失败")
    {
        WriteResult::Ok(item) => item,
        _ => panic!("停用模型应成功"),
    };
    assert!(matches!(
        gateway
            .resolve_business(&database, &scope, "kb.gateway")
            .await,
        Err(GatewayError::ModelDisabled)
    ));
    let _ = models
        .set_status(disabled_model.id, disabled_model.version, "active", &audit)
        .await
        .expect("恢复模型失败");

    let current_conn = connections
        .find(created_conn.id)
        .await
        .expect("查询连接失败")
        .expect("连接存在");
    let _ = connections
        .set_status(current_conn.id, current_conn.version, "disabled", &audit)
        .await
        .expect("停用连接失败");
    assert!(matches!(
        gateway
            .resolve_business(&database, &scope, "kb.gateway")
            .await,
        Err(GatewayError::ConnectionDisabled)
    ));
    assert!(matches!(
        gateway
            .resolve_business(&database, &scope, "kb.missing")
            .await,
        Err(GatewayError::BusinessCodeNotFound)
    ));

    cleanup_workspace(&mut connection, workspace_id).await;
}
