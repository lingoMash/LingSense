//! 定时任务执行通路集成测试：租约扫描 → outbox → NATS → run worker → 结果落库。
//!
//! 默认忽略，需要本地 PostgreSQL 与 NATS：
//! `DATABASE_URL=postgres://... NATS_URL=nats://... \
//!  cargo test -p lingsense-api --test schedule_worker -- --ignored --test-threads=1`

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use lingsense_api::schedule_runtime::{ScheduleRuntime, ScheduleRuntimeDeps};
use lingsense_api::schedule_tasks::{
    BuiltinScheduleTask, BuiltinScheduleTaskRegistry, ScheduleTaskContext, ScheduleTaskError,
};
use lingsense_auth::{
    AuthError, AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, Principal, Subject, ToolCode, ToolCodeSet,
    UserVisibility,
};
use lingsense_core::config::ScheduleConfig;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::page::PageParams;
use lingsense_mq::Nats;
use lingsense_rhai::{ScriptHost, ScriptLimits, ScriptRuntime, ScriptRuntimeConfig};
use lingsense_store::{
    Database, SCHEDULE_STATUS_ACTIVE, SCHEDULE_STATUS_COMPLETED, SysAuditEntry, SysScheduleCreate,
    SysScheduleInput, SysScheduleRepository, TARGET_KIND_BUILTIN, TARGET_KIND_SCRIPT,
    TRIGGER_KIND_ONCE, WorkspaceScope,
};
use serde_json::{Value, json};
use sqlx::Connection;

/// 进程内共享的生成器，保证同一测试进程内 ID 不重复。
fn ids() -> IdGenerator {
    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn next_id() -> SnowflakeId {
    ids().next_id()
}

/// 认证服务替身：按用户 ID 返回固定快照，隔离执行通路与真实会话存储。
struct StubAuth {
    workspace_id: SnowflakeId,
    allowed_user: SnowflakeId,
    denied_user: SnowflakeId,
    script_id: String,
}

impl StubAuth {
    fn principal_for(&self, user_id: SnowflakeId, allowed: bool) -> Principal {
        let permissions = if allowed {
            ToolCodeSet::from_tools([ToolCode::parse(&self.script_id).expect("valid script id")])
        } else {
            ToolCodeSet::empty()
        };
        Principal::new(
            Subject::User {
                id: user_id,
                username: format!("sched-{user_id}"),
                nickname: "调度测试用户".to_owned(),
                email: None,
            },
            self.workspace_id,
            Vec::new(),
            Vec::new(),
            permissions,
            if allowed {
                UserVisibility::all()
            } else {
                UserVisibility::default()
            },
            false,
            None,
            0,
            SnowflakeId::from_raw(0),
            String::new(),
            0,
        )
    }
}

#[async_trait]
impl AuthService for StubAuth {
    async fn login(
        &self,
        _request: LoginRequest,
        _client: ClientInfo,
    ) -> Result<LoginSession, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn authenticate(&self, _credential: Credential<'_>) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn authenticate_session(
        &self,
        _session_token_hash: &str,
    ) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn logout(&self, _principal: &Principal) -> Result<(), AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn logout_all(&self, _principal: &Principal) -> Result<u64, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn kick_out(
        &self,
        _actor: &Principal,
        _request: KickOutRequest,
    ) -> Result<u64, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn refresh_principal(&self, _principal: &Principal) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn principal_for_user(
        &self,
        workspace_id: SnowflakeId,
        user_id: SnowflakeId,
    ) -> Result<Principal, AuthError> {
        if workspace_id != self.workspace_id {
            return Err(AuthError::WorkspaceMismatch);
        }
        if user_id == self.allowed_user {
            Ok(self.principal_for(user_id, true))
        } else if user_id == self.denied_user {
            Ok(self.principal_for(user_id, false))
        } else {
            Err(AuthError::Unauthenticated)
        }
    }

    async fn online_sessions(&self) -> Result<Vec<OnlineSession>, AuthError> {
        Ok(Vec::new())
    }

    async fn change_password(
        &self,
        _principal: &Principal,
        _request: ChangePasswordRequest,
    ) -> Result<(), AuthError> {
        Err(AuthError::Unauthenticated)
    }
}

struct EchoBuiltin;

#[async_trait]
impl BuiltinScheduleTask for EchoBuiltin {
    fn id(&self) -> &'static str {
        "demo.echo"
    }

    fn name(&self) -> &'static str {
        "回显"
    }

    fn name_en(&self) -> &'static str {
        "Echo"
    }

    fn description(&self) -> &'static str {
        "原样返回参数"
    }

    fn description_en(&self) -> &'static str {
        "Echo args"
    }

    fn default_timeout_seconds(&self) -> u64 {
        5
    }

    async fn execute(
        &self,
        _ctx: ScheduleTaskContext,
        args: Value,
    ) -> Result<Value, ScheduleTaskError> {
        Ok(json!({ "builtin": true, "args": args }))
    }
}

