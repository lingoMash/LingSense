//! 巡检全部启用模型服务入口测试：混合结论汇总、跳过停用模型与停用连接、回写与审计。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-api --test model_batch_probe -- --ignored`

use std::sync::OnceLock;

use lingsense_api::model_probe::{ProbeActor, probe_all_active_models};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_store::{
    Database, SysAuditEntry, SysModelConnectionInput, SysModelConnectionRepository, SysModelInput,
    SysModelRepository, WorkspaceScope, WriteResult,
};
use serde_json::json;
use sqlx::Connection;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
const SECRET: &str = "sk-batch-secret-1234";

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

fn connection_input(name: &str, base_url: &str) -> SysModelConnectionInput {
    SysModelConnectionInput {
        name: name.to_owned(),
        vendor: "openai".to_owned(),
        format: "openai".to_owned(),
        base_url: base_url.to_owned(),
        api_key: Some(SECRET.to_owned()),
        proxy_url: None,
        timeout_ms: 2_000,
    }
}

async fn mount_list(server: &MockServer, status: u16) {
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(
            ResponseTemplate::new(status)
                .set_body_json(json!({ "error": { "message": format!("echo {SECRET}") } })),
        )
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn batch_probe_summarizes_mixed_outcomes_and_skips_disabled() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = test_workspace(&url, "model-batch-probe").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let audit = SysAuditEntry::new("test", "test.model.batch");
    let connections = SysModelConnectionRepository::new(&database, &scope);
    let models = SysModelRepository::new(&database, &scope);

    // 1. 可答：列模型 200 + 最小对话 200。
    let ok_server = MockServer::start().await;
    mount_list(&ok_server, 200).await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(body_string_contains("\"model\":\"ok-model\""))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ok": true })))
        .expect(1)
        .mount(&ok_server)
        .await;
    let ok_conn = connections
        .create(connection_input("ok-conn", &ok_server.uri()), &audit)
        .await
        .expect("创建连接失败");
    let ok_model = models
        .create(
            SysModelInput {
                connection_id: ok_conn.id,
                model: "ok-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");

    // 2. 仅连接可达：列模型 200 + 最小对话 404。
    let limited_server = MockServer::start().await;
    mount_list(&limited_server, 200).await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(body_string_contains("\"model\":\"limited-model\""))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({ "error": format!("model not found {SECRET}") })),
        )
        .expect(1)
        .mount(&limited_server)
        .await;
    let limited_conn = connections
        .create(
            connection_input("limited-conn", &limited_server.uri()),
            &audit,
        )
        .await
        .expect("创建连接失败");
    let limited_model = models
        .create(
            SysModelInput {
                connection_id: limited_conn.id,
                model: "limited-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");

    // 3. 不可达：列模型 401，不再发最小对话。
    let dead_server = MockServer::start().await;
    mount_list(&dead_server, 401).await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&dead_server)
        .await;
    let dead_conn = connections
        .create(connection_input("dead-conn", &dead_server.uri()), &audit)
        .await
        .expect("创建连接失败");
    let dead_model = models
        .create(
            SysModelInput {
                connection_id: dead_conn.id,
                model: "dead-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");

    // 4. 非对话类型：列模型 200 → 仅连接可达，不发最小对话。
    let embed_server = MockServer::start().await;
    mount_list(&embed_server, 200).await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&embed_server)
        .await;
    let embed_conn = connections
        .create(connection_input("embed-conn", &embed_server.uri()), &audit)
        .await
        .expect("创建连接失败");
    let embed_model = models
        .create(
            SysModelInput {
                connection_id: embed_conn.id,
                model: "embed-model".to_owned(),
                model_type: "embedding".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");

    // 5. 停用模型：不巡检，连接不应收到任何请求。
    let disabled_model_server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&disabled_model_server)
        .await;
    let disabled_model_conn = connections
        .create(
            connection_input("disabled-model-conn", &disabled_model_server.uri()),
            &audit,
        )
        .await
        .expect("创建连接失败");
    let disabled_model = models
        .create(
            SysModelInput {
                connection_id: disabled_model_conn.id,
                model: "disabled-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");
    models
        .set_status(
            disabled_model.id,
            disabled_model.version,
            "disabled",
            &audit,
        )
        .await
        .expect("停用模型失败");

    // 6. 停用连接下的启用模型：不巡检，连接不应收到任何请求。
    let disabled_conn_server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&disabled_conn_server)
        .await;
    let disabled_conn = connections
        .create(
            connection_input("disabled-conn", &disabled_conn_server.uri()),
            &audit,
        )
        .await
        .expect("创建连接失败");
    let orphan_model = models
        .create(
            SysModelInput {
                connection_id: disabled_conn.id,
                model: "orphan-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");
    let disabled_conn = match connections
        .set_status(disabled_conn.id, disabled_conn.version, "disabled", &audit)
        .await
        .expect("停用连接失败")
    {
        WriteResult::Ok(item) => item,
        other => panic!("停用连接应成功，实际：{other:?}"),
    };

    let actor = ProbeActor {
        actor: "tester".to_owned(),
        actor_id: None,
        actor_dept_id: None,
    };
    let summary = probe_all_active_models(&database, &scope, &actor)
        .await
        .expect("巡检失败");
    assert_eq!(summary.total, 4, "只巡检启用模型且连接启用");
    assert_eq!(summary.answerable, 1);
    assert_eq!(summary.auth_reachable, 2, "最小对话失败 + 非对话类型");
    assert_eq!(summary.unreachable, 1);

    // 回写结果正确，且不递增乐观锁版本。
    let ok = models
        .find(ok_model.id)
        .await
        .expect("查询失败")
        .expect("模型存在");
    assert_eq!(ok.probe_state, "answerable");
    assert!(ok.probe_reason.is_none());
    assert!(ok.probe_error.is_none());
    assert!(ok.probe_latency_ms.is_some());
    assert!(ok.probe_at.is_some());
    assert_eq!(ok.version, ok_model.version);

    let limited = models
        .find(limited_model.id)
        .await
        .expect("查询失败")
        .expect("模型存在");
    assert_eq!(limited.probe_state, "auth_reachable");
    assert_eq!(limited.probe_reason.as_deref(), Some("model_not_found"));
    let error = limited.probe_error.as_deref().expect("失败应有摘要");
    assert!(error.contains("404"), "摘要应保留状态码：{error}");
    assert!(!error.contains(SECRET), "摘要不得泄露密钥：{error}");

    let dead = models
        .find(dead_model.id)
        .await
        .expect("查询失败")
        .expect("模型存在");
    assert_eq!(dead.probe_state, "unreachable");
    assert_eq!(dead.probe_reason.as_deref(), Some("auth_failed"));

    let embed = models
        .find(embed_model.id)
        .await
        .expect("查询失败")
        .expect("模型存在");
    assert_eq!(embed.probe_state, "auth_reachable");
    assert_eq!(embed.probe_reason.as_deref(), Some("unsupported"));
    let note = embed.probe_error.as_deref().expect("非对话类型应带说明");
    assert!(note.contains("does not support chat probe"), "说明：{note}");

    // 停用模型与停用连接下的模型保持未探活。
    let skipped_model = models
        .find(disabled_model.id)
        .await
        .expect("查询失败")
        .expect("模型存在");
    assert_eq!(skipped_model.probe_state, "unknown");
    assert!(skipped_model.probe_at.is_none());
    let skipped_by_conn = models
        .find(orphan_model.id)
        .await
        .expect("查询失败")
        .expect("模型存在");
    assert_eq!(skipped_by_conn.probe_state, "unknown");
    assert!(skipped_by_conn.probe_at.is_none());
    assert_eq!(disabled_conn.status, "disabled");

    // 每个被巡检模型各写一条 batch 审计。
    let batch_audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'model.probe' AND actor = 'tester'
           AND detail_json ->> 'batch' = 'true'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询审计日志失败");
    assert_eq!(batch_audits, 4);

    cleanup_workspace(&mut connection, workspace_id).await;
}
