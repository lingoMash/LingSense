//! S04 数据层集成测试：迁移幂等、并发迁移只应用一次、WorkspaceScope 隔离。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test repository -- --ignored`

use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use futures::StreamExt;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use lingsense_core::page::PageParams;
use lingsense_schedule::FireOutcome;
use lingsense_store::{
    BlobClient, DataScope, Database, PgScriptKv, ProbeWrite, RUN_ERROR_RUNNER_LOST,
    RUN_STATUS_FAILED, RUN_STATUS_QUEUED, RUN_STATUS_RUNNING, RUN_STATUS_SUCCEEDED, RoleQueryScope,
    RoleVisibilityFilter, SCHEDULE_STATUS_ACTIVE, SCHEDULE_STATUS_ARCHIVED,
    SCHEDULE_STATUS_COMPLETED, SCHEDULE_STATUS_DRAFT, SCHEDULE_STATUS_PAUSED, StoreError,
    SysAuditEntry, SysAuditFilter, SysAuditRepository, SysDepartmentInput, SysDepartmentRepository,
    SysFileInput, SysFileRepository, SysLoginLogEntry, SysLoginLogFilter, SysLoginLogRepository,
    SysModelConnectionInput, SysModelConnectionRepository, SysModelFilter, SysModelInput,
    SysModelRepository, SysModelUpdate, SysRoleRepository, SysScheduleCounts, SysScheduleCreate,
    SysScheduleFilter, SysScheduleInput, SysScheduleManualTrigger, SysScheduleRepository,
    SysScheduleRunFinish, SysScheduleSnapshot, SysSchedulerLeaseRepository, SysToolGroupStat,
    SysToolInput, SysToolKvRepository, SysToolReconcile, SysToolRepository, SysUserInput,
    SysUserListFilter, SysUserRepository, SysUserUpdate, SysWorkspaceRepository,
    TARGET_KIND_SCRIPT, TOOL_SOURCE_BUILTIN, TOOL_SOURCE_MANUAL, TOOL_SOURCE_SCRIPT,
    TOOL_STATUS_ACTIVE, TOOL_STATUS_DISABLED, TRIGGER_KIND_CRON, TRIGGER_KIND_ONCE, WorkspaceScope,
    WriteResult, file_object_key, pending_object_key,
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
async fn file_records_share_content_and_delete_by_reference() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let scope = WorkspaceScope::bootstrap();
    let repository = SysFileRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.file.shared");

    let folder_a = repository
        .create_folder(&format!("测试目录A-{}", next_id()), None, &audit)
        .await
        .expect("创建目录A失败");
    let folder_b = repository
        .create_folder(&format!("测试目录B-{}", next_id()), None, &audit)
        .await
        .expect("创建目录B失败");

    let hash = format!("{:064x}", next_id().as_i64());
    let object_key = format!("files/test/{hash}");
    let input = |folder_id, name: &str| SysFileInput {
        folder_id: Some(folder_id),
        hash: hash.clone(),
        size_bytes: 11,
        content_type: Some("text/plain".to_owned()),
        original_name: name.to_owned(),
        object_key: object_key.clone(),
    };

    let first = repository
        .create_file(
            input(folder_a.id, "附件.txt"),
            &audit,
            async |content_reused| {
                assert!(!content_reused, "首次写入不应复用对象内容");
                Ok(())
            },
        )
        .await
        .expect("首次写入文件失败");
    assert!(!first.content_reused);
    assert_eq!(first.file.hash, hash);
    assert_eq!(first.file.folder_id, Some(folder_a.id));

    let second = repository
        .create_file(
            input(folder_b.id, "副本.txt"),
            &audit,
            async |content_reused| {
                assert!(content_reused, "同内容写入应复用对象内容");
                Ok(())
            },
        )
        .await
        .expect("同内容写入第二目录失败");
    assert!(second.content_reused);
    assert_ne!(second.file.id, first.file.id);
    assert_eq!(second.file.folder_id, Some(folder_b.id));

    let other_hash = format!("{:064x}", next_id().as_i64());
    let appended = repository
        .create_file(
            SysFileInput {
                folder_id: Some(folder_a.id),
                hash: other_hash.clone(),
                size_bytes: 12,
                content_type: Some("text/plain".to_owned()),
                original_name: "附件.txt".to_owned(),
                object_key: format!("files/test/{other_hash}"),
            },
            &audit,
            async |content_reused| {
                assert!(!content_reused, "新内容不应复用对象内容");
                Ok(())
            },
        )
        .await
        .expect("同目录同名新内容写入失败");
    let (files, total) = repository
        .list_files(Some(folder_a.id), None, PageParams::new(Some(1), Some(10)))
        .await
        .expect("列出目录文件失败");
    assert_eq!(total, 2);
    assert!(files.iter().any(|file| file.id == first.file.id));
    assert!(files.iter().any(|file| file.id == appended.file.id));

    let found = repository
        .find_file_by_hash(&hash)
        .await
        .expect("按 hash 读取失败")
        .expect("应能按 hash 找到同内容记录");
    assert!(found.id == first.file.id || found.id == second.file.id);

    let cleaned = std::sync::Mutex::new(Vec::<String>::new());
    let deleted = repository
        .delete_file(first.file.id, &audit, async |key| {
            cleaned.lock().expect("cleaned lock").push(key.to_owned());
            Ok(())
        })
        .await
        .expect("删除第一条记录失败");
    assert!(matches!(deleted, WriteResult::Ok(_)));
    assert!(
        cleaned.lock().expect("cleaned lock").is_empty(),
        "仍有同内容引用时不应清理对象"
    );
    assert!(
        repository
            .find_file(first.file.id)
            .await
            .expect("读取文件失败")
            .is_none()
    );

    let deleted = repository
        .delete_file(second.file.id, &audit, async |key| {
            cleaned.lock().expect("cleaned lock").push(key.to_owned());
            Ok(())
        })
        .await
        .expect("删除最后一条同内容记录失败");
    assert!(matches!(deleted, WriteResult::Ok(_)));
    {
        let cleaned = cleaned.lock().expect("cleaned lock");
        assert_eq!(cleaned.len(), 1, "删除最后一条引用时应清理对象");
        assert_eq!(cleaned[0], object_key);
    }

    let _ = repository
        .delete_file(appended.file.id, &audit, async |_| Ok(()))
        .await
        .expect("清理追加记录失败");

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    for folder_id in [folder_a.id, folder_b.id] {
        sqlx::query("DELETE FROM sys_file_folders WHERE workspace_id = $1 AND id = $2")
            .bind(scope.workspace_id().as_i64())
            .bind(folder_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理目录失败");
    }
    sqlx::query("DELETE FROM sys_audit_logs WHERE action = $1")
        .bind("test.file.shared")
        .execute(&mut connection)
        .await
        .expect("清理审计失败");
}

async fn blob_client() -> BlobClient {
    let endpoint =
        std::env::var("S3_ENDPOINT").unwrap_or_else(|_| "http://localhost:9000".to_owned());
    let bucket = std::env::var("S3_BUCKET").unwrap_or_else(|_| "lingsense".to_owned());
    let access_key = std::env::var("S3_ACCESS_KEY").expect("需要 S3_ACCESS_KEY");
    let secret_key = std::env::var("S3_SECRET_KEY").expect("需要 S3_SECRET_KEY");
    BlobClient::connect(
        &endpoint,
        &bucket,
        &access_key,
        &secret_key,
        Duration::from_secs(5),
    )
    .await
    .expect("连接 MinIO 失败")
}

async fn read_object(client: &BlobClient, key: &str) -> Vec<u8> {
    let mut stream = client.download(key).await.expect("读取对象失败").stream;
    let mut collected = Vec::new();
    while let Some(chunk) = stream.next().await {
        collected.extend_from_slice(&chunk.expect("读取分块失败"));
    }
    collected
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL 与 MinIO 与访问凭据"]
async fn file_objects_are_shared_until_last_reference() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let blob = blob_client().await;

    let scope = WorkspaceScope::bootstrap();
    let repository = SysFileRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.file.object");

    let folder_a = repository
        .create_folder(&format!("对象目录A-{}", next_id()), None, &audit)
        .await
        .expect("创建目录A失败");
    let folder_b = repository
        .create_folder(&format!("对象目录B-{}", next_id()), None, &audit)
        .await
        .expect("创建目录B失败");

    let payload = b"hello".to_vec();
    let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".to_owned();
    let object_key = file_object_key(scope.workspace_id(), &hash);

    let pending_one = pending_object_key(scope.workspace_id(), next_id());
    let mut writer = blob.writer(&pending_one).await.expect("打开上传失败");
    writer.write(&payload).await.expect("写入待上传内容失败");
    writer.finish().await.expect("完成上传失败");
    let first = repository
        .create_file(
            SysFileInput {
                folder_id: Some(folder_a.id),
                hash: hash.clone(),
                size_bytes: payload.len() as i64,
                content_type: Some("text/plain".to_owned()),
                original_name: "hello.txt".to_owned(),
                object_key: object_key.clone(),
            },
            &audit,
            async |content_reused| {
                assert!(!content_reused, "首次上传应写入对象内容");
                blob.copy(&pending_one, &object_key).await
            },
        )
        .await
        .expect("首次落库失败");
    let _ = blob.delete(&pending_one).await;
    assert!(!first.content_reused);
    assert_eq!(read_object(&blob, &object_key).await, payload);

    let pending_two = pending_object_key(scope.workspace_id(), next_id());
    let mut writer = blob.writer(&pending_two).await.expect("打开上传失败");
    writer.write(&payload).await.expect("写入待上传内容失败");
    writer.finish().await.expect("完成上传失败");
    let second = repository
        .create_file(
            SysFileInput {
                folder_id: Some(folder_b.id),
                hash: hash.clone(),
                size_bytes: payload.len() as i64,
                content_type: Some("text/plain".to_owned()),
                original_name: "hello-copy.txt".to_owned(),
                object_key: object_key.clone(),
            },
            &audit,
            async |content_reused| {
                assert!(content_reused, "同内容上传应复用对象内容");
                Ok(())
            },
        )
        .await
        .expect("同内容落库失败");
    let _ = blob.delete(&pending_two).await;
    assert!(second.content_reused);
    assert_eq!(read_object(&blob, &object_key).await, payload);

    let deleted = repository
        .delete_file(first.file.id, &audit, async |key| blob.delete(key).await)
        .await
        .expect("删除第一条记录失败");
    assert!(matches!(deleted, WriteResult::Ok(_)));
    assert_eq!(
        read_object(&blob, &object_key).await,
        payload,
        "仍有记录引用时对象应保留"
    );
    assert!(
        repository
            .find_file(second.file.id)
            .await
            .expect("读取文件失败")
            .is_some()
    );

    let deleted = repository
        .delete_file(second.file.id, &audit, async |key| blob.delete(key).await)
        .await
        .expect("删除最后一条记录失败");
    assert!(matches!(deleted, WriteResult::Ok(_)));
    assert!(matches!(
        blob.download(&object_key).await,
        Err(StoreError::BlobNotFound(_))
    ));

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    for folder_id in [folder_a.id, folder_b.id] {
        sqlx::query("DELETE FROM sys_file_folders WHERE workspace_id = $1 AND id = $2")
            .bind(scope.workspace_id().as_i64())
            .bind(folder_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理目录失败");
    }
    sqlx::query("DELETE FROM sys_audit_logs WHERE action = $1")
        .bind("test.file.object")
        .execute(&mut connection)
        .await
        .expect("清理审计失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn role_queries_combine_visibility_and_data_scope() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let workspace_id = next_id();
    let root_dept = next_id();
    let child_dept = next_id();
    let sibling_dept = next_id();
    let root_user = next_id();
    let child_user = next_id();
    let sibling_user = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind("role-query-scope-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let departments = vec![
        (root_dept, None, String::new(), "总部"),
        (child_dept, Some(root_dept), root_dept.to_string(), "研发部"),
        (
            sibling_dept,
            Some(root_dept),
            root_dept.to_string(),
            "市场部",
        ),
    ];
    for (id, parent, ancestors, name) in departments {
        sqlx::query(
            "INSERT INTO sys_departments
                 (id, workspace_id, parent_id, ancestors, dept_type, name, sort, status, is_system)
             VALUES ($1, $2, $3, $4, 'department', $5, 0, 'active', false)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(parent.map(SnowflakeId::as_i64))
        .bind(&ancestors)
        .bind(name)
        .execute(&mut connection)
        .await
        .expect("写入测试部门失败");
    }

    for (user_id, dept_id) in [
        (root_user, root_dept),
        (child_user, child_dept),
        (sibling_user, sibling_dept),
    ] {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, dept_id)
             VALUES ($1, $2, '角色范围用户', 'test', $3)",
        )
        .bind(user_id.as_i64())
        .bind(format!("role{user_id}"))
        .bind(dept_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("写入测试用户失败");
    }

    let roles = vec![
        (
            "vis_root_only",
            "总部专属",
            Some(root_dept),
            "dept",
            Some(root_user),
            false,
        ),
        (
            "vis_root_shared",
            "总部及以下",
            Some(root_dept),
            "dept_and_children",
            Some(root_user),
            false,
        ),
        (
            "vis_child_own",
            "研发部角色",
            Some(child_dept),
            "dept",
            Some(root_user),
            false,
        ),
        (
            "vis_sibling",
            "市场部共享",
            Some(sibling_dept),
            "dept_and_children",
            Some(sibling_user),
            false,
        ),
        (
            "vis_global",
            "全局角色",
            None,
            "dept",
            Some(child_user),
            false,
        ),
        (
            "vis_system",
            "系统内置",
            Some(root_dept),
            "dept_and_children",
            None,
            true,
        ),
    ];
    for (code, name, dept_id, visibility, created_by, is_system) in roles {
        sqlx::query(
            "INSERT INTO sys_roles
                 (id, workspace_id, code, name, sort, data_scope, visibility, created_dept_id,
                  created_by, status, is_system, version)
             VALUES ($1, $2, $3, $4, 0, 'self', $5, $6, $7, 'active', $8, 1)",
        )
        .bind(next_id().as_i64())
        .bind(workspace_id.as_i64())
        .bind(code)
        .bind(name)
        .bind(visibility)
        .bind(dept_id.map(SnowflakeId::as_i64))
        .bind(created_by.map(SnowflakeId::as_i64))
        .bind(is_system)
        .execute(&mut connection)
        .await
        .expect("写入测试角色失败");
    }

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysRoleRepository::new(&database, &scope);
    let page = PageParams::new(Some(1), Some(50));
    let child_visibility = RoleVisibilityFilter::new(false, Some(child_dept));

    // 角色可见性放行上级共享角色，但数据范围只含研发部与本人：共享角色被收窄。
    let child_scope = RoleQueryScope::new(
        child_visibility.clone(),
        DataScope::new(false, vec![child_dept], Some(child_user)),
    );
    let (child_items, child_total) = repository
        .list(None, None, &child_scope, page)
        .await
        .expect("按研发部查询角色失败");
    assert_eq!(
        child_total, 3,
        "研发部应看到本部门角色、本人创建角色与系统内置角色"
    );
    assert_eq!(
        child_items
            .iter()
            .map(|role| role.code.as_str())
            .collect::<Vec<_>>(),
        vec!["vis_child_own", "vis_global", "vis_system"]
    );
    assert_eq!(
        repository
            .list_all(&child_scope)
            .await
            .expect("读取研发部角色选项失败")
            .len(),
        3
    );

    // 仅部门范围：本人创建但部门为空的角色不可见。
    let dept_only = RoleQueryScope::new(
        child_visibility.clone(),
        DataScope::new(false, vec![child_dept], None),
    );
    let (dept_items, dept_total) = repository
        .list(None, None, &dept_only, page)
        .await
        .expect("按研发部部门范围查询角色失败");
    assert_eq!(dept_total, 2);
    assert_eq!(
        dept_items
            .iter()
            .map(|role| role.code.as_str())
            .collect::<Vec<_>>(),
        vec!["vis_child_own", "vis_system"]
    );

    // 仅本人范围：本部门角色不可见，仅本人创建与系统内置可见。
    let self_only = RoleQueryScope::new(
        child_visibility.clone(),
        DataScope::new(false, Vec::new(), Some(child_user)),
    );
    let (self_items, self_total) = repository
        .list(None, None, &self_only, page)
        .await
        .expect("按本人范围查询角色失败");
    assert_eq!(self_total, 2);
    assert_eq!(
        self_items
            .iter()
            .map(|role| role.code.as_str())
            .collect::<Vec<_>>(),
        vec!["vis_global", "vis_system"]
    );

    let (all_items, all_total) = repository
        .list(None, None, &RoleQueryScope::unrestricted(), page)
        .await
        .expect("超管查询角色失败");
    assert_eq!(all_total, 6);
    assert_eq!(all_items.len(), 6);

    let role_id = |code: &str| {
        all_items
            .iter()
            .find(|role| role.code == code)
            .map(|role| role.id)
            .expect("测试角色应存在")
    };
    assert!(
        repository
            .find_visible(role_id("vis_root_shared"), &child_scope)
            .await
            .expect("研发部读取共享角色失败")
            .is_none(),
        "数据范围外的上级共享角色不应可见"
    );
    assert!(
        repository
            .find_visible(role_id("vis_child_own"), &dept_only)
            .await
            .expect("研发部读取本部门角色失败")
            .is_some(),
        "数据范围内的本部门角色应可见"
    );
    assert!(
        repository
            .find_visible(role_id("vis_sibling"), &child_scope)
            .await
            .expect("研发部读取市场部角色失败")
            .is_none(),
        "角色可见性外的兄弟部门角色不应可见"
    );

    sqlx::query("DELETE FROM sys_roles WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试角色失败");
    sqlx::query("DELETE FROM sys_users WHERE id = ANY($1)")
        .bind(vec![
            root_user.as_i64(),
            child_user.as_i64(),
            sibling_user.as_i64(),
        ])
        .execute(&mut connection)
        .await
        .expect("清理测试用户失败");
    sqlx::query("DELETE FROM sys_departments WHERE workspace_id = $1 AND parent_id IS NOT NULL")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理子部门失败");
    sqlx::query("DELETE FROM sys_departments WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理根部门失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn user_data_scope_filters_list_and_by_id_reads() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let workspace_id = next_id();
    let root_dept = next_id();
    let child_dept = next_id();
    let sibling_dept = next_id();
    let root_user = next_id();
    let child_user = next_id();
    let sibling_user = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind("user-data-scope-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let departments = vec![
        (root_dept, None, String::new(), "总部"),
        (child_dept, Some(root_dept), root_dept.to_string(), "研发部"),
        (
            sibling_dept,
            Some(root_dept),
            root_dept.to_string(),
            "市场部",
        ),
    ];
    for (id, parent, ancestors, name) in departments {
        sqlx::query(
            "INSERT INTO sys_departments
                 (id, workspace_id, parent_id, ancestors, dept_type, name, sort, status, is_system)
             VALUES ($1, $2, $3, $4, 'department', $5, 0, 'active', false)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(parent.map(SnowflakeId::as_i64))
        .bind(&ancestors)
        .bind(name)
        .execute(&mut connection)
        .await
        .expect("写入测试部门失败");
    }

    for (user_id, dept_id) in [
        (root_user, root_dept),
        (child_user, child_dept),
        (sibling_user, sibling_dept),
    ] {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, dept_id)
             VALUES ($1, $2, '数据范围用户', 'test', $3)",
        )
        .bind(user_id.as_i64())
        .bind(format!("scope{user_id}"))
        .bind(dept_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("写入测试用户失败");
        sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
            .bind(workspace_id.as_i64())
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("写入成员关系失败");
    }

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysUserRepository::new(&database, &scope);
    let page = PageParams::new(Some(1), Some(20));

    // 部门范围 + 本人：研发部用户与本人可见，兄弟部门不可见。
    let filter = SysUserListFilter {
        keyword: None,
        status: None,
        dept_id: None,
        page,
        data_scope: DataScope::new(false, vec![child_dept], Some(root_user)),
    };
    let (items, total) = repository
        .list(&filter)
        .await
        .expect("查询数据范围用户失败");
    assert_eq!(total, 2);
    let visible_ids: Vec<SnowflakeId> = items.iter().map(|item| item.user.id).collect();
    assert!(visible_ids.contains(&root_user), "本人范围应可见");
    assert!(visible_ids.contains(&child_user), "本部门范围应可见");
    assert!(!visible_ids.contains(&sibling_user), "兄弟部门不应可见");

    // 不含本人的部门范围：按 ID 读取他人应视为不存在。
    let dept_only = DataScope::new(false, vec![child_dept], None);
    assert!(
        repository
            .find_visible(root_user, &dept_only)
            .await
            .expect("读取本人用户失败")
            .is_none(),
        "部门范围不应包含范围外的本人"
    );
    assert!(
        repository
            .find_visible(child_user, &dept_only)
            .await
            .expect("读取本部门用户失败")
            .is_some(),
        "部门范围应包含本部门用户"
    );

    // 全部数据范围：全量可见。
    let (all_items, all_total) = repository
        .list(&SysUserListFilter {
            keyword: None,
            status: None,
            dept_id: None,
            page,
            data_scope: DataScope::unrestricted(),
        })
        .await
        .expect("查询全部数据范围失败");
    assert_eq!(all_total, 3);
    assert_eq!(all_items.len(), 3);

    sqlx::query("DELETE FROM sys_memberships WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理成员关系失败");
    sqlx::query("DELETE FROM sys_users WHERE id = ANY($1)")
        .bind(vec![
            root_user.as_i64(),
            child_user.as_i64(),
            sibling_user.as_i64(),
        ])
        .execute(&mut connection)
        .await
        .expect("清理测试用户失败");
    sqlx::query("DELETE FROM sys_departments WHERE workspace_id = $1 AND parent_id IS NOT NULL")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理子部门失败");
    sqlx::query("DELETE FROM sys_departments WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理根部门失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn department_writes_respect_data_scope() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let workspace_id = next_id();
    let root_dept = next_id();
    let child_dept = next_id();
    let grandchild_dept = next_id();
    let sibling_dept = next_id();
    let dict_type = next_id();
    let dict_item = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind("department-data-scope-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    sqlx::query(
        "INSERT INTO sys_dict_types (id, workspace_id, code, name)
         VALUES ($1, $2, 'sys_dept_type', '部门类型')",
    )
    .bind(dict_type.as_i64())
    .bind(workspace_id.as_i64())
    .execute(&mut connection)
    .await
    .expect("写入部门类型字典失败");
    sqlx::query(
        "INSERT INTO sys_dict_items (id, workspace_id, type_id, label, value)
         VALUES ($1, $2, $3, '部门', 'department')",
    )
    .bind(dict_item.as_i64())
    .bind(workspace_id.as_i64())
    .bind(dict_type.as_i64())
    .execute(&mut connection)
    .await
    .expect("写入部门类型字典项失败");

    let departments = vec![
        (root_dept, None, String::new(), "总部"),
        (child_dept, Some(root_dept), root_dept.to_string(), "研发部"),
        (
            grandchild_dept,
            Some(child_dept),
            format!("{},{}", root_dept, child_dept),
            "研发一组",
        ),
        (
            sibling_dept,
            Some(root_dept),
            root_dept.to_string(),
            "市场部",
        ),
    ];
    for (id, parent, ancestors, name) in departments {
        sqlx::query(
            "INSERT INTO sys_departments
                 (id, workspace_id, parent_id, ancestors, dept_type, name, sort, status, is_system)
             VALUES ($1, $2, $3, $4, 'department', $5, 0, 'active', false)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(parent.map(SnowflakeId::as_i64))
        .bind(&ancestors)
        .bind(name)
        .execute(&mut connection)
        .await
        .expect("写入测试部门失败");
    }

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysDepartmentRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.department.scope");
    let child_scope = DataScope::new(false, vec![child_dept], None);
    let input = |name: &str, parent: Option<SnowflakeId>| SysDepartmentInput {
        parent_id: parent,
        dept_type: "department".to_owned(),
        name: name.to_owned(),
        name_en: None,
        sort: 10,
        status: "active".to_owned(),
    };

    // 读：范围外的部门视为不存在。
    assert!(
        repository
            .find_visible(sibling_dept, &child_scope)
            .await
            .expect("读取兄弟部门失败")
            .is_none()
    );
    assert!(
        repository
            .find_visible(child_dept, &child_scope)
            .await
            .expect("读取本部门失败")
            .is_some()
    );

    // 写：范围外的改名与删除视为不存在，数据不变。
    let outside = repository
        .update(
            sibling_dept,
            1,
            input("市场部-越权", Some(root_dept)),
            &child_scope,
            &audit,
        )
        .await
        .expect("范围外更新不应报存储错误");
    assert!(matches!(outside, WriteResult::NotFound));
    let outside_delete = repository
        .delete(sibling_dept, &child_scope, &audit)
        .await
        .expect("范围外删除不应报存储错误");
    assert!(matches!(outside_delete, WriteResult::NotFound));

    // 范围内改名成功；父级不变时不要求父级在范围内。
    let WriteResult::Ok(renamed) = repository
        .update(
            child_dept,
            1,
            input("研发部-改名", Some(root_dept)),
            &child_scope,
            &audit,
        )
        .await
        .expect("范围内更新失败")
    else {
        panic!("范围内改名应成功");
    };
    assert_eq!(renamed.name, "研发部-改名");

    // 移动：目标子树或新父级越界都拒绝。
    let move_to_root = repository
        .update(
            renamed.id,
            renamed.version,
            input("研发部-改名", None),
            &child_scope,
            &audit,
        )
        .await;
    assert!(matches!(
        move_to_root,
        Err(lingsense_store::StoreError::Forbidden(_))
    ));
    let move_out = repository
        .update(
            renamed.id,
            renamed.version,
            input("研发部-改名", Some(sibling_dept)),
            &child_scope,
            &audit,
        )
        .await;
    assert!(matches!(
        move_out,
        Err(lingsense_store::StoreError::Forbidden(_))
    ));

    // 新建：父级越界或创建根部门都拒绝。
    let create_out = repository
        .create(input("越权新建", Some(sibling_dept)), &child_scope, &audit)
        .await;
    assert!(matches!(
        create_out,
        Err(lingsense_store::StoreError::Forbidden(_))
    ));
    let create_root = repository
        .create(input("越权根部门", None), &child_scope, &audit)
        .await;
    assert!(matches!(
        create_root,
        Err(lingsense_store::StoreError::Forbidden(_))
    ));

    // 范围内新建成功。
    let created = repository
        .create(
            input("研发一组-新建", Some(child_dept)),
            &child_scope,
            &audit,
        )
        .await
        .expect("范围内新建失败");
    assert_eq!(created.parent_id, Some(child_dept));

    // 全部范围不受限制。
    let unrestricted = DataScope::unrestricted();
    let all_update = repository
        .update(
            sibling_dept,
            1,
            input("市场部-改名", Some(root_dept)),
            &unrestricted,
            &audit,
        )
        .await
        .expect("全部范围更新失败");
    assert!(matches!(all_update, WriteResult::Ok(_)));

    sqlx::query("DELETE FROM sys_audit_logs WHERE action = $1")
        .bind("test.department.scope")
        .execute(&mut connection)
        .await
        .expect("清理审计失败");
    for _ in 0..8 {
        let deleted = sqlx::query(
            "DELETE FROM sys_departments AS dept
             WHERE dept.workspace_id = $1
               AND NOT EXISTS (
                   SELECT 1 FROM sys_departments AS child WHERE child.parent_id = dept.id
               )",
        )
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理部门失败");
        if deleted.rows_affected() == 0 {
            break;
        }
    }
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn login_log_repository_records_and_filters_by_scope() {
    let url = database_url();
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
        .bind("login-log-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysLoginLogRepository::new(&database, &scope);
    let marker = format!("login-{}", next_id());

    let success_id = repository
        .record(SysLoginLogEntry::success(&marker).with_client(
            Some("203.0.113.9".to_owned()),
            Some("test-agent".to_owned()),
            Some("req-1".to_owned()),
        ))
        .await
        .expect("写入成功登录失败");
    let failure_id =
        repository
            .record(
                SysLoginLogEntry::failure(format!("{marker}-missing"), "user_not_found")
                    .with_client(Some("203.0.113.10".to_owned()), None, None),
            )
            .await
            .expect("写入失败登录失败");

    let filter = SysLoginLogFilter {
        keyword: Some(marker.clone()),
        ..Default::default()
    };
    let (items, total) = repository
        .list(&filter, PageParams::new(Some(1), Some(10)))
        .await
        .expect("查询登录日志失败");
    assert_eq!(total, 2);
    assert_eq!(items.len(), 2);
    assert!(items.iter().any(|item| item.success));
    assert!(items.iter().any(|item| !item.success));

    let (failed, failed_total) = repository
        .list(
            &SysLoginLogFilter {
                success: Some(false),
                ..filter.clone()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按结果筛选失败");
    assert_eq!(failed_total, 1);
    assert_eq!(failed[0].reason.as_deref(), Some("user_not_found"));
    assert_eq!(failed[0].ip.as_deref(), Some("203.0.113.10"));

    let default_repository = SysLoginLogRepository::new(&database, &WorkspaceScope::bootstrap());
    let (default_items, default_total) = default_repository
        .list(&filter, PageParams::new(None, None))
        .await
        .expect("读取默认工作区登录日志失败");
    assert_eq!(default_total, 0, "默认工作区不应读到测试工作区登录日志");
    assert!(default_items.is_empty());

    sqlx::query("DELETE FROM sys_login_logs WHERE id = ANY($1)")
        .bind(vec![success_id.as_i64(), failure_id.as_i64()])
        .execute(&mut connection)
        .await
        .expect("清理登录日志失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn audit_repository_filters_by_action_and_target() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    let scope = WorkspaceScope::bootstrap();
    let repository = SysAuditRepository::new(&database, &scope);
    let marker = format!("test.audit.{}", next_id());

    let first_id = repository
        .record(
            SysAuditEntry::new("tester", format!("{marker}.create"))
                .target(format!("user:{marker}"))
                .detail(json!({ "field": "value" })),
        )
        .await
        .expect("写入操作日志失败");
    let second_id = repository
        .record(
            SysAuditEntry::new("tester", format!("{marker}.update"))
                .target(format!("user:{marker}")),
        )
        .await
        .expect("写入操作日志失败");

    let (items, total) = repository
        .list(
            &SysAuditFilter {
                action: Some(marker.clone()),
                ..Default::default()
            },
            PageParams::new(Some(1), Some(10)),
        )
        .await
        .expect("按动作筛选失败");
    assert_eq!(total, 2);
    assert_eq!(items.len(), 2);

    let (paged, paged_total) = repository
        .list(
            &SysAuditFilter {
                target: Some(marker.clone()),
                ..Default::default()
            },
            PageParams::new(Some(1), Some(1)),
        )
        .await
        .expect("按对象分页失败");
    assert_eq!(paged_total, 2);
    assert_eq!(paged.len(), 1);

    let (_, actor_total) = repository
        .list(
            &SysAuditFilter {
                actor: Some("tester".to_owned()),
                action: Some(marker.clone()),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按操作人筛选失败");
    assert_eq!(actor_total, 2);

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("DELETE FROM sys_audit_logs WHERE id = ANY($1)")
        .bind(vec![first_id.as_i64(), second_id.as_i64()])
        .execute(&mut connection)
        .await
        .expect("清理操作日志失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn tool_repository_registers_switches_and_reconciles() {
    let url = database_url();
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
        .bind("tool-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysToolRepository::new(&database, &scope);
    let user_list = SysToolInput {
        code: "user_list".to_owned(),
        name: "查询用户列表".to_owned(),
        name_en: Some("List users".to_owned()),
        description: "分页查询用户".to_owned(),
        description_en: None,
        parameters: json!({ "type": "object", "properties": {} }),
        source: TOOL_SOURCE_BUILTIN.to_owned(),
    };
    let user_get = SysToolInput {
        code: "user_get".to_owned(),
        name: "查询用户详情".to_owned(),
        name_en: None,
        description: "按 ID 查询用户".to_owned(),
        description_en: None,
        parameters: json!({ "type": "object", "properties": {} }),
        source: TOOL_SOURCE_BUILTIN.to_owned(),
    };

    let summary = repository
        .reconcile_builtin(&[user_list.clone(), user_get.clone()])
        .await
        .expect("首次对账失败");
    assert_eq!(
        summary,
        SysToolReconcile {
            registered: 2,
            updated: 0,
            disabled: 0,
        }
    );
    let enabled = repository.list_enabled().await.expect("查询启用工具失败");
    let codes: Vec<&str> = enabled.iter().map(|item| item.code.as_str()).collect();
    assert_eq!(codes, vec!["user_get", "user_list"]);
    let filtered = repository
        .list_filtered(Some("user"), None)
        .await
        .expect("过滤查询工具失败");
    let filtered_codes: Vec<&str> = filtered.iter().map(|item| item.code.as_str()).collect();
    assert_eq!(filtered_codes, vec!["user_get", "user_list"]);
    let stats = repository.stats(None, None).await.expect("统计工具失败");
    assert_eq!(
        stats,
        vec![SysToolGroupStat {
            group: "user".to_owned(),
            total: 2,
            active: 2,
            disabled: 0,
        }]
    );
    let created = repository
        .find_by_code("user_list")
        .await
        .expect("按工具 ID 查询失败")
        .expect("内置工具应存在");
    assert_eq!(created.source, TOOL_SOURCE_BUILTIN);
    assert_eq!(created.status, TOOL_STATUS_ACTIVE);
    assert_eq!(created.version, 1);

    let mut changed = user_list.clone();
    changed.name = "查询用户列表（新）".to_owned();
    changed.parameters = json!({
        "type": "object",
        "properties": { "keyword": { "type": "string" } }
    });
    let summary = repository
        .reconcile_builtin(&[changed.clone()])
        .await
        .expect("再次对账失败");
    assert_eq!(
        summary,
        SysToolReconcile {
            registered: 0,
            updated: 1,
            disabled: 1,
        }
    );
    let updated = repository
        .find_by_code("user_list")
        .await
        .expect("查询更新后的工具失败")
        .expect("工具应存在");
    assert_eq!(updated.name, "查询用户列表（新）");
    assert_eq!(updated.status, TOOL_STATUS_ACTIVE);
    assert_eq!(updated.version, 2);
    let disabled = repository
        .find_by_code("user_get")
        .await
        .expect("查询停用工具失败")
        .expect("工具应存在");
    assert_eq!(disabled.status, TOOL_STATUS_DISABLED);
    assert_eq!(disabled.version, 2);
    let stats = repository.stats(None, None).await.expect("统计工具失败");
    assert_eq!(
        stats,
        vec![SysToolGroupStat {
            group: "user".to_owned(),
            total: 2,
            active: 1,
            disabled: 1,
        }]
    );
    let filtered = repository
        .stats(Some("user"), Some(TOOL_STATUS_DISABLED))
        .await
        .expect("按条件统计失败");
    assert_eq!(
        filtered,
        vec![SysToolGroupStat {
            group: "user".to_owned(),
            total: 1,
            active: 0,
            disabled: 1,
        }]
    );

    let manual = repository
        .create(
            SysToolInput {
                code: "manual_tool".to_owned(),
                name: "手工工具".to_owned(),
                name_en: None,
                description: "手工注册".to_owned(),
                description_en: None,
                parameters: json!({ "type": "object" }),
                source: TOOL_SOURCE_MANUAL.to_owned(),
            },
            &SysAuditEntry::new("test", "test.tool.create"),
        )
        .await
        .expect("手工注册工具失败");
    assert_eq!(manual.status, TOOL_STATUS_ACTIVE);
    let stats = repository.stats(None, None).await.expect("统计工具失败");
    assert_eq!(
        stats,
        vec![
            SysToolGroupStat {
                group: "user".to_owned(),
                total: 2,
                active: 1,
                disabled: 1,
            },
            SysToolGroupStat {
                group: "manual".to_owned(),
                total: 1,
                active: 1,
                disabled: 0,
            },
        ]
    );
    let summary = repository
        .reconcile_builtin(&[changed])
        .await
        .expect("稳定对账失败");
    assert_eq!(summary, SysToolReconcile::default(), "手工工具不参与对账");

    let toggled = repository
        .update_status(
            manual.id,
            manual.version,
            TOOL_STATUS_DISABLED,
            &SysAuditEntry::new("test", "test.tool.status"),
        )
        .await
        .expect("停用工具失败");
    match toggled {
        WriteResult::Ok(item) => {
            assert_eq!(item.status, TOOL_STATUS_DISABLED);
            assert_eq!(item.version, manual.version + 1);
        }
        other => panic!("停用应成功，实际：{other:?}"),
    }
    let conflict = repository
        .update_status(
            manual.id,
            manual.version,
            TOOL_STATUS_ACTIVE,
            &SysAuditEntry::new("test", "test.tool.status.stale"),
        )
        .await
        .expect("版本冲突不应是存储错误");
    assert!(matches!(conflict, WriteResult::Conflict));
    let stats = repository.stats(None, None).await.expect("统计工具失败");
    let manual_stat = stats
        .iter()
        .find(|item| item.group == "manual")
        .expect("应包含 manual 分组");
    assert_eq!(
        (manual_stat.total, manual_stat.active, manual_stat.disabled),
        (1, 0, 1)
    );
    let duplicate = repository
        .create(
            SysToolInput {
                code: "user_list".to_owned(),
                name: "重复工具".to_owned(),
                name_en: None,
                description: "重复".to_owned(),
                description_en: None,
                parameters: json!({ "type": "object" }),
                source: TOOL_SOURCE_MANUAL.to_owned(),
            },
            &SysAuditEntry::new("test", "test.tool.duplicate"),
        )
        .await;
    assert!(
        matches!(duplicate, Err(lingsense_store::StoreError::Conflict(_))),
        "重复工具 ID 应触发唯一约束冲突"
    );

    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_tools WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工具失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn script_tool_reconcile_syncs_and_disables_without_hijacking_other_sources() {
    let url = database_url();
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
        .bind("script-tool-test")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysToolRepository::new(&database, &scope);
    let builtin = SysToolInput {
        code: "user_list".to_owned(),
        name: "查询用户列表".to_owned(),
        name_en: None,
        description: "分页查询用户".to_owned(),
        description_en: None,
        parameters: json!({ "type": "object", "properties": {} }),
        source: TOOL_SOURCE_BUILTIN.to_owned(),
    };
    repository
        .reconcile_builtin(&[builtin])
        .await
        .expect("内置工具对账失败");

    let script_tool = SysToolInput {
        code: "demo_export".to_owned(),
        name: "导出".to_owned(),
        name_en: Some("Export".to_owned()),
        description: "调用业务脚本「导出」".to_owned(),
        description_en: Some("Invoke business script `导出`".to_owned()),
        parameters: json!({ "type": "object", "properties": { "name": { "type": "string" } } }),
        source: TOOL_SOURCE_SCRIPT.to_owned(),
    };
    let conflicting = SysToolInput {
        code: "user_list".to_owned(),
        name: "冲突脚本".to_owned(),
        name_en: None,
        description: "与内置工具冲突".to_owned(),
        description_en: None,
        parameters: json!({ "type": "object" }),
        source: TOOL_SOURCE_SCRIPT.to_owned(),
    };
    let summary = repository
        .reconcile_scripts(&[script_tool.clone(), conflicting])
        .await
        .expect("脚本工具对账失败");
    assert_eq!(
        summary,
        SysToolReconcile {
            registered: 1,
            updated: 0,
            disabled: 0,
        },
        "与内置工具重名的脚本定义应跳过"
    );
    let created = repository
        .find_by_code("demo_export")
        .await
        .expect("查询脚本工具失败")
        .expect("脚本工具应存在");
    assert_eq!(created.source, TOOL_SOURCE_SCRIPT);
    assert_eq!(created.status, TOOL_STATUS_ACTIVE);
    let builtin_row = repository
        .find_by_code("user_list")
        .await
        .expect("查询内置工具失败")
        .expect("内置工具应存在");
    assert_eq!(builtin_row.name, "查询用户列表", "脚本工具不得覆盖内置工具");

    let mut updated = script_tool.clone();
    updated.description = "调用业务脚本「导出」（新）".to_owned();
    let summary = repository
        .reconcile_scripts(&[updated])
        .await
        .expect("脚本工具更新对账失败");
    assert_eq!(
        summary,
        SysToolReconcile {
            registered: 0,
            updated: 1,
            disabled: 0,
        }
    );
    let changed = repository
        .find_by_code("demo_export")
        .await
        .expect("查询更新后的脚本工具失败")
        .expect("脚本工具应存在");
    assert_eq!(changed.description, "调用业务脚本「导出」（新）");
    assert_eq!(changed.version, 2);

    let summary = repository
        .reconcile_scripts(&[])
        .await
        .expect("空目录对账失败");
    assert_eq!(
        summary,
        SysToolReconcile {
            registered: 0,
            updated: 0,
            disabled: 1,
        }
    );
    let disabled = repository
        .find_by_code("demo_export")
        .await
        .expect("查询停用后的脚本工具失败")
        .expect("脚本工具应保留定义");
    assert_eq!(disabled.status, TOOL_STATUS_DISABLED);
    let builtin_row = repository
        .find_by_code("user_list")
        .await
        .expect("查询内置工具失败")
        .expect("内置工具应仍启用");
    assert_eq!(
        builtin_row.status, TOOL_STATUS_ACTIVE,
        "脚本对账不得停用内置工具"
    );

    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_tools WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工具失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
}

fn schedule_utc(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
        .unwrap()
}

fn schedule_input(name: &str) -> SysScheduleInput {
    SysScheduleInput {
        name: name.to_owned(),
        description: "定时任务测试".to_owned(),
        trigger_kind: TRIGGER_KIND_CRON.to_owned(),
        cron_expr: Some("0 */5 * * * *".to_owned()),
        timezone: "UTC".to_owned(),
        run_at: None,
        target_kind: TARGET_KIND_SCRIPT.to_owned(),
        target_id: "demo.echo".to_owned(),
        target_entry: Some("run".to_owned()),
        target_args: json!({ "message": "hello" }),
        max_parallel: 1,
        overflow_policy: "skip".to_owned(),
        misfire_policy: "skip".to_owned(),
        timeout_seconds: Some(30),
    }
}

async fn schedule_test_workspace(url: &str, label: &str) -> (SnowflakeId, sqlx::PgConnection) {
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

async fn cleanup_schedule_workspace(
    connection: &mut sqlx::PgConnection,
    workspace_id: SnowflakeId,
) {
    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn schedule_repository_manages_definitions_with_optimistic_lock_and_audit() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "schedule-crud").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysScheduleRepository::new(&database, &scope);
    let due = schedule_utc(2026, 12, 20, 12, 0, 0);
    let audit = SysAuditEntry::new("test", "test.schedule");

    let database_now = database.now().await.expect("读取数据库时间失败");
    assert!(
        database_now.timestamp_millis() > 0,
        "数据库时间应为有效的 UTC 时间"
    );

    let draft = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("草稿任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_DRAFT.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建草稿失败");
    assert_eq!(draft.status, SCHEDULE_STATUS_DRAFT);
    assert_eq!(draft.version, 1);
    assert!(draft.next_fire_at.is_none(), "草稿不应带下次触发时间");
    assert_eq!(draft.origin, "manual");
    assert_eq!(draft.trigger_kind, TRIGGER_KIND_CRON);
    assert_eq!(draft.target_kind, TARGET_KIND_SCRIPT);
    assert_eq!(draft.max_parallel, 1);

    let active = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("启用任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建启用任务失败");
    assert_eq!(active.status, SCHEDULE_STATUS_ACTIVE);
    assert_eq!(active.next_fire_at, Some(due));

    let mut changed = schedule_input("更新后的任务");
    changed.max_parallel = 3;
    changed.misfire_policy = "fire_once".to_owned();
    let updated = repository
        .update(active.id, active.version, changed, Some(due), &audit)
        .await
        .expect("更新任务失败");
    let updated = match updated {
        WriteResult::Ok(item) => item,
        other => panic!("更新应成功，实际：{other:?}"),
    };
    assert_eq!(updated.name, "更新后的任务");
    assert_eq!(updated.max_parallel, 3);
    assert_eq!(updated.misfire_policy, "fire_once");
    assert_eq!(updated.version, active.version + 1);
    assert_eq!(updated.next_fire_at, Some(due));

    let stale = repository
        .update(
            active.id,
            active.version,
            schedule_input("过期更新"),
            Some(due),
            &audit,
        )
        .await
        .expect("过期更新不应是存储错误");
    assert!(matches!(stale, WriteResult::Conflict));

    let paused = repository
        .set_status(
            active.id,
            updated.version,
            SCHEDULE_STATUS_PAUSED,
            Some(due),
            &audit,
        )
        .await
        .expect("暂停任务失败");
    let paused = match paused {
        WriteResult::Ok(item) => item,
        other => panic!("暂停应成功，实际：{other:?}"),
    };
    assert_eq!(paused.status, SCHEDULE_STATUS_PAUSED);
    assert!(paused.next_fire_at.is_none(), "暂停应清空下次触发时间");
    assert_eq!(paused.version, updated.version + 1);

    let draft_changed = repository
        .update(
            draft.id,
            draft.version,
            schedule_input("草稿改名"),
            Some(due),
            &audit,
        )
        .await
        .expect("更新草稿失败");
    let draft_changed = match draft_changed {
        WriteResult::Ok(item) => item,
        other => panic!("更新草稿应成功，实际：{other:?}"),
    };
    assert!(
        draft_changed.next_fire_at.is_none(),
        "非启用状态更新不应写入下次触发时间"
    );

    let archived = repository
        .archive(active.id, paused.version, &audit)
        .await
        .expect("归档任务失败");
    let archived = match archived {
        WriteResult::Ok(item) => item,
        other => panic!("归档应成功，实际：{other:?}"),
    };
    assert_eq!(archived.status, SCHEDULE_STATUS_ARCHIVED);
    assert!(archived.next_fire_at.is_none());

    let found = repository
        .find(active.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(found.status, SCHEDULE_STATUS_ARCHIVED);
    assert_eq!(found.version, paused.version + 1);

    let (items, total) = repository
        .list(
            &SysScheduleFilter {
                keyword: Some("草稿".to_owned()),
                ..Default::default()
            },
            PageParams::new(Some(1), Some(10)),
        )
        .await
        .expect("查询任务列表失败");
    assert_eq!(total, 1);
    assert_eq!(items[0].id, draft.id);

    let (_, archived_total) = repository
        .list(
            &SysScheduleFilter {
                status: Some(SCHEDULE_STATUS_ARCHIVED.to_owned()),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按状态查询任务失败");
    assert_eq!(archived_total, 1);

    let counts = repository.status_counts().await.expect("统计任务失败");
    assert_eq!(
        counts,
        SysScheduleCounts {
            active: 0,
            draft: 1,
        }
    );

    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs WHERE workspace_id = $1 AND action = 'test.schedule'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("统计审计失败");
    assert_eq!(
        audits, 6,
        "创建 2 / 更新 2 / 暂停 1 / 归档 1 应写入 6 条审计"
    );

    cleanup_schedule_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn schedule_materialize_due_fires_once_and_enforces_singleton() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "schedule-due").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysScheduleRepository::new(&database, &scope);
    let due = schedule_utc(2026, 12, 20, 12, 0, 0);
    let schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("每 5 分钟任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &SysAuditEntry::new("test", "test.schedule.create"),
        )
        .await
        .expect("创建任务失败");

    let before_due = repository
        .list_due(schedule_utc(2026, 12, 20, 11, 59, 59), 10)
        .await
        .expect("查询到期任务失败");
    assert!(before_due.is_empty(), "未到期不应出现在扫描列表");
    let due_tasks = repository
        .list_due(due, 10)
        .await
        .expect("查询到期任务失败");
    assert_eq!(due_tasks.len(), 1);
    assert_eq!(due_tasks[0].id, schedule.id);

    let now = schedule_utc(2026, 12, 20, 12, 0, 30);
    let fired = repository
        .materialize_due(schedule.id, now, 60)
        .await
        .expect("到期处理失败");
    let fire_id = fired.fire_id.expect("应写触发台账");
    let run_id = fired.run_id.expect("应创建运行");
    assert_eq!(fired.outcome, Some(FireOutcome::RunCreated));
    assert_eq!(fired.slot_at, Some(due));
    assert_eq!(
        fired.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 5, 0))
    );

    let after = repository
        .find(schedule.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(
        after.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 5, 0))
    );
    assert_eq!(after.last_fired_at, Some(now));
    assert_eq!(after.last_run_status.as_deref(), Some(RUN_STATUS_QUEUED));

    let run = repository
        .find_run(schedule.id, run_id)
        .await
        .expect("读取运行失败")
        .expect("运行应存在");
    assert_eq!(run.fire_id, fire_id);
    assert_eq!(run.status, RUN_STATUS_QUEUED);
    assert_eq!(run.trigger_source, "schedule");
    assert_eq!(run.attempt, 1);
    assert!(run.dispatched_at.is_none());
    assert!(run.claimed_at.is_none());
    let snapshot = SysScheduleSnapshot::from_value(&run.snapshot).expect("快照应可解析");
    assert_eq!(
        snapshot,
        SysScheduleSnapshot {
            target_kind: TARGET_KIND_SCRIPT.to_owned(),
            target_id: "demo.echo".to_owned(),
            target_entry: Some("run".to_owned()),
            target_args: json!({ "message": "hello" }),
            timeout_seconds: Some(30),
            owner_user_id: None,
        }
    );

    let again = repository
        .materialize_due(schedule.id, now, 60)
        .await
        .expect("重复扫描失败");
    assert_eq!(again.outcome, None, "下一次触发时间已推进，不应重复触发");
    assert!(again.run_id.is_none());

    let limited = repository
        .materialize_due(schedule.id, schedule_utc(2026, 12, 20, 12, 5, 0), 60)
        .await
        .expect("单例到期处理失败");
    assert_eq!(limited.outcome, Some(FireOutcome::SkippedOverflow));
    assert!(limited.run_id.is_none());
    assert_eq!(limited.slot_at, Some(schedule_utc(2026, 12, 20, 12, 5, 0)));
    assert_eq!(
        limited.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 10, 0))
    );
    let (_, run_total) = repository
        .list_runs(schedule.id, PageParams::new(None, None))
        .await
        .expect("查询运行失败");
    assert_eq!(run_total, 1, "单例限制下不应创建第二个运行");

    let conflict_fire = next_id();
    sqlx::query(
        "INSERT INTO sys_schedule_fires
             (id, workspace_id, schedule_id, trigger_source, slot_at, outcome, reason)
         VALUES ($1, $2, $3, 'schedule', $4, 'skipped_overflow', 'pre-existing')",
    )
    .bind(conflict_fire.as_i64())
    .bind(workspace_id.as_i64())
    .bind(schedule.id.as_i64())
    .bind(schedule_utc(2026, 12, 20, 12, 10, 0))
    .execute(&mut connection)
    .await
    .expect("预置同槽触发台账失败");
    let conflict = repository
        .materialize_due(schedule.id, schedule_utc(2026, 12, 20, 12, 10, 0), 60)
        .await
        .expect("同槽冲突兜底失败");
    assert_eq!(conflict.outcome, None, "同槽已存在时不应重复触发");
    assert!(conflict.run_id.is_none());
    let after_conflict = repository
        .find(schedule.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(
        after_conflict.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 15, 0)),
        "同槽冲突后仍应推进下一次触发时间"
    );
    let fire_total: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sys_schedule_fires WHERE schedule_id = $1")
            .bind(schedule.id.as_i64())
            .fetch_one(&mut connection)
            .await
            .expect("统计触发台账失败");
    assert_eq!(fire_total, 3, "12:00 触发、12:05 跳过与预置 12:10 槽位");

    cleanup_schedule_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn schedule_materialize_due_handles_misfire_and_once_completion() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "schedule-misfire").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysScheduleRepository::new(&database, &scope);
    let due = schedule_utc(2026, 12, 20, 12, 0, 0);
    let late = schedule_utc(2026, 12, 20, 12, 10, 30);
    let audit = SysAuditEntry::new("test", "test.schedule");

    let skip_schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("错过跳过"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建任务失败");
    let skipped = repository
        .materialize_due(skip_schedule.id, late, 60)
        .await
        .expect("错过跳过处理失败");
    assert_eq!(skipped.outcome, Some(FireOutcome::SkippedMisfire));
    assert_eq!(skipped.slot_at, Some(due));
    assert_eq!(
        skipped.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 15, 0))
    );
    assert!(skipped.run_id.is_none());
    let (_, skip_runs) = repository
        .list_runs(skip_schedule.id, PageParams::new(None, None))
        .await
        .expect("查询运行失败");
    assert_eq!(skip_runs, 0);
    let skip_after = repository
        .find(skip_schedule.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(
        skip_after.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 15, 0))
    );
    assert_eq!(skip_after.last_fired_at, Some(late));
    assert!(skip_after.last_run_status.is_none());

    let mut fire_once_input = schedule_input("错过补一次");
    fire_once_input.misfire_policy = "fire_once".to_owned();
    let catchup_schedule = repository
        .create(
            SysScheduleCreate {
                input: fire_once_input,
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建补跑任务失败");
    let caught = repository
        .materialize_due(catchup_schedule.id, late, 60)
        .await
        .expect("错过补跑处理失败");
    assert_eq!(caught.outcome, Some(FireOutcome::RunCreated));
    assert_eq!(caught.slot_at, Some(schedule_utc(2026, 12, 20, 12, 10, 0)));
    assert_eq!(
        caught.next_fire_at,
        Some(schedule_utc(2026, 12, 20, 12, 15, 0))
    );
    assert!(caught.run_id.is_some());

    let mut once_input = schedule_input("一次性任务");
    once_input.trigger_kind = TRIGGER_KIND_ONCE.to_owned();
    once_input.cron_expr = None;
    once_input.run_at = Some(due);
    let once_schedule = repository
        .create(
            SysScheduleCreate {
                input: once_input.clone(),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建一次性任务失败");
    let once_fired = repository
        .materialize_due(once_schedule.id, schedule_utc(2026, 12, 20, 12, 0, 30), 60)
        .await
        .expect("一次性触发失败");
    assert_eq!(once_fired.outcome, Some(FireOutcome::RunCreated));
    assert_eq!(once_fired.slot_at, Some(due));
    assert_eq!(once_fired.next_fire_at, None);
    assert!(once_fired.run_id.is_some());
    let once_after = repository
        .find(once_schedule.id)
        .await
        .expect("读取一次性任务失败")
        .expect("任务应存在");
    assert_eq!(once_after.status, SCHEDULE_STATUS_COMPLETED);
    assert!(once_after.next_fire_at.is_none());

    let missed_schedule = repository
        .create(
            SysScheduleCreate {
                input: once_input,
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建错过一次性任务失败");
    let once_missed = repository
        .materialize_due(missed_schedule.id, schedule_utc(2026, 12, 20, 12, 5, 0), 60)
        .await
        .expect("一次性错过处理失败");
    assert_eq!(once_missed.outcome, Some(FireOutcome::SkippedMisfire));
    assert_eq!(once_missed.next_fire_at, None);
    assert!(once_missed.run_id.is_none());
    let missed_after = repository
        .find(missed_schedule.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(missed_after.status, SCHEDULE_STATUS_COMPLETED);

    let latest = repository
        .find(catchup_schedule.id)
        .await
        .expect("读取补跑任务失败")
        .expect("任务应存在");
    let paused = repository
        .set_status(
            catchup_schedule.id,
            latest.version,
            SCHEDULE_STATUS_PAUSED,
            None,
            &audit,
        )
        .await
        .expect("暂停任务失败");
    assert!(matches!(paused, WriteResult::Ok(_)));
    let paused_result = repository
        .materialize_due(
            catchup_schedule.id,
            schedule_utc(2026, 12, 20, 12, 15, 0),
            60,
        )
        .await
        .expect("暂停任务到期处理失败");
    assert_eq!(paused_result.outcome, None, "暂停任务不应被到期处理");

    cleanup_schedule_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn schedule_runs_claim_heartbeat_finish_and_reap_stale() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "schedule-runs").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysScheduleRepository::new(&database, &scope);
    let due = schedule_utc(2026, 12, 20, 12, 0, 0);
    let audit = SysAuditEntry::new("test", "test.schedule");
    let schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("运行认领任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建任务失败");
    let fired = repository
        .materialize_due(schedule.id, schedule_utc(2026, 12, 20, 12, 0, 10), 60)
        .await
        .expect("到期处理失败");
    let run_id = fired.run_id.expect("应创建运行");

    let undispatched = repository
        .list_undispatched_runs(schedule_utc(2026, 12, 20, 12, 0, 0), 10)
        .await
        .expect("查询待派发运行失败");
    assert_eq!(undispatched.len(), 1);
    assert_eq!(undispatched[0].id, run_id);

    assert!(
        repository
            .mark_dispatched(run_id, schedule_utc(2026, 12, 20, 12, 0, 11))
            .await
            .expect("标记派发失败")
    );
    let fresh_window = repository
        .list_undispatched_runs(schedule_utc(2026, 12, 20, 12, 0, 11), 10)
        .await
        .expect("查询待派发运行失败");
    assert!(fresh_window.is_empty(), "未超过重发窗口不应重复派发");
    let stale_window = repository
        .list_undispatched_runs(schedule_utc(2026, 12, 20, 12, 0, 12), 10)
        .await
        .expect("查询待派发运行失败");
    assert_eq!(stale_window.len(), 1, "超过重发窗口应重新派发");

    let claim_at = schedule_utc(2026, 12, 20, 12, 0, 12);
    let lease_until = schedule_utc(2026, 12, 20, 12, 0, 42);
    let claimed = repository
        .claim_queued_run(run_id, "runner-a", claim_at, lease_until)
        .await
        .expect("认领运行失败")
        .expect("应认领成功");
    assert_eq!(claimed.status, RUN_STATUS_RUNNING);
    assert_eq!(claimed.runner_id.as_deref(), Some("runner-a"));
    assert_eq!(claimed.claimed_at, Some(claim_at));
    assert_eq!(claimed.started_at, Some(claim_at));
    assert_eq!(claimed.lease_expires_at, Some(lease_until));
    assert_eq!(claimed.snapshot, {
        let run = repository
            .find_run(schedule.id, run_id)
            .await
            .expect("读取运行失败")
            .expect("运行应存在");
        run.snapshot
    });

    let second_claim = repository
        .claim_queued_run(
            run_id,
            "runner-b",
            schedule_utc(2026, 12, 20, 12, 0, 13),
            schedule_utc(2026, 12, 20, 12, 0, 43),
        )
        .await
        .expect("重复认领失败");
    assert!(second_claim.is_none(), "已认领的运行不应被再次认领");

    assert!(
        !repository
            .heartbeat_run(
                run_id,
                "runner-b",
                schedule_utc(2026, 12, 20, 12, 0, 22),
                schedule_utc(2026, 12, 20, 12, 0, 52),
            )
            .await
            .expect("心跳失败")
    );
    let renewed_lease = schedule_utc(2026, 12, 20, 12, 0, 52);
    assert!(
        repository
            .heartbeat_run(
                run_id,
                "runner-a",
                schedule_utc(2026, 12, 20, 12, 0, 22),
                renewed_lease,
            )
            .await
            .expect("心跳失败")
    );
    let after_heartbeat = repository
        .find_run(schedule.id, run_id)
        .await
        .expect("读取运行失败")
        .expect("运行应存在");
    assert_eq!(after_heartbeat.lease_expires_at, Some(renewed_lease));

    let finish = SysScheduleRunFinish {
        status: RUN_STATUS_SUCCEEDED.to_owned(),
        result: Some(json!({ "ok": true })),
        logs: Some("done".to_owned()),
        error_code: None,
        error_message: None,
        duration_ms: Some(120),
        finished_at: schedule_utc(2026, 12, 20, 12, 0, 40),
    };
    assert!(
        !repository
            .finish_run(run_id, "runner-b", &finish)
            .await
            .expect("错误 runner 收尾失败")
    );
    assert!(
        repository
            .finish_run(run_id, "runner-a", &finish)
            .await
            .expect("收尾失败")
    );
    let finished = repository
        .find_run(schedule.id, run_id)
        .await
        .expect("读取运行失败")
        .expect("运行应存在");
    assert_eq!(finished.status, RUN_STATUS_SUCCEEDED);
    assert_eq!(finished.result, Some(json!({ "ok": true })));
    assert_eq!(finished.logs.as_deref(), Some("done"));
    assert_eq!(finished.duration_ms, Some(120));
    assert_eq!(finished.finished_at, Some(finish.finished_at));
    assert!(finished.lease_expires_at.is_none());
    let finished_schedule = repository
        .find(schedule.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(
        finished_schedule.last_run_status.as_deref(),
        Some(RUN_STATUS_SUCCEEDED)
    );
    assert!(
        !repository
            .finish_run(run_id, "runner-a", &finish)
            .await
            .expect("重复收尾失败"),
        "已终态运行不应被再次收尾"
    );

    let stale_schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("失联任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建失联任务失败");
    let stale_run = repository
        .materialize_due(stale_schedule.id, schedule_utc(2026, 12, 20, 12, 0, 10), 60)
        .await
        .expect("到期处理失败")
        .run_id
        .expect("应创建运行");
    assert!(
        repository
            .claim_queued_run(
                stale_run,
                "runner-b",
                schedule_utc(2026, 12, 20, 12, 0, 12),
                schedule_utc(2026, 12, 20, 12, 0, 20),
            )
            .await
            .expect("认领失联运行失败")
            .is_some()
    );
    let fresh_schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("存活任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建存活任务失败");
    let fresh_run = repository
        .materialize_due(fresh_schedule.id, schedule_utc(2026, 12, 20, 12, 0, 10), 60)
        .await
        .expect("到期处理失败")
        .run_id
        .expect("应创建运行");
    let fresh_lease = schedule_utc(2026, 12, 20, 12, 1, 0);
    assert!(
        repository
            .claim_queued_run(
                fresh_run,
                "runner-c",
                schedule_utc(2026, 12, 20, 12, 0, 12),
                fresh_lease,
            )
            .await
            .expect("认领存活运行失败")
            .is_some()
    );

    let reap_now = schedule_utc(2026, 12, 20, 12, 0, 30);
    let reaped = repository
        .reap_stale_runs(reap_now)
        .await
        .expect("回收失联运行失败");
    assert_eq!(reaped, 1);
    let stale_after = repository
        .find_run(stale_schedule.id, stale_run)
        .await
        .expect("读取失联运行失败")
        .expect("运行应存在");
    assert_eq!(stale_after.status, RUN_STATUS_FAILED);
    assert_eq!(
        stale_after.error_code.as_deref(),
        Some(RUN_ERROR_RUNNER_LOST)
    );
    assert_eq!(
        stale_after.error_message.as_deref(),
        Some("runner lease expired")
    );
    assert_eq!(stale_after.finished_at, Some(reap_now));
    assert!(stale_after.lease_expires_at.is_none());
    let stale_schedule_after = repository
        .find(stale_schedule.id)
        .await
        .expect("读取失联任务失败")
        .expect("任务应存在");
    assert_eq!(
        stale_schedule_after.last_run_status.as_deref(),
        Some(RUN_STATUS_FAILED)
    );
    let fresh_after = repository
        .find_run(fresh_schedule.id, fresh_run)
        .await
        .expect("读取存活运行失败")
        .expect("运行应存在");
    assert_eq!(fresh_after.status, RUN_STATUS_RUNNING);
    assert_eq!(fresh_after.lease_expires_at, Some(fresh_lease));
    assert_eq!(
        repository
            .reap_stale_runs(reap_now)
            .await
            .expect("重复回收失败"),
        0
    );
    assert!(
        !repository
            .finish_run(stale_run, "runner-b", &finish)
            .await
            .expect("回收后收尾失败"),
        "回收后的运行不应被原 runner 覆盖结果"
    );

    cleanup_schedule_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn schedule_manual_trigger_respects_status_and_concurrency() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "schedule-manual").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysScheduleRepository::new(&database, &scope);
    let base = schedule_utc(2026, 12, 20, 12, 0, 0);
    let audit = SysAuditEntry::new("test", "test.schedule");
    let manual_audit = SysAuditEntry::new("test", "test.schedule.manual");

    let active = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("手动触发任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(schedule_utc(2026, 12, 20, 13, 0, 0)),
            },
            &audit,
        )
        .await
        .expect("创建任务失败");
    let first = repository
        .create_manual_run(active.id, base, &manual_audit)
        .await
        .expect("首次手动触发失败");
    let (first_fire, first_run) = match first {
        SysScheduleManualTrigger::Created { fire_id, run_id } => (fire_id, run_id),
        other => panic!("首次手动触发应成功，实际：{other:?}"),
    };
    let fire_row: (String, Option<DateTime<Utc>>, String) = sqlx::query_as(
        "SELECT trigger_source, slot_at, outcome FROM sys_schedule_fires WHERE id = $1",
    )
    .bind(first_fire.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询手动触发台账失败");
    assert_eq!(fire_row.0, "manual");
    assert!(fire_row.1.is_none());
    assert_eq!(fire_row.2, "run_created");
    let first_run_row = repository
        .find_run(active.id, first_run)
        .await
        .expect("读取运行失败")
        .expect("运行应存在");
    assert_eq!(first_run_row.trigger_source, "manual");
    assert_eq!(first_run_row.status, RUN_STATUS_QUEUED);

    let limited = repository
        .create_manual_run(
            active.id,
            base + chrono::Duration::seconds(1),
            &manual_audit,
        )
        .await
        .expect("并发门禁手动触发失败");
    let limited_fire = match limited {
        SysScheduleManualTrigger::ConcurrencyLimited {
            fire_id,
            active_runs,
        } => {
            assert_eq!(active_runs, 1);
            fire_id
        }
        other => panic!("并发超限应被拒绝，实际：{other:?}"),
    };
    let rejected_row: (String, Option<String>) =
        sqlx::query_as("SELECT outcome, reason FROM sys_schedule_fires WHERE id = $1")
            .bind(limited_fire.as_i64())
            .fetch_one(&mut connection)
            .await
            .expect("查询拒绝台账失败");
    assert_eq!(rejected_row.0, "rejected");
    assert_eq!(rejected_row.1.as_deref(), Some("concurrency_limit"));

    let claim_at = base + chrono::Duration::seconds(10);
    let lease_until = base + chrono::Duration::seconds(40);
    assert!(
        repository
            .claim_queued_run(first_run, "runner-a", claim_at, lease_until)
            .await
            .expect("认领运行失败")
            .is_some()
    );
    assert!(
        repository
            .finish_run(
                first_run,
                "runner-a",
                &SysScheduleRunFinish {
                    status: RUN_STATUS_SUCCEEDED.to_owned(),
                    result: None,
                    logs: None,
                    error_code: None,
                    error_message: None,
                    duration_ms: Some(5),
                    finished_at: claim_at + chrono::Duration::seconds(5),
                },
            )
            .await
            .expect("收尾运行失败")
    );
    let third = repository
        .create_manual_run(
            active.id,
            base + chrono::Duration::seconds(20),
            &manual_audit,
        )
        .await
        .expect("释放容量后手动触发失败");
    let third_run = match third {
        SysScheduleManualTrigger::Created { run_id, .. } => run_id,
        other => panic!("释放容量后手动触发应成功，实际：{other:?}"),
    };
    assert_ne!(third_run, first_run);

    let (runs, run_total) = repository
        .list_runs(active.id, PageParams::new(Some(1), Some(10)))
        .await
        .expect("查询运行历史失败");
    assert_eq!(run_total, 2);
    assert_eq!(runs[0].id, third_run);
    assert_eq!(runs[1].id, first_run);

    let mut parallel_input = schedule_input("并行上限二");
    parallel_input.max_parallel = 2;
    let parallel = repository
        .create(
            SysScheduleCreate {
                input: parallel_input,
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(schedule_utc(2026, 12, 21, 0, 0, 0)),
            },
            &audit,
        )
        .await
        .expect("创建并行任务失败");
    assert!(matches!(
        repository
            .create_manual_run(parallel.id, base, &manual_audit)
            .await
            .expect("并行任务首次手动触发失败"),
        SysScheduleManualTrigger::Created { .. }
    ));
    assert!(matches!(
        repository
            .create_manual_run(parallel.id, base, &manual_audit)
            .await
            .expect("并行任务第二次手动触发失败"),
        SysScheduleManualTrigger::Created { .. }
    ));
    let parallel_limited = repository
        .create_manual_run(parallel.id, base, &manual_audit)
        .await
        .expect("并行任务第三次手动触发失败");
    assert!(matches!(
        parallel_limited,
        SysScheduleManualTrigger::ConcurrencyLimited { active_runs: 2, .. }
    ));

    let draft = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("草稿任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_DRAFT.to_owned(),
                next_fire_at: None,
            },
            &audit,
        )
        .await
        .expect("创建草稿任务失败");
    assert_eq!(
        repository
            .create_manual_run(draft.id, base, &manual_audit)
            .await
            .expect("草稿手动触发查询失败"),
        SysScheduleManualTrigger::InvalidStatus {
            status: SCHEDULE_STATUS_DRAFT.to_owned(),
        }
    );

    let paused_source = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("暂停任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(schedule_utc(2026, 12, 21, 0, 0, 0)),
            },
            &audit,
        )
        .await
        .expect("创建暂停任务失败");
    let paused = repository
        .set_status(
            paused_source.id,
            paused_source.version,
            SCHEDULE_STATUS_PAUSED,
            None,
            &audit,
        )
        .await
        .expect("暂停任务失败");
    assert!(matches!(paused, WriteResult::Ok(_)));
    assert!(matches!(
        repository
            .create_manual_run(paused_source.id, base, &manual_audit)
            .await
            .expect("暂停任务手动触发失败"),
        SysScheduleManualTrigger::Created { .. }
    ));

    let archived_source = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("归档任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(schedule_utc(2026, 12, 21, 0, 0, 0)),
            },
            &audit,
        )
        .await
        .expect("创建归档任务失败");
    let archived = repository
        .archive(archived_source.id, archived_source.version, &audit)
        .await
        .expect("归档任务失败");
    assert!(matches!(archived, WriteResult::Ok(_)));
    assert_eq!(
        repository
            .create_manual_run(archived_source.id, base, &manual_audit)
            .await
            .expect("归档任务手动触发查询失败"),
        SysScheduleManualTrigger::InvalidStatus {
            status: SCHEDULE_STATUS_ARCHIVED.to_owned(),
        }
    );

    assert_eq!(
        repository
            .create_manual_run(next_id(), base, &manual_audit)
            .await
            .expect("缺失任务手动触发查询失败"),
        SysScheduleManualTrigger::NotFound
    );

    let manual_audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'test.schedule.manual'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("统计手动触发审计失败");
    assert_eq!(
        manual_audits, 7,
        "成功 / 拒绝与并行、暂停任务共 7 次手动触发应写审计"
    );

    cleanup_schedule_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn scheduler_lease_acquires_renews_takes_over_and_expires() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    let lease_name = format!("test-lease-{}", next_id());
    let leases = SysSchedulerLeaseRepository::new(&database);
    let base = schedule_utc(2026, 12, 20, 12, 0, 0);
    let after = |seconds: i64| base + chrono::Duration::seconds(seconds);

    assert!(
        leases
            .try_acquire_or_renew(&lease_name, "holder-a", base, after(10))
            .await
            .expect("holder-a 首次获取失败")
    );
    assert!(
        !leases
            .try_acquire_or_renew(&lease_name, "holder-b", after(1), after(11))
            .await
            .expect("holder-b 未过期抢租失败")
    );
    assert!(
        leases
            .try_acquire_or_renew(&lease_name, "holder-a", after(3), after(13))
            .await
            .expect("holder-a 续租失败")
    );
    let row: (String, DateTime<Utc>, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "SELECT holder_id, acquired_at, renewed_at, expires_at
         FROM sys_scheduler_leases WHERE name = $1",
    )
    .bind(&lease_name)
    .fetch_one(&mut connection)
    .await
    .expect("查询租约失败");
    assert_eq!(row.0, "holder-a");
    assert_eq!(row.1, base, "未过期续租应保留原 acquired_at");
    assert_eq!(row.2, after(3));
    assert_eq!(row.3, after(13));

    assert!(
        leases
            .try_acquire_or_renew(&lease_name, "holder-b", after(20), after(30))
            .await
            .expect("holder-b 过期接管失败")
    );
    let row: (String, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "SELECT holder_id, acquired_at, expires_at FROM sys_scheduler_leases WHERE name = $1",
    )
    .bind(&lease_name)
    .fetch_one(&mut connection)
    .await
    .expect("查询租约失败");
    assert_eq!(row.0, "holder-b");
    assert_eq!(row.1, after(20), "接管应重置 acquired_at");
    assert_eq!(row.2, after(30));

    assert!(
        leases
            .try_acquire_or_renew(&lease_name, "holder-b", after(40), after(50))
            .await
            .expect("holder-b 过期后重取失败")
    );
    let acquired: DateTime<Utc> =
        sqlx::query_scalar("SELECT acquired_at FROM sys_scheduler_leases WHERE name = $1")
            .bind(&lease_name)
            .fetch_one(&mut connection)
            .await
            .expect("查询租约失败");
    assert_eq!(acquired, after(40), "过期后重取应视为新任期");

    sqlx::query("DELETE FROM sys_scheduler_leases WHERE name = $1")
        .bind(&lease_name)
        .execute(&mut connection)
        .await
        .expect("清理测试租约失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn schedule_purge_fires_keeps_active_runs_and_cascades_terminal() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "schedule-purge").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysScheduleRepository::new(&database, &scope);
    let due = schedule_utc(2026, 12, 20, 12, 0, 0);
    let audit = SysAuditEntry::new("test", "test.schedule");
    let cutoff = Utc::now() - chrono::Duration::days(1);

    let schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("清理任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建任务失败");
    let fired = repository
        .materialize_due(schedule.id, schedule_utc(2026, 12, 20, 12, 0, 10), 60)
        .await
        .expect("到期处理失败");
    let fire_id = fired.fire_id.expect("应写触发台账");
    let run_id = fired.run_id.expect("应创建运行");
    sqlx::query(
        "UPDATE sys_schedule_fires SET created_at = now() - interval '10 days' WHERE id = $1",
    )
    .bind(fire_id.as_i64())
    .execute(&mut connection)
    .await
    .expect("回填旧触发时间失败");

    assert_eq!(
        repository
            .purge_fires_before(cutoff)
            .await
            .expect("清理触发台账失败"),
        0,
        "仍有排队运行保护的触发台账不应清理"
    );

    assert!(
        repository
            .claim_queued_run(
                run_id,
                "runner-a",
                schedule_utc(2026, 12, 20, 12, 0, 12),
                schedule_utc(2026, 12, 20, 12, 0, 42),
            )
            .await
            .expect("认领运行失败")
            .is_some()
    );
    assert!(
        repository
            .finish_run(
                run_id,
                "runner-a",
                &SysScheduleRunFinish {
                    status: RUN_STATUS_SUCCEEDED.to_owned(),
                    result: None,
                    logs: None,
                    error_code: None,
                    error_message: None,
                    duration_ms: Some(10),
                    finished_at: schedule_utc(2026, 12, 20, 12, 0, 20),
                },
            )
            .await
            .expect("收尾运行失败")
    );
    assert_eq!(
        repository
            .purge_fires_before(cutoff)
            .await
            .expect("清理触发台账失败"),
        1
    );
    let remaining_fires: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sys_schedule_fires WHERE schedule_id = $1")
            .bind(schedule.id.as_i64())
            .fetch_one(&mut connection)
            .await
            .expect("统计触发台账失败");
    let remaining_runs: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sys_schedule_runs WHERE schedule_id = $1")
            .bind(schedule.id.as_i64())
            .fetch_one(&mut connection)
            .await
            .expect("统计运行台账失败");
    assert_eq!((remaining_fires, remaining_runs), (0, 0));

    let recent_schedule = repository
        .create(
            SysScheduleCreate {
                input: schedule_input("近期任务"),
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(due),
            },
            &audit,
        )
        .await
        .expect("创建近期任务失败");
    let recent_fire = repository
        .materialize_due(
            recent_schedule.id,
            schedule_utc(2026, 12, 20, 12, 0, 10),
            60,
        )
        .await
        .expect("到期处理失败")
        .fire_id
        .expect("应写触发台账");
    assert_eq!(
        repository
            .purge_fires_before(cutoff)
            .await
            .expect("清理触发台账失败"),
        0,
        "保留期内的触发台账不应清理"
    );
    let recent_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM sys_schedule_fires WHERE id = $1)")
            .bind(recent_fire.as_i64())
            .fetch_one(&mut connection)
            .await
            .expect("查询触发台账失败");
    assert!(recent_exists);

    cleanup_schedule_workspace(&mut connection, workspace_id).await;
}

fn model_connection_input(
    name: &str,
    vendor: &str,
    base_url: &str,
    api_key: Option<&str>,
) -> SysModelConnectionInput {
    SysModelConnectionInput {
        name: name.to_owned(),
        vendor: vendor.to_owned(),
        format: "openai".to_owned(),
        base_url: base_url.to_owned(),
        api_key: api_key.map(str::to_owned),
        proxy_url: None,
        timeout_ms: 60_000,
    }
}

async fn cleanup_model_workspace(connection: &mut sqlx::PgConnection, workspace_id: SnowflakeId) {
    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_models WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试模型失败");
    sqlx::query("DELETE FROM sys_model_connections WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试连接失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试工作区失败");
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn model_connection_repository_manages_connections_with_masks_and_optimistic_lock() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "model-connection").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysModelConnectionRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.model.connection");

    // 创建：显式凭据只回掩码。
    let created = repository
        .create(
            model_connection_input(
                "default",
                "openai",
                "https://api.openai.com/v1",
                Some("sk-abcdefgh1234"),
            ),
            &audit,
        )
        .await
        .expect("创建连接失败");
    assert_eq!(created.status, "active");
    assert_eq!(created.probe_state, "unknown");
    assert!(created.has_api_key);
    assert_eq!(created.api_key_masked.as_deref(), Some("sk-****1234"));
    assert_eq!(created.version, 1);

    // 创建：免认证连接允许空密钥，名称 trim 后落库。
    let local = repository
        .create(
            model_connection_input(" local ", "ollama", "http://localhost:11434/v1", None),
            &audit,
        )
        .await
        .expect("创建本地连接失败");
    assert_eq!(local.name, "local");
    assert!(!local.has_api_key);
    assert!(local.api_key_masked.is_none());

    // 重名冲突。
    let duplicate = repository
        .create(
            model_connection_input(
                "default",
                "openai",
                "https://api.openai.com/v1",
                Some("sk-other-12345678"),
            ),
            &audit,
        )
        .await;
    assert!(
        matches!(duplicate, Err(StoreError::Conflict(_))),
        "重名应返回冲突"
    );

    // 列表筛选：关键字与状态。
    let (all, total) = repository
        .list(None, None, PageParams::new(Some(1), Some(10)))
        .await
        .expect("查询连接列表失败");
    assert_eq!(total, 2);
    assert_eq!(all.len(), 2);
    let (matched, total) = repository
        .list(Some("ollama"), None, PageParams::new(None, None))
        .await
        .expect("按供应商筛选失败");
    assert_eq!(total, 1);
    assert_eq!(matched[0].name, "local");
    let (disabled, total) = repository
        .list(None, Some("disabled"), PageParams::new(None, None))
        .await
        .expect("按状态筛选失败");
    assert_eq!(total, 0);
    assert!(disabled.is_empty());

    // 更新：空串凭据保留原值；版本递增。
    let mut renamed = model_connection_input(
        "default-renamed",
        "openai",
        "https://proxy.example.com/v1",
        Some(""),
    );
    renamed.timeout_ms = 45_000;
    let updated = repository
        .update(created.id, created.version, renamed, &audit)
        .await
        .expect("更新连接失败");
    let updated = match updated {
        WriteResult::Ok(item) => item,
        other => panic!("更新应成功，实际：{other:?}"),
    };
    assert_eq!(updated.name, "default-renamed");
    assert_eq!(updated.base_url, "https://proxy.example.com/v1");
    assert_eq!(updated.timeout_ms, 45_000);
    assert_eq!(updated.version, created.version + 1);
    assert!(updated.has_api_key, "留空凭据应保留原值");
    assert_eq!(updated.api_key_masked.as_deref(), Some("sk-****1234"));

    // 乐观锁冲突。
    let stale = repository
        .update(
            created.id,
            created.version,
            model_connection_input(
                "stale",
                "openai",
                "https://api.openai.com/v1",
                Some("sk-stale-12345678"),
            ),
            &audit,
        )
        .await
        .expect("过期更新不应是存储错误");
    assert!(matches!(stale, WriteResult::Conflict));

    // 启停。
    let disabled = repository
        .set_status(created.id, updated.version, "disabled", &audit)
        .await
        .expect("停用连接失败");
    let disabled = match disabled {
        WriteResult::Ok(item) => item,
        other => panic!("停用应成功，实际：{other:?}"),
    };
    assert_eq!(disabled.status, "disabled");
    assert_eq!(disabled.version, updated.version + 1);

    // 其下存在模型时禁止删除。
    let model_id = next_id();
    sqlx::query(
        "INSERT INTO sys_models (id, workspace_id, connection_id, model, model_type)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(model_id.as_i64())
    .bind(workspace_id.as_i64())
    .bind(created.id.as_i64())
    .bind("gpt-4o-mini")
    .bind("chat")
    .execute(&mut connection)
    .await
    .expect("写入测试模型失败");
    let blocked = repository
        .delete(created.id, &audit)
        .await
        .expect("删除冲突不应是存储错误");
    assert!(
        matches!(blocked, WriteResult::Conflict),
        "连接下存在模型时应拒绝删除"
    );

    // 删除模型后可删除连接。
    sqlx::query("DELETE FROM sys_models WHERE id = $1")
        .bind(model_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试模型失败");
    let deleted = repository
        .delete(created.id, &audit)
        .await
        .expect("删除连接失败");
    assert!(matches!(deleted, WriteResult::Ok(())));
    assert!(
        repository
            .find(created.id)
            .await
            .expect("查询失败")
            .is_none()
    );

    let missing = repository
        .delete(created.id, &audit)
        .await
        .expect("删除不存在不应是存储错误");
    assert!(matches!(missing, WriteResult::NotFound));

    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs WHERE workspace_id = $1 AND action = $2",
    )
    .bind(workspace_id.as_i64())
    .bind("test.model.connection")
    .fetch_one(&mut connection)
    .await
    .expect("查询审计日志失败");
    assert_eq!(
        audit_count, 5,
        "创建 2 次 + 更新 1 次 + 停用 1 次 + 删除 1 次"
    );

    cleanup_model_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn model_connection_proxy_persists_masks_keeps_and_clears() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "model-proxy").await;
    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysModelConnectionRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.model.proxy");

    // 创建：带口令的代理只回掩码，读回原始配置用于出站调用。
    let mut with_proxy = model_connection_input(
        "proxied",
        "openai",
        "https://api.openai.com/v1",
        Some("sk-abcdefgh1234"),
    );
    with_proxy.proxy_url = Some("http://user:proxy-secret@127.0.0.1:7890".to_owned());
    let created = repository
        .create(with_proxy, &audit)
        .await
        .expect("创建带代理连接失败");
    assert!(created.has_proxy);
    assert_eq!(
        created.proxy_url_masked.as_deref(),
        Some("http://user:****@127.0.0.1:7890")
    );
    assert!(
        !created
            .proxy_url_masked
            .as_deref()
            .is_some_and(|value| value.contains("proxy-secret")),
        "掩码不得包含代理口令"
    );
    let target = repository
        .find_target(created.id)
        .await
        .expect("查询探活目标失败")
        .expect("连接应存在");
    assert_eq!(
        target.proxy_url.as_deref(),
        Some("http://user:proxy-secret@127.0.0.1:7890")
    );
    assert!(
        !format!("{target:?}").contains("proxy-secret"),
        "调试输出不得包含代理口令"
    );

    // 更新：省略 proxy_url 保留原值。
    let kept = repository
        .update(
            created.id,
            created.version,
            model_connection_input("proxied", "openai", "https://api.openai.com/v1", Some("")),
            &audit,
        )
        .await
        .expect("更新连接失败");
    let kept = match kept {
        WriteResult::Ok(item) => item,
        other => panic!("更新应成功，实际：{other:?}"),
    };
    assert!(kept.has_proxy, "省略代理应保留原值");
    assert_eq!(kept.version, created.version + 1);

    // 更新：空串清除代理。
    let mut cleared =
        model_connection_input("proxied", "openai", "https://api.openai.com/v1", Some(""));
    cleared.proxy_url = Some(String::new());
    let cleared = repository
        .update(created.id, kept.version, cleared, &audit)
        .await
        .expect("清除代理失败");
    let cleared = match cleared {
        WriteResult::Ok(item) => item,
        other => panic!("清除代理应成功，实际：{other:?}"),
    };
    assert!(!cleared.has_proxy);
    assert!(cleared.proxy_url_masked.is_none());
    let target = repository
        .find_target(created.id)
        .await
        .expect("查询探活目标失败")
        .expect("连接应存在");
    assert!(target.proxy_url.is_none());

    cleanup_model_workspace(&mut connection, workspace_id).await;
}

/// 为测试工作区补种 `model_type` 字典（含启用与停用条目）；默认库的种子仅属于默认工作区。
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
    for (value, label, status, sort) in [
        ("chat", "对话", "active", 10_i32),
        ("embedding", "嵌入", "active", 20_i32),
        ("legacy", "旧类型", "disabled", 30_i32),
    ] {
        let item_id = next_id();
        sqlx::query(
            "INSERT INTO sys_dict_items
                 (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
             VALUES ($1, $2, $3, $4, $5, 'default', $6, $7, false)",
        )
        .bind(item_id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(type_id.as_i64())
        .bind(label)
        .bind(value)
        .bind(sort)
        .bind(status)
        .execute(&mut *connection)
        .await
        .expect("写入模型类型字典项失败");
    }
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn model_repository_manages_models_with_dict_validation_and_uniqueness() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "model-registry").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let connections = SysModelConnectionRepository::new(&database, &scope);
    let models = SysModelRepository::new(&database, &scope);
    let conn_audit = SysAuditEntry::new("test", "test.model.connection");
    let audit = SysAuditEntry::new("test", "test.model");

    let owner_conn = connections
        .create(
            model_connection_input(
                "vendor-a",
                "openai",
                "https://api.openai.com/v1",
                Some("sk-test-123456"),
            ),
            &conn_audit,
        )
        .await
        .expect("创建连接失败");
    let second_conn = connections
        .create(
            model_connection_input("vendor-b", "ollama", "http://localhost:11434/v1", None),
            &conn_audit,
        )
        .await
        .expect("创建第二个连接失败");

    // 创建：模型标识与类型 trim 后落库，默认值正确。
    let created = models
        .create(
            SysModelInput {
                connection_id: owner_conn.id,
                model: " gpt-4o-mini ".to_owned(),
                model_type: " chat ".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建模型失败");
    assert_eq!(created.model, "gpt-4o-mini");
    assert_eq!(created.model_type, "chat");
    assert_eq!(created.connection_id, owner_conn.id);
    assert_eq!(created.status, "active");
    assert_eq!(created.probe_state, "unknown");
    assert!(created.probe_latency_ms.is_none());
    assert!(created.probe_at.is_none());
    assert_eq!(created.capability_overrides, json!({}));
    assert_eq!(created.context_window, None);
    assert_eq!(created.version, 1);

    // 模型标识连接内唯一；跨连接允许同名。
    let duplicate = models
        .create(
            SysModelInput {
                connection_id: owner_conn.id,
                model: "gpt-4o-mini".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await;
    assert!(
        matches!(duplicate, Err(StoreError::Conflict(_))),
        "同连接重名应冲突"
    );
    let other = models
        .create(
            SysModelInput {
                connection_id: second_conn.id,
                model: "gpt-4o-mini".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("跨连接允许相同模型标识");
    assert_eq!(other.connection_id, second_conn.id);

    // 模型类型必须取字典中启用的条目；连接必须存在。
    for (model, model_type) in [("legacy-model", "legacy"), ("unknown-model", "vision")] {
        let rejected = models
            .create(
                SysModelInput {
                    connection_id: owner_conn.id,
                    model: model.to_owned(),
                    model_type: model_type.to_owned(),
                    context_window: None,
                },
                &audit,
            )
            .await;
        assert!(
            matches!(rejected, Err(StoreError::Invalid(_))),
            "模型类型 `{model_type}` 应被拒绝"
        );
    }
    let missing_conn = models
        .create(
            SysModelInput {
                connection_id: next_id(),
                model: "orphan".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await;
    assert!(
        matches!(missing_conn, Err(StoreError::Invalid(_))),
        "不存在的连接应被拒绝"
    );

    // 列表筛选：连接、关键字（忽略大小写）、类型、状态。
    let (all, total) = models
        .list(
            &SysModelFilter::default(),
            PageParams::new(Some(1), Some(10)),
        )
        .await
        .expect("查询模型列表失败");
    assert_eq!(total, 2);
    assert_eq!(all.len(), 2);
    let (by_conn, total) = models
        .list(
            &SysModelFilter {
                connection_id: Some(owner_conn.id),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按连接筛选失败");
    assert_eq!(total, 1);
    assert_eq!(by_conn[0].id, created.id);
    let (by_keyword, total) = models
        .list(
            &SysModelFilter {
                keyword: Some("4O-MINI".to_owned()),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按关键字筛选失败");
    assert_eq!(total, 2);
    assert_eq!(by_keyword.len(), 2);
    let (by_type, total) = models
        .list(
            &SysModelFilter {
                model_type: Some("embedding".to_owned()),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按类型筛选失败");
    assert_eq!(total, 0);
    assert!(by_type.is_empty());
    let (by_status, total) = models
        .list(
            &SysModelFilter {
                status: Some("disabled".to_owned()),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("按状态筛选失败");
    assert_eq!(total, 0);
    assert!(by_status.is_empty());

    // 更新：改名与类型，版本递增；过期版本与重名冲突。
    let updated = models
        .update(
            created.id,
            created.version,
            SysModelUpdate {
                model: " gpt-4o ".to_owned(),
                model_type: "embedding".to_owned(),
                context_window: Some(200_000),
            },
            &audit,
        )
        .await
        .expect("更新模型失败");
    let updated = match updated {
        WriteResult::Ok(item) => item,
        other => panic!("更新应成功，实际：{other:?}"),
    };
    assert_eq!(updated.model, "gpt-4o");
    assert_eq!(updated.model_type, "embedding");
    assert_eq!(updated.context_window, Some(200_000));
    assert_eq!(updated.version, created.version + 1);

    let stale = models
        .update(
            created.id,
            created.version,
            SysModelUpdate {
                model: "stale".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("过期更新不应是存储错误");
    assert!(matches!(stale, WriteResult::Conflict));

    let conflict_model = models
        .create(
            SysModelInput {
                connection_id: owner_conn.id,
                model: "dup-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await
        .expect("创建重名测试模型失败");
    let rename_conflict = models
        .update(
            updated.id,
            updated.version,
            SysModelUpdate {
                model: "dup-model".to_owned(),
                model_type: "embedding".to_owned(),
                context_window: None,
            },
            &audit,
        )
        .await;
    assert!(
        matches!(rename_conflict, Err(StoreError::Conflict(_))),
        "更新为同连接下已有模型标识应冲突"
    );

    // 启停与乐观锁。
    let disabled = models
        .set_status(updated.id, updated.version, "disabled", &audit)
        .await
        .expect("停用模型失败");
    let disabled = match disabled {
        WriteResult::Ok(item) => item,
        other => panic!("停用应成功，实际：{other:?}"),
    };
    assert_eq!(disabled.status, "disabled");
    assert_eq!(disabled.version, updated.version + 1);
    let stale_status = models
        .set_status(updated.id, updated.version, "active", &audit)
        .await
        .expect("过期启停不应是存储错误");
    assert!(matches!(stale_status, WriteResult::Conflict));

    // 连接下存在模型时禁止删除连接；模型删除后可删除连接。
    let blocked = connections
        .delete(owner_conn.id, &conn_audit)
        .await
        .expect("删除冲突不应是存储错误");
    assert!(matches!(blocked, WriteResult::Conflict));

    let deleted = models
        .delete(conflict_model.id, &audit)
        .await
        .expect("删除模型失败");
    assert!(matches!(deleted, WriteResult::Ok(())));
    let deleted = models
        .delete(updated.id, &audit)
        .await
        .expect("删除模型失败");
    assert!(matches!(deleted, WriteResult::Ok(())));
    assert!(
        models
            .find(updated.id)
            .await
            .expect("查询模型失败")
            .is_none()
    );
    let missing = models
        .delete(updated.id, &audit)
        .await
        .expect("删除不存在不应是存储错误");
    assert!(matches!(missing, WriteResult::NotFound));

    let removed_conn = connections
        .delete(owner_conn.id, &conn_audit)
        .await
        .expect("删除空连接失败");
    assert!(matches!(removed_conn, WriteResult::Ok(())));

    // 审计：创建 3 次 + 更新 1 次 + 停用 1 次 + 删除 2 次。
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs WHERE workspace_id = $1 AND action = $2",
    )
    .bind(workspace_id.as_i64())
    .bind("test.model")
    .fetch_one(&mut connection)
    .await
    .expect("查询审计日志失败");
    assert_eq!(audit_count, 7);

    cleanup_model_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn model_probe_target_and_writeback_preserve_version() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "model-probe").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let audit = SysAuditEntry::new("test", "test.model.probe");
    let setup_audit = SysAuditEntry::new("test", "test.model.probe.setup");
    let connections = SysModelConnectionRepository::new(&database, &scope);
    let models = SysModelRepository::new(&database, &scope);

    let created = connections
        .create(
            model_connection_input(
                "default",
                "openai",
                "http://127.0.0.1:9/v1",
                Some("sk-abcdefgh1234"),
            ),
            &setup_audit,
        )
        .await
        .expect("创建连接失败");

    // 探活目标携带明文凭据，但调试输出必须脱敏。
    let target = connections
        .find_target(created.id)
        .await
        .expect("读取探活目标失败")
        .expect("探活目标应存在");
    assert_eq!(target.format, "openai");
    assert_eq!(target.base_url, "http://127.0.0.1:9/v1");
    assert_eq!(target.api_key, "sk-abcdefgh1234");
    assert_eq!(target.timeout_ms, 60_000);
    assert!(!format!("{target:?}").contains("sk-abcdefgh1234"));
    assert!(
        connections
            .find_target(next_id())
            .await
            .expect("读取不存在连接失败")
            .is_none()
    );

    // 回退模型只取启用状态；停用模型被跳过。
    assert!(
        models
            .first_active_model(created.id)
            .await
            .expect("查询回退模型失败")
            .is_none()
    );
    models
        .create(
            SysModelInput {
                connection_id: created.id,
                model: "gpt-4o-mini".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &setup_audit,
        )
        .await
        .expect("创建启用模型失败");
    let disabled = models
        .create(
            SysModelInput {
                connection_id: created.id,
                model: "disabled-model".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &setup_audit,
        )
        .await
        .expect("创建待停用模型失败");
    models
        .set_status(disabled.id, disabled.version, "disabled", &setup_audit)
        .await
        .expect("停用模型失败");
    let fallback = models
        .first_active_model(created.id)
        .await
        .expect("查询回退模型失败");
    assert_eq!(fallback.as_deref(), Some("gpt-4o-mini"));

    // 回写不可达结果：写入结论、原因、耗时、摘要与时间，版本不变。
    let failed = ProbeWrite {
        state: "unreachable",
        reason: Some("auth_failed"),
        latency_ms: 42,
        error: Some("HTTP 401: unauthorized"),
    };
    let updated = match connections
        .set_probe(created.id, &failed, &audit)
        .await
        .expect("回写探活结果失败")
    {
        WriteResult::Ok(item) => item,
        other => panic!("回写应成功，实际：{other:?}"),
    };
    assert_eq!(updated.probe_state, "unreachable");
    assert_eq!(updated.probe_reason.as_deref(), Some("auth_failed"));
    assert_eq!(updated.probe_latency_ms, Some(42));
    assert_eq!(
        updated.probe_error.as_deref(),
        Some("HTTP 401: unauthorized")
    );
    assert!(updated.probe_at.is_some());
    assert_eq!(
        updated.version, created.version,
        "探活回写不应递增乐观锁版本"
    );

    // 再次回写可达：清空原因与错误摘要。
    let reachable = ProbeWrite {
        state: "reachable",
        reason: None,
        latency_ms: 7,
        error: None,
    };
    let updated = match connections
        .set_probe(created.id, &reachable, &audit)
        .await
        .expect("回写可达结果失败")
    {
        WriteResult::Ok(item) => item,
        other => panic!("回写应成功，实际：{other:?}"),
    };
    assert_eq!(updated.probe_state, "reachable");
    assert!(updated.probe_reason.is_none());
    assert_eq!(updated.probe_latency_ms, Some(7));
    assert!(updated.probe_error.is_none());

    // 不存在的连接返回 NotFound，且不产生审计。
    let missing = connections
        .set_probe(next_id(), &reachable, &audit)
        .await
        .expect("回写不存在连接不应是存储错误");
    assert!(matches!(missing, WriteResult::NotFound));
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs WHERE workspace_id = $1 AND action = $2",
    )
    .bind(workspace_id.as_i64())
    .bind("test.model.probe")
    .fetch_one(&mut connection)
    .await
    .expect("查询审计日志失败");
    assert_eq!(audit_count, 2, "两次成功回写各记一条审计，未命中不记");

    cleanup_model_workspace(&mut connection, workspace_id).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn model_probe_writeback_preserves_version() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let (workspace_id, mut connection) = schedule_test_workspace(&url, "model-writeback").await;
    seed_model_type_dict(&mut connection, workspace_id).await;
    let scope = WorkspaceScope::new(workspace_id);
    let audit = SysAuditEntry::new("test", "test.model.writeback");
    let setup_audit = SysAuditEntry::new("test", "test.model.writeback.setup");
    let connections = SysModelConnectionRepository::new(&database, &scope);
    let models = SysModelRepository::new(&database, &scope);
    let owner = connections
        .create(
            model_connection_input(
                "owner",
                "openai",
                "http://127.0.0.1:9/v1",
                Some("sk-abcdefgh1234"),
            ),
            &setup_audit,
        )
        .await
        .expect("创建连接失败");
    let created = models
        .create(
            SysModelInput {
                connection_id: owner.id,
                model: "gpt-4o-mini".to_owned(),
                model_type: "chat".to_owned(),
                context_window: None,
            },
            &setup_audit,
        )
        .await
        .expect("创建模型失败");

    let failed = ProbeWrite {
        state: "auth_reachable",
        reason: Some("model_not_found"),
        latency_ms: 35,
        error: Some("HTTP 404: model not found"),
    };
    let updated = match models
        .set_probe(created.id, &failed, &audit)
        .await
        .expect("回写模型探活失败")
    {
        WriteResult::Ok(item) => item,
        other => panic!("回写应成功，实际：{other:?}"),
    };
    assert_eq!(updated.probe_state, "auth_reachable");
    assert_eq!(updated.probe_reason.as_deref(), Some("model_not_found"));
    assert_eq!(updated.probe_latency_ms, Some(35));
    assert_eq!(
        updated.probe_error.as_deref(),
        Some("HTTP 404: model not found")
    );
    assert!(updated.probe_at.is_some());
    assert_eq!(
        updated.version, created.version,
        "探活回写不应递增乐观锁版本"
    );

    let answerable = ProbeWrite {
        state: "answerable",
        reason: None,
        latency_ms: 12,
        error: None,
    };
    let updated = match models
        .set_probe(created.id, &answerable, &audit)
        .await
        .expect("回写可答失败")
    {
        WriteResult::Ok(item) => item,
        other => panic!("回写应成功，实际：{other:?}"),
    };
    assert_eq!(updated.probe_state, "answerable");
    assert!(updated.probe_reason.is_none());
    assert_eq!(updated.probe_latency_ms, Some(12));
    assert!(updated.probe_error.is_none());

    // 列表返回最新探活结果。
    let (listed, _total) = models
        .list(
            &SysModelFilter {
                connection_id: Some(owner.id),
                ..Default::default()
            },
            PageParams::new(None, None),
        )
        .await
        .expect("查询模型列表失败");
    assert_eq!(listed[0].probe_state, "answerable");
    assert!(listed[0].probe_reason.is_none());
    assert_eq!(listed[0].probe_latency_ms, Some(12));

    // 不存在的模型返回 NotFound，且不产生审计。
    let missing = models
        .set_probe(next_id(), &answerable, &audit)
        .await
        .expect("回写不存在模型不应是存储错误");
    assert!(matches!(missing, WriteResult::NotFound));
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs WHERE workspace_id = $1 AND action = $2",
    )
    .bind(workspace_id.as_i64())
    .bind("test.model.writeback")
    .fetch_one(&mut connection)
    .await
    .expect("查询审计日志失败");
    assert_eq!(audit_count, 2, "两次成功回写各记一条审计，未命中不记");

    cleanup_model_workspace(&mut connection, workspace_id).await;
}