fn create_script_root(workspace_id: SnowflakeId) -> PathBuf {
    let path = std::env::temp_dir().join(format!("lingsense-schedule-worker-{workspace_id}"));
    let package = path.join("demo_sched");
    std::fs::create_dir_all(&package).expect("create package dir");
    std::fs::write(
        package.join("manifest.toml"),
        r#"
kind = "script"
id = "demo_sched"
name = "排程测试"
version = "0.1.0"
exposure = ["schedule"]
"#,
    )
    .expect("write manifest");
    std::fs::write(
        package.join("main.rhai"),
        r#"
fn run(ctx, args) {
    log.info("scheduled hello");
    #{ doubled: args.value * 2, channel: ctx.channel }
}
"#,
    )
    .expect("write script");
    path
}

fn schedule_input(
    name: &str,
    target_kind: &str,
    target_id: &str,
    target_entry: Option<&str>,
    args: Value,
) -> SysScheduleInput {
    SysScheduleInput {
        name: name.to_owned(),
        description: "执行通路测试".to_owned(),
        trigger_kind: TRIGGER_KIND_ONCE.to_owned(),
        cron_expr: None,
        timezone: "UTC".to_owned(),
        run_at: None,
        target_kind: target_kind.to_owned(),
        target_id: target_id.to_owned(),
        target_entry: target_entry.map(str::to_owned),
        target_args: args,
        max_parallel: 1,
        overflow_policy: "skip".to_owned(),
        misfire_policy: "skip".to_owned(),
        timeout_seconds: Some(5),
    }
}

