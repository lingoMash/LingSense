//! 定时任务运行时：租约选主、到期扫描、outbox 派发、run worker、失联回收与过期清理。
//!
//! 调度部分只把到期事实落触发台账并派发 run 消息；执行由 run worker 通过条件认领完成：
//! - 脚本目标按任务创建者当前权限与数据范围执行（权限回收即时生效）；
//! - 内置目标通过注册表调用进程内处理器；
//! - 执行结果先落库再确认消息，运行期间以心跳续期执行租约与 `ack_wait`。
//!
//! 租约只用于降载与 `scheduler_leader` 观测，触发与运行的唯一性由仓储层的行锁与
//! 台账唯一约束保证。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use lingsense_auth::{AuthError, AuthService};
use lingsense_core::config::ScheduleConfig;
use lingsense_core::id::SnowflakeId;
use lingsense_mq::{Nats, RUN_QUEUE_SUBJECT, RunMessage};
use lingsense_rhai::{InvocationChannel, LogLevel, ScriptError, ScriptHost};
use lingsense_schedule::RunDispatchMessage;
use lingsense_store::{
    Database, RUN_STATUS_FAILED, RUN_STATUS_SUCCEEDED, RUN_STATUS_TIMED_OUT, StoreError,
    SysScheduleRepository, SysScheduleRun, SysScheduleRunFinish, SysScheduleSnapshot,
    SysSchedulerLeaseRepository, TARGET_KIND_BUILTIN, TARGET_KIND_SCRIPT, WorkspaceScope,
};
use metrics::{counter, gauge};
use serde_json::Value;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::schedule_tasks::{BuiltinScheduleTaskRegistry, ScheduleTaskContext};

/// 租约名；部署全局单行。
const LEASE_NAME: &str = "scheduler";
/// 单次到期扫描处理的任务上限。
const DUE_SCAN_BATCH: i64 = 100;
/// 单次 outbox 派发的运行上限。
const OUTBOX_BATCH: i64 = 100;
/// 已派发但仍在排队的运行重发间隔（秒）。
const OUTBOX_RESEND_SECONDS: i64 = 30;
/// 过期触发台账清理周期。
const CLEANUP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// run worker 单次拉取消息的等待上限。
const RUN_FETCH_WAIT: Duration = Duration::from_millis(1_500);
/// run worker 拉取失败后的重试间隔。
const WORKER_RETRY_DELAY: Duration = Duration::from_secs(1);
/// 消费者创建失败后的重试间隔。
const CONSUMER_RETRY_DELAY: Duration = Duration::from_secs(2);
/// 消息处理失败时的重投延迟。
const RUN_RETRY_DELAY: Duration = Duration::from_secs(5);

/// 运行错误码：任务没有所有者用户。
const RUN_ERROR_OWNER_MISSING: &str = "owner_missing";
/// 运行错误码：所有者已停用、删除或不在工作区。
const RUN_ERROR_OWNER_UNAVAILABLE: &str = "owner_unavailable";
/// 运行错误码：加载所有者权限快照失败。
const RUN_ERROR_OWNER_LOOKUP_FAILED: &str = "owner_lookup_failed";
/// 运行错误码：所有者缺少脚本或入口权限。
const RUN_ERROR_FORBIDDEN: &str = "forbidden";
/// 运行错误码：脚本不存在。
const RUN_ERROR_SCRIPT_NOT_FOUND: &str = "script_not_found";
/// 运行错误码：脚本入口未暴露给 schedule 通道。
const RUN_ERROR_SCRIPT_NOT_EXPOSED: &str = "script_not_exposed";
/// 运行错误码：脚本入口缺失。
const RUN_ERROR_SCRIPT_ENTRY_MISSING: &str = "script_entry_missing";
/// 运行错误码：脚本执行失败。
const RUN_ERROR_SCRIPT_FAILED: &str = "script_failed";
/// 运行错误码：内置任务处理器未注册。
const RUN_ERROR_TARGET_MISSING: &str = "target_missing";
/// 运行错误码：目标类型不支持。
const RUN_ERROR_TARGET_UNSUPPORTED: &str = "target_unsupported";
/// 运行错误码：内置任务参数非法。
const RUN_ERROR_INVALID_ARGS: &str = "invalid_target_args";
/// 运行错误码：运行快照无法解析。
const RUN_ERROR_INVALID_SNAPSHOT: &str = "invalid_snapshot";
/// 运行错误码：执行超时。
const RUN_ERROR_TIMEOUT: &str = "timeout";

