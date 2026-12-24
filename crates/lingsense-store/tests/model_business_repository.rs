//! 模型业务编码仓储与用量台账集成测试（默认忽略，需要本地 PostgreSQL）：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test model_business_repository -- --ignored`

use std::sync::OnceLock;

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::page::PageParams;
use lingsense_store::{
    Database, SysAuditEntry, SysModelBusinessFilter, SysModelBusinessInput,
    SysModelBusinessRepository, SysModelConnectionInput, SysModelConnectionRepository,
    SysModelInput, SysModelRepository, SysUsageRecordInput, SysUsageRepository, WorkspaceScope,
    WriteResult,
};
use sqlx::Connection;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";

fn ids() -> IdGenerator {
    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn next_id() -> SnowflakeId {
    ids().next_id()
}

async fn cleanup(connection: &mut sqlx::PgConnection, workspace_id: SnowflakeId) {
    for statement in [
        "DELETE FROM sys_usage_records WHERE workspace_id = $1",
        "DELETE FROM sys_model_businesses WHERE workspace_id = $1",
        "DELETE FROM sys_models WHERE workspace_id = $1",
        "DELETE FROM sys_model_connections WHERE workspace_id = $1",
        "DELETE FROM sys_audit_logs WHERE workspace_id = $1",
        "DELETE FROM sys_dict_items WHERE workspace_id = $1",
        "DELETE FROM sys_dict_types WHERE workspace_id = $1",
        "DELETE FROM sys_workspaces WHERE id = $1",
    ] {
        sqlx::query(statement)
            .bind(workspace_id.as_i64())
            .execute(&mut *connection)
            .await
            .expect("清理模型业务编码测试工作区失败");
    }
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

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn business_repository_manages_bindings_and_usage_biz_code() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let workspace_id = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind("model-business")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let audit = SysAuditEntry::new("test", "test.model.business");

    let connections = SysModelConnectionRepository::new(&database, &scope);
    let conn = connections
        .create(
            SysModelConnectionInput {
                name: "default".to_owned(),
                vendor: "openai".to_owned(),
                format: "openai".to_owned(),
                base_url: "https://api.example.com/v1".to_owned(),
                api_key: Some("sk-test-secret".to_owned()),
                proxy_url: Some("http://user:proxy-secret@127.0.0.1:7890".to_owned()),
                timeout_ms: 2_000,
            },
            &audit,
        )
        .await
        .expect("创建连接失败");
    let models = SysModelRepository::new(&database, &scope);
    let chat_model = models
        .create(
            SysModelInput {
                connection_id: conn.id,
                model: "gpt-4o-mini".to_owned(),
                model_type: "chat".to_owned(),
                context_window: Some(128_000),
            },
            &audit,
        )
        .await
        .expect("创建对话模型失败");
    let embedding_model = models
        .create(
            SysModelInput {
                connection_id: conn.id,
                model: "text-embedding-3-small".to_owned(),
                model_type: "embedding".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建嵌入模型失败");

    let businesses = SysModelBusinessRepository::new(&database, &scope);
    let created = businesses
        .create(
            SysModelBusinessInput {
                code: " kb.chat ".to_owned(),
                name: " 知识库对话 ".to_owned(),
                model_id: chat_model.id,
            },
            &audit,
        )
        .await
        .expect("创建业务编码失败");
    assert_eq!(created.code, "kb.chat");
    assert_eq!(created.name, "知识库对话");
    assert_eq!(created.model, "gpt-4o-mini");
    assert_eq!(created.model_type, "chat");
    assert_eq!(created.connection_id, conn.id);

    assert!(matches!(
        businesses
            .create(
                SysModelBusinessInput {
                    code: "kb.chat".to_owned(),
                    name: "重复".to_owned(),
                    model_id: chat_model.id,
                },
                &audit,
            )
            .await,
        Err(lingsense_store::StoreError::Conflict(_))
    ));

    let (items, total) = businesses
        .list(
            &SysModelBusinessFilter {
                keyword: Some("chat".to_owned()),
                status: None,
            },
            PageParams::new(None, None),
        )
        .await
        .expect("列表失败");
    assert_eq!(total, 1);
    assert_eq!(items.len(), 1);

    let target = businesses
        .resolve_target(" kb.chat ")
        .await
        .expect("解析调用目标失败")
        .expect("应命中业务编码");
    assert_eq!(target.biz_code, "kb.chat");
    assert_eq!(target.model, "gpt-4o-mini");
    assert_eq!(target.model_type, "chat");
    assert_eq!(target.context_window, Some(128_000));
    assert_eq!(target.api_key, "sk-test-secret");
    assert_eq!(
        target.proxy_url.as_deref(),
        Some("http://user:proxy-secret@127.0.0.1:7890")
    );
    assert_eq!(target.format, "openai");
    assert_eq!(target.business_status, "active");
    assert!(
        businesses
            .resolve_target("kb.missing")
            .await
            .expect("查询失败")
            .is_none()
    );

    // 版本冲突与更新绑定到嵌入模型。
    let stale = businesses
        .update(
            created.id,
            created.version + 99,
            SysModelBusinessInput {
                code: "kb.chat".to_owned(),
                name: "知识库对话".to_owned(),
                model_id: embedding_model.id,
            },
            &audit,
        )
        .await
        .expect("更新失败");
    assert!(matches!(stale, WriteResult::Conflict));
    let updated = match businesses
        .update(
            created.id,
            created.version,
            SysModelBusinessInput {
                code: "kb.embedding".to_owned(),
                name: "知识库嵌入".to_owned(),
                model_id: embedding_model.id,
            },
            &audit,
        )
        .await
        .expect("更新失败")
    {
        WriteResult::Ok(item) => item,
        _ => panic!("更新应成功"),
    };
    assert_eq!(updated.code, "kb.embedding");
    assert_eq!(updated.model_type, "embedding");
    assert_eq!(updated.version, created.version + 1);

    // 启停与解析结果。
    let disabled = match businesses
        .set_status(updated.id, updated.version, "disabled", &audit)
        .await
        .expect("启停失败")
    {
        WriteResult::Ok(item) => item,
        _ => panic!("启停应成功"),
    };
    assert_eq!(disabled.status, "disabled");
    let target = businesses
        .resolve_target("kb.embedding")
        .await
        .expect("解析失败")
        .expect("仍应解析到停用绑定");
    assert_eq!(target.business_status, "disabled");

    // 存在绑定关系时禁止删除模型。
    assert_eq!(
        models
            .delete(embedding_model.id, &audit)
            .await
            .expect("删除模型失败"),
        WriteResult::Conflict
    );

    // 删除绑定后可删除模型。
    assert_eq!(
        businesses
            .delete(updated.id, &audit)
            .await
            .expect("删除业务编码失败"),
        WriteResult::Ok(())
    );
    assert_eq!(
        models
            .delete(embedding_model.id, &audit)
            .await
            .expect("删除模型失败"),
        WriteResult::Ok(())
    );

    // 用量台账写入业务编码。
    let record_id = SysUsageRepository::new(&database, &scope)
        .record(SysUsageRecordInput {
            run_id: None,
            actor_id: None,
            model: "gpt-4o-mini".to_owned(),
            input_tokens: 7,
            output_tokens: 2,
            estimated: false,
            biz_code: Some("kb.chat".to_owned()),
        })
        .await
        .expect("写入用量失败");
    let stored: Option<String> =
        sqlx::query_scalar("SELECT biz_code FROM sys_usage_records WHERE id = $1")
            .bind(record_id.as_i64())
            .fetch_one(&mut connection)
            .await
            .expect("读取用量失败");
    assert_eq!(stored.as_deref(), Some("kb.chat"));

    cleanup(&mut connection, workspace_id).await;
}