async fn wait_for_run(
    repository: &SysScheduleRepository<'_>,
    schedule_id: SnowflakeId,
) -> lingsense_store::SysScheduleRun {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut last_seen = None;
    loop {
        if let Ok((runs, _)) = repository
            .list_runs(schedule_id, PageParams::new(None, None))
            .await
            && let Some(run) = runs.into_iter().next()
        {
            if matches!(run.status.as_str(), "succeeded" | "failed" | "timed_out") {
                return run;
            }
            last_seen = Some(run);
        }
        if tokio::time::Instant::now() >= deadline {
            let schedule = repository.find(schedule_id).await;
            panic!(
                "schedule run {schedule_id} did not finish in time; schedule={schedule:?}; last_run={last_seen:?}"
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL 与 NATS"]
async fn worker_executes_script_and_builtin_runs() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_test_writer()
        .try_init();
    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL is required");
    let nats_url = std::env::var("NATS_URL").expect("NATS_URL is required");
    let database = Database::connect(&database_url, 8, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");

    // 单租户部署的调度运行时固定使用默认工作区；测试在该工作区隔离创建任务并在结尾清理。
    let scope = WorkspaceScope::bootstrap();
    let workspace_id = scope.workspace_id();
    let allowed_user = next_id();
    let denied_user = next_id();
    let mut connection = sqlx::PgConnection::connect(&database_url)
        .await
        .expect("直连 PostgreSQL 失败");
    for user in [allowed_user, denied_user] {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, status)
             VALUES ($1, $2, $3, 'test-hash', 'active')",
        )
        .bind(user.as_i64())
        .bind(format!("sched-{}", user.as_i64()))
        .bind("调度测试用户")
        .execute(&mut connection)
        .await
        .expect("创建测试用户失败");
    }

    let stream_name = std::env::var("NATS_STREAM").unwrap_or_else(|_| "LINGSENSE_RUNS".to_owned());
    let nats = Nats::connect(&nats_url, &stream_name)
        .await
        .expect("连接 NATS 失败");
    nats.ensure_stream().await.expect("创建或复用测试流失败");

    let script_root = create_script_root(next_id());
    let script_config =
        ScriptRuntimeConfig::new(&script_root, workspace_id, ids(), ScriptLimits::default());
    let script_runtime = ScriptRuntime::load(script_config.clone()).expect("装载测试脚本失败");
    let scripts = Arc::new(ScriptHost::new(script_config, script_runtime));

    let builtin_tasks = Arc::new(BuiltinScheduleTaskRegistry::new());
    builtin_tasks
        .register(Arc::new(EchoBuiltin))
        .expect("注册内置任务失败");

    let config = ScheduleConfig {
        enabled: true,
        scan_interval_ms: 50,
        misfire_grace_seconds: 60,
        lease_ttl_seconds: 5,
        lease_renew_interval_ms: 100,
        fire_retention_days: 30,
        run_lease_ttl_seconds: 5,
        run_heartbeat_interval_ms: 100,
        worker_concurrency: 2,
        max_log_bytes: 1024,
    };
    let runtime = ScheduleRuntime::start(
        ScheduleRuntimeDeps {
            database: database.clone(),
            nats: nats.clone(),
            auth: Arc::new(StubAuth {
                workspace_id,
                allowed_user,
                denied_user,
                script_id: "demo_sched".to_owned(),
            }),
            scripts,
            builtin_tasks,
        },
        config,
        999,
    );

    let repository = SysScheduleRepository::new(&database, &scope);
    let now = database.now().await.expect("读取数据库时间失败");
    let allowed_audit = SysAuditEntry::new("test", "test.schedule.worker")
        .with_actor_context(Some(allowed_user), None);
    let denied_audit = SysAuditEntry::new("test", "test.schedule.worker")
        .with_actor_context(Some(denied_user), None);

    let mut script_input = schedule_input(
        "脚本排程",
        TARGET_KIND_SCRIPT,
        "demo_sched",
        Some("run"),
        json!({ "value": 21 }),
    );
    script_input.run_at = Some(now);
    let script_schedule = repository
        .create(
            SysScheduleCreate {
                input: script_input,
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(now),
            },
            &allowed_audit,
        )
        .await
        .expect("创建脚本任务失败");

    let mut denied_input = schedule_input(
        "无权限脚本排程",
        TARGET_KIND_SCRIPT,
        "demo_sched",
        Some("run"),
        json!({ "value": 1 }),
    );
    denied_input.run_at = Some(now);
    let denied_schedule = repository
        .create(
            SysScheduleCreate {
                input: denied_input,
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(now),
            },
            &denied_audit,
        )
        .await
        .expect("创建无权限任务失败");

    let mut builtin_input = schedule_input(
        "内置任务排程",
        TARGET_KIND_BUILTIN,
        "demo.echo",
        None,
        json!({ "ping": "pong" }),
    );
    builtin_input.run_at = Some(now);
    let builtin_schedule = repository
        .create(
            SysScheduleCreate {
                input: builtin_input,
                origin: "manual".to_owned(),
                status: SCHEDULE_STATUS_ACTIVE.to_owned(),
                next_fire_at: Some(now),
            },
            &allowed_audit,
        )
        .await
        .expect("创建内置任务失败");

    let script_run = wait_for_run(&repository, script_schedule.id).await;
    assert_eq!(
        script_run.status, "succeeded",
        "脚本运行应成功：{script_run:?}"
    );
    assert_eq!(
        script_run.result,
        Some(json!({ "doubled": 42, "channel": "schedule" }))
    );
    assert!(
        script_run
            .logs
            .as_deref()
            .is_some_and(|logs| logs.contains("[info] scheduled hello")),
        "日志应包含脚本输出：{:?}",
        script_run.logs
    );
    assert!(script_run.error_code.is_none());
    assert!(script_run.finished_at.is_some());
    let script_after = repository
        .find(script_schedule.id)
        .await
        .expect("读取任务失败")
        .expect("任务应存在");
    assert_eq!(script_after.status, SCHEDULE_STATUS_COMPLETED);
    assert_eq!(script_after.last_run_status.as_deref(), Some("succeeded"));

    let denied_run = wait_for_run(&repository, denied_schedule.id).await;
    assert_eq!(
        denied_run.status, "failed",
        "无权限运行应失败：{denied_run:?}"
    );
    assert_eq!(denied_run.error_code.as_deref(), Some("forbidden"));
    assert!(
        denied_run
            .error_message
            .as_deref()
            .is_some_and(|message| message.contains("lacks permission")),
        "应说明缺少脚本权限：{:?}",
        denied_run.error_message
    );

    let builtin_run = wait_for_run(&repository, builtin_schedule.id).await;
    assert_eq!(
        builtin_run.status, "succeeded",
        "内置任务运行应成功：{builtin_run:?}"
    );
    assert_eq!(
        builtin_run.result,
        Some(json!({ "builtin": true, "args": { "ping": "pong" } }))
    );

    runtime.shutdown().await;
    let _ = std::fs::remove_dir_all(&script_root);

    for schedule in [script_schedule.id, denied_schedule.id, builtin_schedule.id] {
        sqlx::query("DELETE FROM sys_schedules WHERE id = $1")
            .bind(schedule.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理测试任务失败");
    }
    sqlx::query(
        "DELETE FROM sys_audit_logs WHERE workspace_id = $1 AND action = 'test.schedule.worker'",
    )
    .bind(workspace_id.as_i64())
    .execute(&mut connection)
    .await
    .expect("清理测试审计失败");
    for user in [allowed_user, denied_user] {
        sqlx::query("DELETE FROM sys_users WHERE id = $1")
            .bind(user.as_i64())
            .execute(&mut connection)
            .await
            .expect("清理测试用户失败");
    }
}