/// 调度运行时依赖。
#[derive(Clone)]
pub struct ScheduleRuntimeDeps {
    /// PostgreSQL 连接。
    pub database: Database,
    /// NATS 连接。
    pub nats: Nats,
    /// 认证服务：按任务所有者加载当前权限快照。
    pub auth: Arc<dyn AuthService>,
    /// 脚本运行时句柄。
    pub scripts: Arc<ScriptHost>,
    /// 内置任务处理器注册表。
    pub builtin_tasks: Arc<BuiltinScheduleTaskRegistry>,
}

/// 调度运行时：持有 leader 状态、关闭信号与后台循环监督句柄。
pub struct ScheduleRuntime {
    /// 当前实例是否持有调度器租约。
    leader: AtomicBool,
    /// 关闭信号发送端。
    shutdown: watch::Sender<bool>,
    /// 监督任务句柄：等待租约、leader 与 worker 循环退出。
    supervisor: Mutex<Option<JoinHandle<()>>>,
}

impl ScheduleRuntime {
    /// 启动调度运行时；`enabled = false` 时不启动任何循环，leader 恒为 false。
    pub fn start(deps: ScheduleRuntimeDeps, config: ScheduleConfig, node_id: u16) -> Arc<Self> {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let runtime = Arc::new(Self {
            leader: AtomicBool::new(false),
            shutdown: shutdown_tx,
            supervisor: Mutex::new(None),
        });
        if !config.enabled {
            tracing::info!("scheduler disabled by configuration");
            return runtime;
        }
        let worker = Arc::clone(&runtime);
        let holder_id = holder_id(node_id);
        let handle = tokio::spawn(async move {
            let lease = tokio::spawn(lease_loop(
                deps.database.clone(),
                Arc::clone(&worker),
                config.clone(),
                holder_id.clone(),
                shutdown_rx.clone(),
            ));
            let work = tokio::spawn(leader_loop(
                deps.database.clone(),
                deps.nats.clone(),
                Arc::clone(&worker),
                config.clone(),
                shutdown_rx.clone(),
            ));
            let workers = tokio::spawn(worker_loop(deps, config, holder_id, shutdown_rx));
            let _ = tokio::join!(lease, work, workers);
        });
        if let Ok(mut slot) = runtime.supervisor.lock() {
            *slot = Some(handle);
        }
        tracing::info!("scheduler runtime started");
        runtime
    }

    /// 当前实例是否持有调度器租约。
    pub fn is_leader(&self) -> bool {
        self.leader.load(Ordering::SeqCst)
    }

    /// 请求停止并等待后台循环退出；可重复调用。
    ///
    /// 已开始的 run 会在当前执行完成后退出（worker 在消息之间检查关闭信号）。
    pub async fn shutdown(&self) {
        let _ = self.shutdown.send(true);
        let handle = self.supervisor.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            let _ = handle.await;
        }
        self.set_leader(false);
    }

    /// 更新 leader 状态与指标，并在状态切换时记录日志。
    fn set_leader(&self, leader: bool) {
        let previous = self.leader.swap(leader, Ordering::SeqCst);
        gauge!("lingsense_scheduler_is_leader").set(if leader { 1.0 } else { 0.0 });
        if previous != leader {
            if leader {
                tracing::info!("scheduler became leader");
            } else {
                tracing::info!("scheduler lost leadership");
            }
        }
    }
}

/// 租约持有者标识：主机名（环境变量）+ 节点号；节点号在部署内唯一。
fn holder_id(node_id: u16) -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "unknown".to_owned());
    format!("{host}:{node_id}")
}

/// 租约循环：周期获取或续期，决定本实例是否执行 leader 工作。
async fn lease_loop(
    database: Database,
    runtime: Arc<ScheduleRuntime>,
    config: ScheduleConfig,
    holder_id: String,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker =
        tokio::time::interval(Duration::from_millis(config.lease_renew_interval_ms.max(1)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let leases = SysSchedulerLeaseRepository::new(&database);
    let lease_ttl_seconds = i64::try_from(config.lease_ttl_seconds).unwrap_or(3_600);
    let lease_ttl = chrono::Duration::seconds(lease_ttl_seconds);
    if *shutdown.borrow() {
        return;
    }
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {
                match refresh_lease(&database, &leases, &holder_id, lease_ttl).await {
                    Ok(leader) => runtime.set_leader(leader),
                    Err(error) => {
                        tracing::warn!(error = %error, "scheduler lease refresh failed");
                        runtime.set_leader(false);
                    }
                }
            }
        }
    }
    runtime.set_leader(false);
}

