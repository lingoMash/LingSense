//! S04 数据层集成测试：迁移幂等、并发迁移只应用一次、WorkspaceScope 隔离。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test repository -- --ignored`

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use lingsense_core::page::PageParams;
use lingsense_store::{
    Database, FileWrite, PgScriptKv, SysAuditEntry, SysAuditRepository, SysFileInput,
    SysFileRepository, SysToolKvRepository, SysUserInput, SysUserRepository, SysUserUpdate,
    SysWorkspaceRepository, WorkspaceScope,
};
use serde_json::json;
use sqlx::Connection;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";

fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

/// 进程内共享的生成器，保证同一测试进程内 ID 不重复。
fn ids() -> IdGenerator {
    use std::sync::OnceLock;

    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn next_id() -> SnowflakeId {
    ids().next_id()
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn migrations_are_idempotent() {
    let database = Database::connect(&database_url(), 5, ids())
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
    let first = Database::connect(&url, 2, ids())
        .await
        .expect("创建首个连接池失败");
    let second = Database::connect(&url, 2, ids())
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
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let other_workspace = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(other_workspace.as_i64())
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
        .bind(other_workspace.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(other_workspace.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn kv_roundtrip_and_blocking_bridge_are_scoped() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let other_workspace = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(other_workspace.as_i64())
        .bind("kv-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let default_scope = WorkspaceScope::bootstrap();
    let other_scope = WorkspaceScope::new(other_workspace);
    let default_kv = SysToolKvRepository::new(&database, &default_scope);
    let other_kv = SysToolKvRepository::new(&database, &other_scope);
    let package = format!("test.kv.{}", next_id());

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
        .bind(default_scope.workspace_id().as_i64())
        .bind(other_workspace.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理 KV 失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(other_workspace.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn authz_base_migration_supports_chinese_username_and_multi_roles() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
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

    let base_columns: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns
         WHERE table_schema = 'public'
           AND table_name = 'sys_users'
           AND column_name IN ('created_dept_id', 'created_by', 'updated_by')",
    )
    .fetch_one(&mut connection)
    .await
    .expect("查询用户基础公共字段失败");
    assert_eq!(base_columns, 3, "用户域应引用基础公共字段");

    let admin_tools: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_role_tools AS role_tool
         JOIN sys_roles AS role
           ON role.workspace_id = role_tool.workspace_id AND role.id = role_tool.role_id
         WHERE role_tool.workspace_id = $1 AND role.code = 'admin' AND role_tool.tool_code = '*'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询 admin 授权失败");
    assert_eq!(admin_tools, 1, "admin 应拥有通配授权");

    let member_tools: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_role_tools AS role_tool
         JOIN sys_roles AS role
           ON role.workspace_id = role_tool.workspace_id AND role.id = role_tool.role_id
         WHERE role_tool.workspace_id = $1 AND role.code = 'member'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询 member 授权失败");
    assert!(member_tools > 0, "member 应有默认工具授权");

    let triggers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_trigger
         WHERE NOT tgisinternal
           AND tgname IN (
               'sys_member_roles_bump_authz',
               'sys_role_tools_bump_authz',
               'sys_role_menus_bump_authz',
               'sys_role_depts_bump_authz',
               'sys_roles_bump_authz'
           )",
    )
    .fetch_one(&mut connection)
    .await
    .expect("查询授权版本触发器失败");
    assert_eq!(triggers, 5, "授权相关变更应递增 authz_version");

    let user_id = next_id();
    let username = format!("测试用户{user_id}");
    sqlx::query(
        "INSERT INTO sys_users (id, username, nickname, email, password_hash)
         VALUES ($1, $2, '测试用户', NULL, 'test')",
    )
    .bind(user_id.as_i64())
    .bind(&username)
    .execute(&mut connection)
    .await
    .expect("中文用户名应可写入");

    let before: i64 = sqlx::query_scalar("SELECT authz_version FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(&mut connection)
        .await
        .expect("读取授权版本失败");

    sqlx::query(
        "INSERT INTO sys_member_roles (workspace_id, user_id, role_id)
         SELECT $1, $2, id FROM sys_roles
         WHERE workspace_id = $1 AND code = 'member'",
    )
    .bind(workspace_id.as_i64())
    .bind(user_id.as_i64())
    .execute(&mut connection)
    .await
    .expect("写入角色失败");
    sqlx::query(
        "INSERT INTO sys_member_roles (workspace_id, user_id, role_id)
         SELECT $1, $2, id FROM sys_roles
         WHERE workspace_id = $1 AND code = 'viewer'",
    )
    .bind(workspace_id.as_i64())
    .bind(user_id.as_i64())
    .execute(&mut connection)
    .await
    .expect("写入第二个角色失败");

    let after: i64 = sqlx::query_scalar("SELECT authz_version FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(&mut connection)
        .await
        .expect("读取授权版本失败");
    assert_eq!(after, before + 2, "每个角色变更都应递增授权版本");

    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT role.code
         FROM sys_member_roles AS member_role
         JOIN sys_roles AS role
           ON role.workspace_id = member_role.workspace_id AND role.id = member_role.role_id
         WHERE member_role.workspace_id = $1 AND member_role.user_id = $2
         ORDER BY role.code",
    )
    .bind(workspace_id.as_i64())
    .bind(user_id.as_i64())
    .fetch_all(&mut connection)
    .await
    .expect("读取多角色失败");
    assert_eq!(roles, vec!["member".to_owned(), "viewer".to_owned()]);

    sqlx::query("DELETE FROM sys_member_roles WHERE workspace_id = $1 AND user_id = $2")
        .bind(workspace_id.as_i64())
        .bind(user_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理角色失败");
    sqlx::query("DELETE FROM sys_users WHERE id = $1")
        .bind(user_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理用户失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn user_repository_stamps_base_fields_from_actor_context() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let scope = WorkspaceScope::bootstrap();
    let repository = SysUserRepository::new(&database, &scope);
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");

    let creator_id = next_id();
    sqlx::query(
        "INSERT INTO sys_users (id, username, nickname, password_hash)
         VALUES ($1, $2, '创建者', 'test')",
    )
    .bind(creator_id.as_i64())
    .bind(format!("creator{creator_id}"))
    .execute(&mut connection)
    .await
    .expect("写入创建者失败");

    let audit = SysAuditEntry::new("test", "test.user.base_fields")
        .with_actor_context(Some(creator_id), None);
    let created = repository
        .create(
            SysUserInput {
                username: format!("base{creator_id}"),
                nickname: "公共字段用户".to_owned(),
                email: None,
                dept_id: None,
                role_ids: Vec::new(),
                position_ids: Vec::new(),
                status: "active".to_owned(),
                password_hash: "test".to_owned(),
                is_super_admin: false,
            },
            &audit,
        )
        .await
        .expect("创建用户失败");
    assert_eq!(created.audit.created_by, Some(creator_id));
    assert_eq!(created.audit.updated_by, None);

    let loaded = repository
        .find(created.id)
        .await
        .expect("读取用户失败")
        .expect("用户应存在");
    assert_eq!(loaded.audit.created_by, Some(creator_id));
    assert_eq!(loaded.audit.updated_by, None);

    let result = repository
        .update(
            created.id,
            created.version,
            SysUserUpdate {
                nickname: "公共字段用户（已更新）".to_owned(),
                email: None,
                dept_id: None,
                role_ids: Vec::new(),
                position_ids: Vec::new(),
                status: "active".to_owned(),
                is_super_admin: false,
            },
            &audit,
        )
        .await
        .expect("更新用户失败");
    let lingsense_store::WriteResult::Ok(updated) = result else {
        panic!("更新应成功");
    };
    assert_eq!(updated.audit.created_by, Some(creator_id));
    assert_eq!(updated.audit.updated_by, Some(creator_id));

    sqlx::query("DELETE FROM sys_users WHERE id = ANY($1)")
        .bind(vec![created.id.as_i64(), creator_id.as_i64()])
        .execute(&mut connection)
        .await
        .expect("清理用户失败");
    sqlx::query("DELETE FROM sys_audit_logs WHERE action = $1")
        .bind("test.user.base_fields")
        .execute(&mut connection)
        .await
        .expect("清理审计失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn file_repository_deduplicates_by_hash_within_workspace() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let scope = WorkspaceScope::bootstrap();
    let repository = SysFileRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.file.upload");

    let folder_name = format!("测试目录-{}", next_id());
    let folder = repository
        .create_folder(&folder_name, None, &audit)
        .await
        .expect("创建目录失败");
    assert_eq!(folder.name, folder_name);

    let hash = format!("{:064x}", next_id().as_i64());
    let original_name = format!("附件-{}.txt", next_id());
    let input = || SysFileInput {
        folder_id: Some(folder.id),
        hash: hash.clone(),
        size_bytes: 11,
        content_type: Some("text/plain".to_owned()),
        original_name: original_name.clone(),
        object_key: format!("files/test/{hash}"),
    };

    let first = repository
        .create_file(input(), &audit)
        .await
        .expect("首次写入文件失败");
    let created = match first {
        FileWrite::Created(file) => file,
        FileWrite::Deduplicated(file) => panic!("首次写入不应去重：{:?}", file.id),
    };
    assert_eq!(created.hash, hash);
    assert_eq!(created.original_name, original_name);

    let second = repository
        .create_file(
            SysFileInput {
                original_name: "another.txt".to_owned(),
                ..input()
            },
            &audit,
        )
        .await
        .expect("重复写入文件失败");
    let FileWrite::Deduplicated(existing) = second else {
        panic!("同 hash 应命中已有文件");
    };
    assert_eq!(existing.id, created.id);
    assert_eq!(
        existing.original_name, original_name,
        "应沿用首次上传的原始名"
    );

    let (files, total) = repository
        .list_files(
            Some(folder.id),
            Some("附件-"),
            PageParams::new(Some(1), Some(10)),
        )
        .await
        .expect("列出目录文件失败");
    assert_eq!(total, 1);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].id, created.id);

    let found = repository
        .find_file_by_hash(&hash)
        .await
        .expect("按 hash 读取失败")
        .expect("应能按 hash 找到文件");
    assert_eq!(found.id, created.id);

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("DELETE FROM sys_files WHERE workspace_id = $1 AND hash = $2")
        .bind(scope.workspace_id().as_i64())
        .bind(&hash)
        .execute(&mut connection)
        .await
        .expect("清理文件失败");
    sqlx::query("DELETE FROM sys_file_folders WHERE workspace_id = $1 AND id = $2")
        .bind(scope.workspace_id().as_i64())
        .bind(folder.id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理目录失败");
    sqlx::query("DELETE FROM sys_audit_logs WHERE action = $1")
        .bind("test.file.upload")
        .execute(&mut connection)
        .await
        .expect("清理审计失败");
}
