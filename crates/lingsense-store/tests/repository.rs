//! S04 数据层集成测试：迁移幂等、并发迁移只应用一次、WorkspaceScope 隔离。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test repository -- --ignored`

use lingsense_core::kv::KvStore;
use lingsense_store::{
    Database, PgScriptKv, SysAuditEntry, SysAuditRepository, SysToolKvRepository,
    SysWorkspaceRepository, WorkspaceScope,
};
use serde_json::json;
use sqlx::Connection;
use uuid::Uuid;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";

fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn migrations_are_idempotent() {
    let database = Database::connect(&database_url(), 5)
        .await
        .expect("创建连接池失败");

    let first = database.migrate().await.expect("首次迁移失败");
    let second = database.migrate().await.expect("重复迁移失败");

    assert!(first.applied >= 1, "至少应应用首个迁移");
    assert_eq!(second.applied, first.applied, "重复迁移不应新增版本");
    assert_eq!(second.latest_version, first.latest_version);
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn concurrent_migrations_apply_each_version_once() {
    let url = database_url();
    let first = Database::connect(&url, 2)
        .await
        .expect("创建首个连接池失败");
    let second = Database::connect(&url, 2)
        .await
        .expect("创建第二个连接池失败");

    let (first_result, second_result) = tokio::join!(first.migrate(), second.migrate());
    let first_result = first_result.expect("首个实例迁移失败");
    let second_result = second_result.expect("第二个实例迁移失败");
    assert_eq!(first_result.latest_version, second_result.latest_version);

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let duplicates: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM (
             SELECT version FROM _sqlx_migrations GROUP BY version HAVING count(*) > 1
         ) duplicated",
    )
    .fetch_one(&mut connection)
    .await
    .expect("查询迁移版本失败");
    assert_eq!(duplicates, 0, "同一版本不应被应用两次");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn workspace_scope_isolates_reads_and_writes() {
    let url = database_url();
    let database = Database::connect(&url, 5).await.expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let other_workspace = Uuid::now_v7();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(other_workspace)
        .bind("scope-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let default_scope = WorkspaceScope::bootstrap();
    let other_scope = WorkspaceScope::new(other_workspace);
    let default_audit = SysAuditRepository::new(&database, &default_scope);
    let other_audit = SysAuditRepository::new(&database, &other_scope);

    default_audit
        .record(SysAuditEntry::new("test", "test.scope.default"))
        .await
        .expect("写入默认工作区审计失败");
    other_audit
        .record(SysAuditEntry::new("test", "test.scope.other"))
        .await
        .expect("写入测试工作区审计失败");

    let default_logs = default_audit
        .list_recent(200)
        .await
        .expect("读取默认审计失败");
    assert!(
        default_logs
            .iter()
            .any(|log| log.action == "test.scope.default"),
        "默认范围应读到本工作区审计"
    );
    assert!(
        default_logs
            .iter()
            .all(|log| log.action != "test.scope.other"),
        "默认范围不应读到其他工作区审计"
    );

    let other_logs = other_audit
        .list_recent(200)
        .await
        .expect("读取测试审计失败");
    assert_eq!(other_logs.len(), 1, "测试工作区只应读到自己的审计");
    assert_eq!(other_logs[0].action, "test.scope.other");

    let other_workspace_row = SysWorkspaceRepository::new(&database, &other_scope)
        .current()
        .await
        .expect("读取测试工作区失败")
        .expect("测试工作区应存在");
    assert_eq!(other_workspace_row.name, "scope-test");

    let default_workspace_row = SysWorkspaceRepository::new(&database, &default_scope)
        .current()
        .await
        .expect("读取默认工作区失败")
        .expect("默认工作区应存在");
    assert_ne!(default_workspace_row.id, other_workspace);

    // sys_audit_logs 对 workspace 是 RESTRICT，先清审计再删测试工作区。
    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(other_workspace)
        .execute(&mut connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(other_workspace)
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn kv_roundtrip_and_blocking_bridge_are_scoped() {
    let url = database_url();
    let database = Database::connect(&url, 5).await.expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let other_workspace = Uuid::now_v7();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(other_workspace)
        .bind("kv-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let default_scope = WorkspaceScope::bootstrap();
    let other_scope = WorkspaceScope::new(other_workspace);
    let default_kv = SysToolKvRepository::new(&database, &default_scope);
    let other_kv = SysToolKvRepository::new(&database, &other_scope);
    let package = format!("test.kv.{}", Uuid::now_v7());

    default_kv
        .set(&package, "alpha", &json!({ "value": 1 }))
        .await
        .expect("写入默认工作区 KV 失败");
    default_kv
        .set(&package, "beta", &json!({ "value": 2 }))
        .await
        .expect("写入默认工作区 KV 失败");

    assert_eq!(
        default_kv
            .get(&package, "alpha")
            .await
            .expect("读取默认工作区 KV 失败"),
        Some(json!({ "value": 1 }))
    );
    assert_eq!(
        default_kv
            .list(&package, Some("a"))
            .await
            .expect("列出默认工作区 KV 失败"),
        vec!["alpha".to_owned()]
    );
    assert!(
        other_kv
            .get(&package, "alpha")
            .await
            .expect("读取测试工作区 KV 失败")
            .is_none(),
        "跨工作区不可见"
    );

    // 同步桥接必须在阻塞线程中调用，模拟 Rhai Host API。
    let bridge = PgScriptKv::new(database.clone(), tokio::runtime::Handle::current());
    let workspace_id = default_scope.workspace_id();
    let package_clone = package.clone();
    tokio::task::spawn_blocking(move || {
        bridge
            .set(workspace_id, &package_clone, "gamma", json!(3))
            .expect("桥接写入失败");
        bridge
            .get(workspace_id, &package_clone, "gamma")
            .expect("桥接读取失败")
    })
    .await
    .expect("阻塞任务失败")
    .expect("桥接结果失败");
    assert_eq!(
        default_kv
            .get(&package, "gamma")
            .await
            .expect("读取桥接写入失败"),
        Some(json!(3))
    );

    assert!(
        default_kv
            .delete(&package, "alpha")
            .await
            .expect("删除 KV 失败")
    );
    sqlx::query("DELETE FROM sys_tool_kv WHERE workspace_id IN ($1, $2)")
        .bind(default_scope.workspace_id())
        .bind(other_workspace)
        .execute(&mut connection)
        .await
        .expect("清理 KV 失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(other_workspace)
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn authz_base_migration_supports_chinese_username_and_multi_roles() {
    let url = database_url();
    let database = Database::connect(&url, 5).await.expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let workspace_id = WorkspaceScope::bootstrap().workspace_id();

    let role_column: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns
         WHERE table_schema = 'public'
           AND table_name = 'sys_memberships'
           AND column_name = 'role'",
    )
    .fetch_one(&mut connection)
    .await
    .expect("查询 memberships.role 失败");
    assert_eq!(role_column, 0, "角色应迁移到 sys_member_roles");

    let email_nullable: String = sqlx::query_scalar(
        "SELECT is_nullable FROM information_schema.columns
         WHERE table_name = 'sys_users' AND column_name = 'email'",
    )
    .fetch_one(&mut connection)
    .await
    .expect("查询 email 可空性失败");
    assert_eq!(email_nullable, "YES", "邮箱应为可选");

    let admin_tools: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_role_tools
         WHERE workspace_id = $1 AND role = 'admin' AND tool_code = '*'",
    )
    .bind(workspace_id)
    .fetch_one(&mut connection)
    .await
    .expect("查询 admin 授权失败");
    assert_eq!(admin_tools, 1, "admin 应拥有通配授权");

    let member_tools: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_role_tools WHERE workspace_id = $1 AND role = 'member'",
    )
    .bind(workspace_id)
    .fetch_one(&mut connection)
    .await
    .expect("查询 member 授权失败");
    assert!(member_tools > 0, "member 应有默认工具授权");

    let triggers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_trigger
         WHERE NOT tgisinternal
           AND tgname IN ('sys_member_roles_bump_authz', 'sys_role_tools_bump_authz')",
    )
    .fetch_one(&mut connection)
    .await
    .expect("查询授权版本触发器失败");
    assert_eq!(triggers, 2, "角色与工具授权变更应递增 authz_version");

    let user_id = Uuid::now_v7();
    let username = format!("测试用户{user_id}");
    sqlx::query(
        "INSERT INTO sys_users (id, username, display_name, email, password_hash)
         VALUES ($1, $2, '测试用户', NULL, 'test')",
    )
    .bind(user_id)
    .bind(&username)
    .execute(&mut connection)
    .await
    .expect("中文用户名应可写入");

    let before: i64 = sqlx::query_scalar("SELECT authz_version FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_one(&mut connection)
        .await
        .expect("读取授权版本失败");

    sqlx::query(
        "INSERT INTO sys_member_roles (workspace_id, user_id, role) VALUES ($1, $2, 'member')",
    )
    .bind(workspace_id)
    .bind(user_id)
    .execute(&mut connection)
    .await
    .expect("写入角色失败");
    sqlx::query(
        "INSERT INTO sys_member_roles (workspace_id, user_id, role) VALUES ($1, $2, 'viewer')",
    )
    .bind(workspace_id)
    .bind(user_id)
    .execute(&mut connection)
    .await
    .expect("写入第二个角色失败");

    let after: i64 = sqlx::query_scalar("SELECT authz_version FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_one(&mut connection)
        .await
        .expect("读取授权版本失败");
    assert_eq!(after, before + 2, "每个角色变更都应递增授权版本");

    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT role FROM sys_member_roles
         WHERE workspace_id = $1 AND user_id = $2 ORDER BY role",
    )
    .bind(workspace_id)
    .bind(user_id)
    .fetch_all(&mut connection)
    .await
    .expect("读取多角色失败");
    assert_eq!(roles, vec!["member".to_owned(), "viewer".to_owned()]);

    sqlx::query("DELETE FROM sys_member_roles WHERE workspace_id = $1 AND user_id = $2")
        .bind(workspace_id)
        .bind(user_id)
        .execute(&mut connection)
        .await
        .expect("清理角色失败");
    sqlx::query("DELETE FROM sys_users WHERE id = $1")
        .bind(user_id)
        .execute(&mut connection)
        .await
        .expect("清理用户失败");
}