/// 以数据库时间尝试获取或续租，返回是否持有租约。
async fn refresh_lease(
    database: &Database,
    leases: &SysSchedulerLeaseRepository<'_>,
    holder_id: &str,
    lease_ttl: chrono::Duration,
) -> Result<bool, StoreError> {
    let now = database.now().await?;
    leases
        .try_acquire_or_renew(LEASE_NAME, holder_id, now, now + lease_ttl)
        .await
}

/// leader 工作循环：仅持有租约的实例执行到期扫描、outbox 派发、回收与清理。
async fn leader_loop(
    database: Database,
    nats: Nats,
    runtime: Arc<ScheduleRuntime>,
    config: ScheduleConfig,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker = tokio::time::interval(Duration::from_millis(config.scan_interval_ms.max(1)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_cleanup: Option<tokio::time::Instant> = None;
    if *shutdown.borrow() {
        return;
    }
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {
                if !runtime.is_leader() {
                    continue;
                }
                let now = match database.now().await {
                    Ok(now) => now,
                    Err(error) => {
                        tracing::warn!(error = %error, "scheduler read database time failed");
                        continue;
                    }
                };
                let scope = WorkspaceScope::bootstrap();
                let repository = SysScheduleRepository::new(&database, &scope);
                scan_due(&repository, &config, now).await;
                refresh_counts(&repository).await;
                dispatch_runs(&repository, &nats, now).await;
                reap_stale(&repository, now).await;
                cleanup_expired(&repository, &config, now, &mut last_cleanup).await;
            }
        }
    }
}

/// 到期扫描：逐任务在事务内推进触发台账并按并发门禁创建运行或记跳过。
async fn scan_due(
    repository: &SysScheduleRepository<'_>,
    config: &ScheduleConfig,
    now: DateTime<Utc>,
) {
    let due = match repository.list_due(now, DUE_SCAN_BATCH).await {
        Ok(due) => due,
        Err(error) => {
            tracing::warn!(error = %error, "scheduler list due schedules failed");
            return;
        }
    };
    let mut max_lag_seconds = 0_i64;
    for schedule in due {
        match repository
            .materialize_due(schedule.id, now, config.misfire_grace_seconds)
            .await
        {
            Ok(result) => {
                let Some(outcome) = result.outcome else {
                    continue;
                };
                counter!("lingsense_schedule_fires_total", "result" => outcome.as_str())
                    .increment(1);
                if let Some(slot_at) = result.slot_at {
                    let lag = now.signed_duration_since(slot_at).num_seconds().max(0);
                    max_lag_seconds = max_lag_seconds.max(lag);
                }
                tracing::info!(
                    schedule_id = %schedule.id,
                    fire_id = ?result.fire_id,
                    run_id = ?result.run_id,
                    outcome = outcome.as_str(),
                    "schedule fire materialized"
                );
            }
            Err(error) => {
                counter!("lingsense_schedule_fires_total", "result" => "error").increment(1);
                tracing::warn!(
                    schedule_id = %schedule.id,
                    error = %error,
                    "schedule fire materialization failed"
                );
            }
        }
    }
    gauge!("lingsense_schedule_lag_seconds").set(max_lag_seconds as f64);
}

/// 刷新启用与草稿任务数量指标。
async fn refresh_counts(repository: &SysScheduleRepository<'_>) {
    match repository.status_counts().await {
        Ok(counts) => {
            gauge!("lingsense_schedule_active").set(counts.active as f64);
            gauge!("lingsense_schedule_drafts").set(counts.draft as f64);
        }
        Err(error) => tracing::warn!(error = %error, "scheduler refresh schedule counts failed"),
    }
}

