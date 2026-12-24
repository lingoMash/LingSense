//! 首次启动 `[model]` 种子导入集成测试：空表导入、已有连接跳过、配置不完整跳过与重复调用幂等。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-api --test model_seed -- --ignored`

use std::sync::OnceLock;

use lingsense_api::model_seed::{SEED_CONNECTION_NAME, SeedOutcome, import_model_seed};
use lingsense_core::config::ModelConfig;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::page::PageParams;
use lingsense_store::{
    Database, SysModelConnectionInput, SysModelConnectionRepository, SysModelFilter,
    SysModelRepository, WorkspaceScope, WriteResult,
};
use sqlx::Connection;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";
const SECRET: &str = "sk-seed-abcdefgh1234";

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
    let item_id = next_id();
    sqlx::query(
        "INSERT INTO sys_dict_items
             (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
         VALUES ($1, $2, $3, '对话', 'chat', 'success', 10, 'active', false)",
    )
    .bind(item_id.as_i64())
    .bind(workspace_id.as_i64())
    .bind(type_id.as_i64())
    .execute(&mut *connection)
    .await
    .expect("写入模型类型字典项失败");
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

fn seed_config() -> ModelConfig {
    ModelConfig {
        provider: "openai".to_owned(),
        base_url: "https://api.example.com/v1".to_owned(),
        api_key: SECRET.to_owned(),
        name: "gpt-4o-mini".to_owned(),
        timeout_ms: 30_000,
    }
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn seed_import_is_idempotent_and_respects_existing_configuration() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = test_workspace(&url, "model-seed").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let connections = SysModelConnectionRepository::new(&database, &scope);
    let models = SysModelRepository::new(&database, &scope);

    // 空表 + 配置不完整：跳过并给出原因，不创建任何连接。
    let incomplete = ModelConfig {
        api_key: String::new(),
        ..seed_config()
    };
    let skipped = import_model_seed(&database, &scope, &incomplete)
        .await
        .expect("配置不完整不应是存储错误");
    assert!(
        matches!(&skipped, SeedOutcome::SkippedInvalidConfig(reason) if reason.contains("api_key")),
        "配置不完整应跳过并说明原因：{skipped:?}"
    );
    assert!(!connections.exists_any().await.expect("判空失败"));

    // 空表 + 配置完整：导入 default 连接与 chat 模型。
    let imported = import_model_seed(&database, &scope, &seed_config())
        .await
        .expect("种子导入失败");
    let (connection_id, model_id) = match imported {
        SeedOutcome::Imported {
            connection_id,
            model_id,
        } => (connection_id, model_id),
        other => panic!("应导入成功，实际：{other:?}"),
    };

    // 经仓储接口读出新导入的连接与模型。
    let (listed_connections, total) = connections
        .list(None, None, PageParams::new(Some(1), Some(10)))
        .await
        .expect("读取连接列表失败");
    assert_eq!(total, 1);
    let created = &listed_connections[0];
    assert_eq!(created.id, connection_id);
    assert_eq!(created.name, SEED_CONNECTION_NAME);
    assert_eq!(created.vendor, "openai");
    assert_eq!(created.format, "openai");
    assert_eq!(created.base_url, "https://api.example.com/v1");
    assert_eq!(created.timeout_ms, 30_000);
    assert_eq!(created.status, "active");
    assert_eq!(created.probe_state, "unknown");
    assert!(created.has_api_key);
    assert_eq!(created.api_key_masked.as_deref(), Some("sk-****1234"));

    let (listed_models, model_total) = models
        .list(
            &SysModelFilter::default(),
            PageParams::new(Some(1), Some(10)),
        )
        .await
        .expect("读取模型列表失败");
    assert_eq!(model_total, 1);
    let model = &listed_models[0];
    assert_eq!(model.id, model_id);
    assert_eq!(model.connection_id, connection_id);
    assert_eq!(model.model, "gpt-4o-mini");
    assert_eq!(model.model_type, "chat");
    assert_eq!(model.status, "active");
    assert_eq!(model.probe_state, "unknown");

    // 导入留下审计记录，且细节不含明文密钥。
    let audit_rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT action, detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND actor = 'system.model_seed'
         ORDER BY action",
    )
    .bind(workspace_id.as_i64())
    .fetch_all(&mut connection)
    .await
    .expect("查询审计日志失败");
    assert_eq!(audit_rows.len(), 2, "连接与模型各留一条审计");
    for (action, detail) in &audit_rows {
        assert!(
            matches!(action.as_str(), "model.connection.create" | "model.create"),
            "审计动作：{action}"
        );
        assert_eq!(detail["seed"], serde_json::json!(true));
        assert!(
            !detail.to_string().contains(SECRET),
            "审计细节不得包含明文密钥：{detail}"
        );
    }

    // 在线修改后再次调用：已有连接跳过，不重复创建、不覆盖在线修改。
    let renamed = connections
        .update(
            connection_id,
            created.version,
            SysModelConnectionInput {
                name: "default".to_owned(),
                vendor: "openai".to_owned(),
                format: "openai".to_owned(),
                base_url: "https://proxy.example.com/v1".to_owned(),
                api_key: None,
                proxy_url: None,
                timeout_ms: 45_000,
            },
            &lingsense_store::SysAuditEntry::new("test", "test.online-edit"),
        )
        .await
        .expect("在线修改连接失败");
    assert!(matches!(renamed, WriteResult::Ok(_)));

    let mut changed = seed_config();
    changed.base_url = "https://other.example.com/v1".to_owned();
    changed.name = "other-model".to_owned();
    let repeated = import_model_seed(&database, &scope, &changed)
        .await
        .expect("重复导入不应是存储错误");
    assert_eq!(repeated, SeedOutcome::SkippedExisting);
    let (after_connections, after_total) = connections
        .list(None, None, PageParams::new(Some(1), Some(10)))
        .await
        .expect("读取连接列表失败");
    assert_eq!(after_total, 1, "不重复创建连接");
    assert_eq!(
        after_connections[0].base_url, "https://proxy.example.com/v1",
        "不覆盖在线修改"
    );
    assert_eq!(after_connections[0].timeout_ms, 45_000);
    let (after_models, after_model_total) = models
        .list(
            &SysModelFilter::default(),
            PageParams::new(Some(1), Some(10)),
        )
        .await
        .expect("读取模型列表失败");
    assert_eq!(after_model_total, 1, "不重复创建模型");
    assert_eq!(after_models[0].model, "gpt-4o-mini");

    cleanup_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn seed_import_allows_credential_optional_provider() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = test_workspace(&url, "model-seed-ollama").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);

    let config = ModelConfig {
        provider: "ollama".to_owned(),
        base_url: "http://localhost:11434/v1".to_owned(),
        api_key: String::new(),
        name: "qwen3:4b".to_owned(),
        timeout_ms: 60_000,
    };
    let outcome = import_model_seed(&database, &scope, &config)
        .await
        .expect("免认证供应商导入失败");
    assert!(
        matches!(outcome, SeedOutcome::Imported { .. }),
        "免认证供应商允许空密钥导入：{outcome:?}"
    );
    let connections = SysModelConnectionRepository::new(&database, &scope);
    let (listed, total) = connections
        .list(None, None, PageParams::new(Some(1), Some(10)))
        .await
        .expect("读取连接列表失败");
    assert_eq!(total, 1);
    assert_eq!(listed[0].vendor, "ollama");
    assert!(!listed[0].has_api_key);
    assert!(listed[0].api_key_masked.is_none());

    cleanup_workspace(&mut connection, workspace_id).await;
}