/// outbox 派发：把待派发或超过重发窗口的排队运行发布到 `runs.queued`。
async fn dispatch_runs(repository: &SysScheduleRepository<'_>, nats: &Nats, now: DateTime<Utc>) {
    let stale_before = now - chrono::Duration::seconds(OUTBOX_RESEND_SECONDS);
    let runs = match repository
        .list_undispatched_runs(stale_before, OUTBOX_BATCH)
        .await
    {
        Ok(runs) => runs,
        Err(error) => {
            tracing::warn!(error = %error, "scheduler list undispatched runs failed");
            return;
        }
    };
    for run in runs {
        let run_id = run.id.to_string();
        let payload = match RunDispatchMessage::new(run_id.clone()).encode() {
            Ok(payload) => payload,
            Err(error) => {
                tracing::warn!(run_id = %run.id, error = %error, "schedule run message encode failed");
                continue;
            }
        };
        match nats
            .publish_with_id(RUN_QUEUE_SUBJECT, &run_id, payload)
            .await
        {
            Ok(()) => match repository.mark_dispatched(run.id, now).await {
                Ok(true) => tracing::debug!(
                    run_id = %run.id,
                    schedule_id = %run.schedule_id,
                    "schedule run dispatched"
                ),
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    run_id = %run.id,
                    error = %error,
                    "mark schedule run dispatched failed"
                ),
            },
            Err(error) => {
                tracing::warn!(run_id = %run.id, error = %error, "schedule run publish failed");
            }
        }
    }
}

/// 回收执行租约过期的运行（置 `failed(runner_lost)`，不自动重跑）。
async fn reap_stale(repository: &SysScheduleRepository<'_>, now: DateTime<Utc>) {
    match repository.reap_stale_runs(now).await {
        Ok(0) => {}
        Ok(count) => tracing::warn!(count, "reaped stale schedule runs"),
        Err(error) => tracing::warn!(error = %error, "reap stale schedule runs failed"),
    }
}

/// 按保留期清理旧触发台账（仍存在在途运行的不清理）。
async fn cleanup_expired(
    repository: &SysScheduleRepository<'_>,
    config: &ScheduleConfig,
    now: DateTime<Utc>,
    last_cleanup: &mut Option<tokio::time::Instant>,
) {
    let due = last_cleanup.is_none_or(|at| at.elapsed() >= CLEANUP_INTERVAL);
    if !due {
        return;
    }
    *last_cleanup = Some(tokio::time::Instant::now());
    let retention_days = i64::try_from(config.fire_retention_days).unwrap_or(36_500);
    let cutoff = now - chrono::Duration::days(retention_days);
    match repository.purge_fires_before(cutoff).await {
        Ok(0) => {}
        Ok(count) => tracing::info!(count, "purged expired schedule fires"),
        Err(error) => tracing::warn!(error = %error, "purge expired schedule fires failed"),
    }
}

/// run worker 循环：按 `worker_concurrency` 启动并发任务，共享同一 durable 消费者。
async fn worker_loop(
    deps: ScheduleRuntimeDeps,
    config: ScheduleConfig,
    holder_id: String,
    shutdown: watch::Receiver<bool>,
) {
    let concurrency = usize::try_from(config.worker_concurrency.max(1)).unwrap_or(1);
    let mut workers = tokio::task::JoinSet::new();
    for index in 0..concurrency {
        workers.spawn(worker_task(
            deps.clone(),
            config.clone(),
            shutdown.clone(),
            format!("{holder_id}:w{index}"),
        ));
    }
    while workers.join_next().await.is_some() {}
}

/// 单个 run worker：拉取一条消息、认领、执行、落库后确认；执行期间由心跳续租。
async fn worker_task(
    deps: ScheduleRuntimeDeps,
    config: ScheduleConfig,
    mut shutdown: watch::Receiver<bool>,
    runner_id: String,
) {
    let scope = WorkspaceScope::bootstrap();
    let consumer = loop {
        if *shutdown.borrow() {
            return;
        }
        match deps.nats.run_consumer().await {
            Ok(consumer) => break consumer,
            Err(error) => {
                tracing::warn!(error = %error, "schedule run consumer unavailable");
                if sleep_or_shutdown(&mut shutdown, CONSUMER_RETRY_DELAY).await {
                    return;
                }
            }
        }
    };
    loop {
        if *shutdown.borrow() {
            return;
        }
        let fetched = tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
                continue;
            }
            result = consumer.fetch(1, RUN_FETCH_WAIT) => result,
        };
        match fetched {
            Ok(messages) => {
                for message in messages {
                    if *shutdown.borrow() {
                        let _ = message.retry(RUN_RETRY_DELAY).await;
                        return;
                    }
                    process_message(deps.clone(), &config, &scope, &runner_id, message).await;
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, "schedule run fetch failed");
                if sleep_or_shutdown(&mut shutdown, WORKER_RETRY_DELAY).await {
                    return;
                }
            }
        }
    }
}

/// 等待 `delay` 或收到关闭信号；返回 `true` 表示应退出。
async fn sleep_or_shutdown(shutdown: &mut watch::Receiver<bool>, delay: Duration) -> bool {
    if *shutdown.borrow() {
        return true;
    }
    tokio::select! {
        changed = shutdown.changed() => changed.is_err() || *shutdown.borrow(),
        () = tokio::time::sleep(delay) => false,
    }
}

/// 处理一条 run 派发消息：解析 → 条件认领 → 启动心跳 → 执行 → 条件收尾 → 确认消息。
async fn process_message(
    deps: ScheduleRuntimeDeps,
    config: &ScheduleConfig,
    scope: &WorkspaceScope,
    runner_id: &str,
    message: RunMessage,
) {
    let dispatch = match RunDispatchMessage::decode(message.payload()) {
        Ok(dispatch) => dispatch,
        Err(error) => {
            tracing::warn!(error = %error, "invalid schedule run message; dropping delivery");
            let _ = message.terminate().await;
            return;
        }
    };
    let Ok(run_id_raw) = dispatch.run_id.parse::<i64>() else {
        tracing::warn!(run_id = %dispatch.run_id, "invalid schedule run id; dropping delivery");
        let _ = message.terminate().await;
        return;
    };
    let run_id = SnowflakeId::from(run_id_raw);
    let now = match deps.database.now().await {
        Ok(now) => now,
        Err(error) => {
            tracing::warn!(run_id = %run_id, error = %error, "schedule run claim read time failed");
            let _ = message.retry(RUN_RETRY_DELAY).await;
            return;
        }
    };
    let repository = SysScheduleRepository::new(&deps.database, scope);
    let lease_ttl = i64::try_from(config.run_lease_ttl_seconds).unwrap_or(30);
    let lease_until = now + chrono::Duration::seconds(lease_ttl);
    let run = match repository
        .claim_queued_run(run_id, runner_id, now, lease_until)
        .await
    {
        Ok(Some(run)) => run,
        Ok(None) => {
            tracing::debug!(
                run_id = %run_id,
                "schedule run already claimed or finished; acknowledging"
            );
            let _ = message.ack().await;
            return;
        }
        Err(error) => {
            tracing::warn!(run_id = %run_id, error = %error, "claim schedule run failed");
            let _ = message.retry(RUN_RETRY_DELAY).await;
            return;
        }
    };
    let heartbeat = tokio::spawn(run_heartbeat(
        deps.clone(),
        config.clone(),
        run.id,
        runner_id.to_owned(),
        message.clone(),
    ));
    let finish = execute_run(&deps, &run, config).await;
    heartbeat.abort();
    match repository.finish_run(run.id, runner_id, &finish).await {
        Ok(true) => {
            if let Err(error) = message.ack().await {
                tracing::warn!(run_id = %run.id, error = %error, "ack schedule run message failed");
            }
            tracing::info!(
                run_id = %run.id,
                schedule_id = %run.schedule_id,
                status = %finish.status,
                error_code = finish.error_code.as_deref(),
                "schedule run finished"
            );
        }
        Ok(false) => {
            tracing::warn!(
                run_id = %run.id,
                "schedule run already finalized; result not applied"
            );
            let _ = message.ack().await;
        }
        Err(error) => {
            tracing::error!(
                run_id = %run.id,
                error = %error,
                "persist schedule run finish failed"
            );
            let _ = message.retry(RUN_RETRY_DELAY).await;
        }
    }
}

/// 运行心跳：续期执行租约并向队列发送 in-progress ack；运行已收尾时自动退出。
async fn run_heartbeat(
    deps: ScheduleRuntimeDeps,
    config: ScheduleConfig,
    run_id: SnowflakeId,
    runner_id: String,
    message: RunMessage,
) {
    let interval_ms = config.run_heartbeat_interval_ms.max(1);
    let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;
    let scope = WorkspaceScope::bootstrap();
    let repository = SysScheduleRepository::new(&deps.database, &scope);
    let ttl = i64::try_from(config.run_lease_ttl_seconds).unwrap_or(30);
    loop {
        ticker.tick().await;
        let now = match deps.database.now().await {
            Ok(now) => now,
            Err(error) => {
                tracing::warn!(run_id = %run_id, error = %error, "schedule run heartbeat time failed");
                continue;
            }
        };
        match repository
            .heartbeat_run(
                run_id,
                &runner_id,
                now,
                now + chrono::Duration::seconds(ttl),
            )
            .await
        {
            Ok(true) => {
                if let Err(error) = message.progress().await {
                    tracing::warn!(run_id = %run_id, error = %error, "schedule run progress ack failed");
                }
            }
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(run_id = %run_id, error = %error, "schedule run heartbeat failed");
            }
        }
    }
}

/// 目标执行的原始结果。
struct TargetOutcome {
    /// 运行终态：succeeded / failed / timed_out。
    status: &'static str,
    /// 结果 JSON。
    result: Option<Value>,
    /// 日志文本（尚未按上限截断）。
    logs: Option<String>,
    /// 失败或超时的稳定错误码。
    error_code: Option<String>,
    /// 失败说明。
    error_message: Option<String>,
}

impl TargetOutcome {
    /// 执行成功。
    fn succeeded(result: Value, logs: Option<String>) -> Self {
        Self {
            status: RUN_STATUS_SUCCEEDED,
            result: Some(result),
            logs,
            error_code: None,
            error_message: None,
        }
    }

    /// 执行失败。
    fn failed(code: &str, message: impl Into<String>) -> Self {
        Self {
            status: RUN_STATUS_FAILED,
            result: None,
            logs: None,
            error_code: Some(code.to_owned()),
            error_message: Some(message.into()),
        }
    }

    /// 执行超时。
    fn timed_out(message: impl Into<String>) -> Self {
        Self {
            status: RUN_STATUS_TIMED_OUT,
            result: None,
            logs: None,
            error_code: Some(RUN_ERROR_TIMEOUT.to_owned()),
            error_message: Some(message.into()),
        }
    }
}

/// 执行一次已认领的运行并组装收尾结果（不落库）。
async fn execute_run(
    deps: &ScheduleRuntimeDeps,
    run: &SysScheduleRun,
    config: &ScheduleConfig,
) -> SysScheduleRunFinish {
    let started = Instant::now();
    let snapshot = match SysScheduleSnapshot::from_value(&run.snapshot) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return finish_with(
                deps,
                started,
                TargetOutcome::failed(RUN_ERROR_INVALID_SNAPSHOT, error.to_string()),
                config,
            )
            .await;
        }
    };
    let timeout_seconds = effective_timeout_seconds(deps, &snapshot);
    let context = ScheduleTaskContext {
        run_id: run.id,
        schedule_id: run.schedule_id,
        workspace_id: run.workspace_id,
        deadline: timeout_seconds.map(|seconds| Instant::now() + Duration::from_secs(seconds)),
    };
    let execution = execute_target(deps, &snapshot, context);
    let outcome = match timeout_seconds {
        Some(seconds) => {
            match tokio::time::timeout(Duration::from_secs(seconds), execution).await {
                Ok(outcome) => outcome,
                Err(_) => {
                    TargetOutcome::timed_out(format!("schedule run exceeded {seconds}s timeout"))
                }
            }
        }
        None => execution.await,
    };
    finish_with(deps, started, outcome, config).await
}

/// 计算本次运行的有效超时秒数：任务级超时优先，内置任务回落到处理器默认值。
fn effective_timeout_seconds(
    deps: &ScheduleRuntimeDeps,
    snapshot: &SysScheduleSnapshot,
) -> Option<u64> {
    if let Some(seconds) = snapshot
        .timeout_seconds
        .and_then(|value| u64::try_from(value).ok())
        .filter(|value| *value > 0)
    {
        return Some(seconds);
    }
    match snapshot.target_kind.as_str() {
        TARGET_KIND_BUILTIN => deps
            .builtin_tasks
            .get(&snapshot.target_id)
            .map(|task| task.default_timeout_seconds().max(1)),
        _ => None,
    }
}

/// 按目标类型分发执行。
async fn execute_target(
    deps: &ScheduleRuntimeDeps,
    snapshot: &SysScheduleSnapshot,
    context: ScheduleTaskContext,
) -> TargetOutcome {
    match snapshot.target_kind.as_str() {
        TARGET_KIND_SCRIPT => execute_script(deps, snapshot, &context).await,
        TARGET_KIND_BUILTIN => execute_builtin(deps, snapshot, context).await,
        other => TargetOutcome::failed(
            RUN_ERROR_TARGET_UNSUPPORTED,
            format!("unsupported schedule target kind `{other}`"),
        ),
    }
}

/// 执行脚本目标：按所有者当前权限与数据范围解析调用者后走 `schedule` 通道调用。
async fn execute_script(
    deps: &ScheduleRuntimeDeps,
    snapshot: &SysScheduleSnapshot,
    context: &ScheduleTaskContext,
) -> TargetOutcome {
    let Some(owner_id) = snapshot.owner_user_id else {
        return TargetOutcome::failed(
            RUN_ERROR_OWNER_MISSING,
            "schedule has no owner user to execute the script",
        );
    };
    let principal = match deps
        .auth
        .principal_for_user(context.workspace_id, owner_id)
        .await
    {
        Ok(principal) => principal,
        Err(AuthError::AccountDisabled | AuthError::Unauthenticated) => {
            return TargetOutcome::failed(
                RUN_ERROR_OWNER_UNAVAILABLE,
                format!("schedule owner `{owner_id}` is unavailable"),
            );
        }
        Err(error) => {
            return TargetOutcome::failed(
                RUN_ERROR_OWNER_LOOKUP_FAILED,
                format!("failed to resolve schedule owner `{owner_id}`: {error}"),
            );
        }
    };
    let caller = crate::scripts::script_caller(&principal);
    let script_id = snapshot.target_id.clone();
    if !caller.has_permission(&script_id) {
        return TargetOutcome::failed(
            RUN_ERROR_FORBIDDEN,
            format!("schedule owner lacks permission `{script_id}`"),
        );
    }
    let runtime = deps.scripts.current();
    let entry = snapshot.target_entry.as_deref();
    if let Some(permission) = runtime.entry_permission(&script_id, entry)
        && !caller.has_permission(&permission)
    {
        return TargetOutcome::failed(
            RUN_ERROR_FORBIDDEN,
            format!("schedule owner lacks permission `{permission}`"),
        );
    }
    match runtime
        .invoke_with_caller(
            &script_id,
            entry,
            snapshot.target_args.clone(),
            InvocationChannel::Schedule,
            Some(caller),
        )
        .await
    {
        Ok(invocation) => {
            let logs = format_script_logs(&invocation.logs);
            TargetOutcome::succeeded(invocation.result, (!logs.is_empty()).then_some(logs))
        }
        Err(error) => script_error_outcome(error),
    }
}

/// 执行内置任务目标：从注册表取处理器并校验参数后调用。
async fn execute_builtin(
    deps: &ScheduleRuntimeDeps,
    snapshot: &SysScheduleSnapshot,
    context: ScheduleTaskContext,
) -> TargetOutcome {
    let Some(task) = deps.builtin_tasks.get(&snapshot.target_id) else {
        return TargetOutcome::failed(
            RUN_ERROR_TARGET_MISSING,
            format!(
                "builtin schedule task `{}` is not registered",
                snapshot.target_id
            ),
        );
    };
    if let Err(message) = task.validate_args(&snapshot.target_args) {
        return TargetOutcome::failed(RUN_ERROR_INVALID_ARGS, message);
    }
    match task.execute(context, snapshot.target_args.clone()).await {
        Ok(result) => TargetOutcome::succeeded(result, None),
        Err(error) => TargetOutcome::failed(&error.code, error.message),
    }
}

/// 把脚本错误映射为运行结果。
fn script_error_outcome(error: ScriptError) -> TargetOutcome {
    match error {
        ScriptError::Timeout { timeout_ms, .. } => {
            TargetOutcome::timed_out(format!("script timed out after {timeout_ms}ms"))
        }
        ScriptError::NotFound { id } => TargetOutcome::failed(
            RUN_ERROR_SCRIPT_NOT_FOUND,
            format!("script `{id}` not found"),
        ),
        ScriptError::NotExposed { channel, .. } => TargetOutcome::failed(
            RUN_ERROR_SCRIPT_NOT_EXPOSED,
            format!("script is not exposed to channel `{channel}`"),
        ),
        ScriptError::EntryMissing { entry, .. } => TargetOutcome::failed(
            RUN_ERROR_SCRIPT_ENTRY_MISSING,
            format!("script entry `{entry}` is missing"),
        ),
        other => TargetOutcome::failed(RUN_ERROR_SCRIPT_FAILED, other.to_string()),
    }
}

/// 组装运行收尾结果：读数据库时间、计算耗时、截断日志。
async fn finish_with(
    deps: &ScheduleRuntimeDeps,
    started: Instant,
    outcome: TargetOutcome,
    config: &ScheduleConfig,
) -> SysScheduleRunFinish {
    let finished_at = deps.database.now().await.unwrap_or_else(|_| Utc::now());
    let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let max_log_bytes = usize::try_from(config.max_log_bytes).unwrap_or(usize::MAX);
    let logs = outcome.logs.map(|logs| truncate_bytes(logs, max_log_bytes));
    SysScheduleRunFinish {
        status: outcome.status.to_owned(),
        result: outcome.result,
        logs,
        error_code: outcome.error_code,
        error_message: outcome.error_message,
        duration_ms: Some(duration_ms),
        finished_at,
    }
}

/// 把脚本日志格式化为文本：`[level] message` 每行一条。
fn format_script_logs(logs: &[lingsense_rhai::ScriptLog]) -> String {
    use std::fmt::Write;

    let mut output = String::new();
    for log in logs {
        let level = match log.level {
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        };
        let _ = writeln!(output, "[{level}] {}", log.message);
    }
    output
}

/// 按字节上限截断字符串，保留 UTF-8 字符边界。
fn truncate_bytes(text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holder_id_ends_with_node_id() {
        let holder = holder_id(7);
        assert!(holder.ends_with(":7"), "holder 应以节点号结尾：{holder}");
        assert!(!holder.starts_with(':'));
    }

    #[test]
    fn truncates_logs_on_char_boundary() {
        assert_eq!(truncate_bytes("hello".to_owned(), 10), "hello");
        assert_eq!(truncate_bytes("hello".to_owned(), 5), "hello");
        assert_eq!(truncate_bytes("hello".to_owned(), 3), "hel");
        assert_eq!(truncate_bytes("你好".to_owned(), 4), "你");
        assert_eq!(truncate_bytes("你好".to_owned(), 2), "");
        assert_eq!(truncate_bytes("你好".to_owned(), 0), "");
    }

    #[test]
    fn formats_script_logs_by_level() {
        let logs = vec![
            lingsense_rhai::ScriptLog {
                level: LogLevel::Info,
                message: "started".to_owned(),
            },
            lingsense_rhai::ScriptLog {
                level: LogLevel::Error,
                message: "failed".to_owned(),
            },
        ];
        assert_eq!(
            format_script_logs(&logs),
            "[info] started\n[error] failed\n"
        );
        assert_eq!(format_script_logs(&[]), "");
    }

    #[test]
    fn maps_script_errors_to_run_outcomes() {
        let timeout = script_error_outcome(ScriptError::Timeout {
            script: "demo".to_owned(),
            timeout_ms: 5_000,
        });
        assert_eq!(timeout.status, RUN_STATUS_TIMED_OUT);
        assert_eq!(timeout.error_code.as_deref(), Some(RUN_ERROR_TIMEOUT));

        let missing = script_error_outcome(ScriptError::NotFound {
            id: "demo".to_owned(),
        });
        assert_eq!(missing.status, RUN_STATUS_FAILED);
        assert_eq!(
            missing.error_code.as_deref(),
            Some(RUN_ERROR_SCRIPT_NOT_FOUND)
        );

        let not_exposed = script_error_outcome(ScriptError::NotExposed {
            script: "demo".to_owned(),
            channel: "schedule".to_owned(),
        });
        assert_eq!(
            not_exposed.error_code.as_deref(),
            Some(RUN_ERROR_SCRIPT_NOT_EXPOSED)
        );

        let entry_missing = script_error_outcome(ScriptError::EntryMissing {
            script: "demo".to_owned(),
            entry: "run".to_owned(),
        });
        assert_eq!(
            entry_missing.error_code.as_deref(),
            Some(RUN_ERROR_SCRIPT_ENTRY_MISSING)
        );
    }
}
