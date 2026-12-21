//! Rhai Host API：日志、JSON/时间/ID、平台信息、KV、跨脚本调用与 UI 注册。
//!
//! 执行在阻塞线程中进行；每次顶层调用的上下文放在线程本地，嵌套的 `script.call`
//! 复用同一份预算与截止时间。所有能力按当前脚本清单在调用时校验。

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use lingsense_core::message::{MessageRecipients, MessageSender, RecipientInput, SendMessageInput};
use lingsense_core::script_context::{ScriptCaller, ScriptDataScope};
use lingsense_core::script_db::{ScriptDb, ScriptScopeTarget};
use rhai::{Dynamic, Engine, EvalAltResult, Position, Scope};
use serde::Serialize;
use serde_json::{Value, json};

use crate::error::ScriptError;
use crate::limits::ScriptLimits;
use crate::manifest::ScriptKind;
use crate::ui::{MenuRegistration, PageRegistration, UiBuilder};
use crate::unit::{ScriptSummary, ScriptUnit};

/// 单条日志上限（字符）。
const MAX_LOG_CHARS: usize = 4_096;
/// 单个 KV 值上限（字节）。
const MAX_KV_VALUE_BYTES: usize = 64 * 1024;
/// 单个 KV 键上限（字符）。
const MAX_KV_KEY_CHARS: usize = 256;
/// 进度回调的终止标记：超时。
const PROGRESS_DEADLINE: &str = "lingsense:deadline";
/// 进度回调的终止标记：总操作数超限。
const PROGRESS_OPERATIONS: &str = "lingsense:operations";

/// 脚本调用通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InvocationChannel {
    /// HTTP 直调。
    Api,
    /// 前端页面。
    Frontend,
    /// 系统启动装配。
    System,
    /// 定时任务调度执行。
    Schedule,
}

impl InvocationChannel {
    /// 稳定的机器可读标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Frontend => "frontend",
            Self::System => "system",
            Self::Schedule => "schedule",
        }
    }

    /// 由通道名解析；HTTP 直调入口只接受 `api` 与 `frontend`。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "api" => Some(Self::Api),
            "frontend" => Some(Self::Frontend),
            "system" => Some(Self::System),
            "schedule" => Some(Self::Schedule),
            _ => None,
        }
    }
}

/// 日志级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// 调试。
    Debug,
    /// 信息。
    Info,
    /// 警告。
    Warn,
    /// 错误。
    Error,
}

impl LogLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// 脚本日志。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLog {
    /// 级别。
    pub level: LogLevel,
    /// 内容。
    pub message: String,
}

/// 一次脚本调用的结果。
#[derive(Debug, Clone)]
pub struct ScriptInvocation {
    /// 脚本 ID。
    pub script_id: String,
    /// 入口函数。
    pub entry: String,
    /// 返回值（JSON）。
    pub result: Value,
    /// 脚本日志。
    pub logs: Vec<ScriptLog>,
    /// 墙钟耗时（毫秒）。
    pub duration_ms: u64,
    /// 累计操作数（近似值）。
    pub operations: u64,
}

/// 共享的 Host 环境。
pub(crate) struct HostEnv {
    /// 默认限额。
    pub limits: ScriptLimits,
    /// 当前工作区。
    pub workspace_id: SnowflakeId,
    /// 进程内共享的雪花 ID 生成器；`id.next()` 使用。
    pub ids: IdGenerator,
    /// KV 实现；未配置时 `kv.*` 返回错误。
    pub kv: Option<Arc<dyn KvStore>>,
    /// 数据库实现；未配置时 `db.*` 返回错误。
    pub db: Option<Arc<dyn ScriptDb>>,
    /// 消息发送实现；未配置时 `message.send` 返回错误。
    pub message: Option<Arc<dyn MessageSender>>,
    /// 已编译脚本。
    pub scripts: RwLock<HashMap<String, Arc<ScriptUnit>>>,
    /// 装载期 UI 注册表。
    pub ui: Mutex<UiBuilder>,
    /// 已构建的 Engine；脚本内部调用通过弱引用回到同一实例。
    pub engine: OnceLock<Weak<Engine>>,
}

impl HostEnv {
    /// 构造 Host 环境。
    pub fn new(
        limits: ScriptLimits,
        workspace_id: SnowflakeId,
        ids: IdGenerator,
        kv: Option<Arc<dyn KvStore>>,
        db: Option<Arc<dyn ScriptDb>>,
        message: Option<Arc<dyn MessageSender>>,
    ) -> Self {
        Self {
            limits,
            workspace_id,
            ids,
            kv,
            db,
            message,
            scripts: RwLock::new(HashMap::new()),
            ui: Mutex::new(UiBuilder::default()),
            engine: OnceLock::new(),
        }
    }

    /// 读取脚本单元的克隆引用。
    pub fn script(&self, id: &str) -> Option<Arc<ScriptUnit>> {
        self.scripts
            .read()
            .expect("script registry lock poisoned")
            .get(id)
            .cloned()
    }

    /// 全部脚本摘要，按加载顺序排序。
    pub fn summaries(&self) -> Vec<ScriptSummary> {
        let mut values: Vec<ScriptSummary> = self
            .scripts
            .read()
            .expect("script registry lock poisoned")
            .values()
            .map(|unit| unit.summary())
            .collect();
        values.sort_by(|left, right| {
            left.load_order
                .cmp(&right.load_order)
                .then_with(|| left.id.cmp(&right.id))
        });
        values
    }
}

struct Frame {
    unit: Arc<ScriptUnit>,
    vm_ops: u64,
}

struct ActiveInvocation {
    channel: InvocationChannel,
    caller: Option<ScriptCaller>,
    deadline: Instant,
    timeout_ms: u64,
    max_log_lines: usize,
    frames: Vec<Frame>,
    calls: usize,
    total_ops: u64,
    logs: Vec<ScriptLog>,
}

thread_local! {
    static ACTIVE: RefCell<Option<ActiveInvocation>> = const { RefCell::new(None) };
}

/// 顶层调用守卫；离开作用域时清空线程本地状态。
pub(crate) struct InvocationGuard;

pub(crate) fn begin_invocation(
    channel: InvocationChannel,
    caller: Option<ScriptCaller>,
    timeout_ms: u64,
    max_log_lines: usize,
) -> InvocationGuard {
    ACTIVE.with(|cell| {
        *cell.borrow_mut() = Some(ActiveInvocation {
            channel,
            caller,
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
            timeout_ms,
            max_log_lines,
            frames: Vec::new(),
            calls: 0,
            total_ops: 0,
            logs: Vec::new(),
        });
    });
    InvocationGuard
}

impl Drop for InvocationGuard {
    fn drop(&mut self) {
        ACTIVE.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

fn with_active<T>(callback: impl FnOnce(&mut ActiveInvocation) -> T) -> Option<T> {
    ACTIVE.with(|cell| cell.borrow_mut().as_mut().map(callback))
}

fn current_unit() -> Option<Arc<ScriptUnit>> {
    with_active(|state| state.frames.last().map(|frame| Arc::clone(&frame.unit))).flatten()
}

pub(crate) fn take_logs() -> Vec<ScriptLog> {
    with_active(|state| std::mem::take(&mut state.logs)).unwrap_or_default()
}

pub(crate) fn total_operations() -> u64 {
    with_active(|state| state.total_ops).unwrap_or(0)
}

/// Host API 对象：作用域变量 `log`。
#[derive(Clone, Copy)]
struct LogApi;
/// Host API 对象：作用域变量 `json`。
#[derive(Clone, Copy)]
struct JsonApi;
/// Host API 对象：作用域变量 `time`。
#[derive(Clone, Copy)]
struct TimeApi;
/// Host API 对象：作用域变量 `id`。
#[derive(Clone, Copy)]
struct IdApi;
/// Host API 对象：作用域变量 `platform`。
#[derive(Clone, Copy)]
struct PlatformApi;
/// Host API 对象：作用域变量 `kv`。
#[derive(Clone, Copy)]
struct KvApi;
/// Host API 对象：作用域变量 `db`。
#[derive(Clone, Copy)]
struct DbApi;
/// Host API 对象：作用域变量 `message`。
#[derive(Clone, Copy)]
struct MessageApi;
/// Host API 对象：作用域变量 `script`。
#[derive(Clone, Copy)]
struct ScriptApi;
/// Host API 对象：作用域变量 `ui`。
#[derive(Clone, Copy)]
struct UiApi;

/// 把 Host API 对象注入脚本作用域。
pub(crate) fn install_scope(scope: &mut Scope) {
    scope.push("log", LogApi);
    scope.push("json", JsonApi);
    scope.push("time", TimeApi);
    scope.push("id", IdApi);
    scope.push("platform", PlatformApi);
    scope.push("kv", KvApi);
    scope.push("db", DbApi);
    scope.push("message", MessageApi);
    scope.push("script", ScriptApi);
    scope.push("ui", UiApi);
}

/// 构建共享 Engine；Host API 在此一次性注册。
pub(crate) fn build_engine(env: Arc<HostEnv>) -> Engine {
    let mut engine = Engine::new();
    // 单个脚本的上限按清单在 progress 中判定；Engine 只保留含嵌套调用的硬上限。
    engine.set_max_operations(env.limits.max_total_operations);
    engine.set_max_call_levels(env.limits.max_call_levels);
    engine.set_max_expr_depths(env.limits.max_expr_depths, env.limits.max_expr_depths);
    engine.set_max_variables(env.limits.max_variables);
    engine.set_max_functions(env.limits.max_functions);
    engine.set_max_string_size(env.limits.max_string_size);
    engine.set_max_array_size(env.limits.max_array_size);
    engine.set_max_map_size(env.limits.max_map_size);
    engine.disable_symbol("eval");

    let progress_env = Arc::clone(&env);
    engine.on_progress(move |operations| progress(&progress_env, operations));
    register_host_api(&mut engine, env);
    engine
}

fn progress(env: &HostEnv, operations: u64) -> Option<Dynamic> {
    with_active(|state| {
        let mut per_script_limit = env.limits.max_operations;
        if let Some(frame) = state.frames.last_mut() {
            let delta = operations.saturating_sub(frame.vm_ops);
            frame.vm_ops = operations;
            state.total_ops = state.total_ops.saturating_add(delta);
            per_script_limit = frame
                .unit
                .manifest
                .limits
                .max_operations
                .unwrap_or(env.limits.max_operations);
        }
        if Instant::now() >= state.deadline {
            return Some(Dynamic::from(PROGRESS_DEADLINE));
        }
        if operations > per_script_limit || state.total_ops > env.limits.max_total_operations {
            return Some(Dynamic::from(PROGRESS_OPERATIONS));
        }
        None
    })
    .flatten()
}

/// 注册全部 Host API；方法名按第一个参数类型分派，脚本侧使用 `log.info(...)` 形式。
fn register_host_api(engine: &mut Engine, env: Arc<HostEnv>) {
    engine.register_fn(
        "debug",
        |_api: &mut LogApi, message: Dynamic| -> Result<(), Box<EvalAltResult>> {
            record_log(LogLevel::Debug, dynamic_text(&message))
        },
    );
    engine.register_fn(
        "info",
        |_api: &mut LogApi, message: Dynamic| -> Result<(), Box<EvalAltResult>> {
            record_log(LogLevel::Info, dynamic_text(&message))
        },
    );
    engine.register_fn(
        "warn",
        |_api: &mut LogApi, message: Dynamic| -> Result<(), Box<EvalAltResult>> {
            record_log(LogLevel::Warn, dynamic_text(&message))
        },
    );
    engine.register_fn(
        "error",
        |_api: &mut LogApi, message: Dynamic| -> Result<(), Box<EvalAltResult>> {
            record_log(LogLevel::Error, dynamic_text(&message))
        },
    );

    engine.register_fn(
        "parse",
        |_api: &mut JsonApi, text: &str| -> Result<Dynamic, Box<EvalAltResult>> {
            let value: Value = serde_json::from_str(text)
                .map_err(|error| runtime_error(format!("json.parse failed: {error}")))?;
            rhai::serde::to_dynamic(value)
        },
    );
    engine.register_fn(
        "stringify",
        |_api: &mut JsonApi, value: Dynamic| -> Result<String, Box<EvalAltResult>> {
            let json = serde_json::to_value(&value)
                .map_err(|error| runtime_error(format!("json.stringify failed: {error}")))?;
            serde_json::to_string(&json)
                .map_err(|error| runtime_error(format!("json.stringify failed: {error}")))
        },
    );

    engine.register_fn(
        "now_ms",
        |_api: &mut TimeApi| -> Result<i64, Box<EvalAltResult>> { Ok(now_ms()) },
    );
    let id_env = Arc::clone(&env);
    engine.register_fn(
        "next",
        move |_api: &mut IdApi| -> Result<String, Box<EvalAltResult>> {
            Ok(id_env.ids.next_id().to_string())
        },
    );

    let platform_env = Arc::clone(&env);
    engine.register_fn(
        "info",
        move |_api: &mut PlatformApi| -> Result<Dynamic, Box<EvalAltResult>> {
            json_to_dynamic(json!({
                "name": "LingSense",
                "version": env!("CARGO_PKG_VERSION"),
                "workspace_id": platform_env.workspace_id.to_string(),
                "scripts": platform_env.scripts.read().map(|scripts| scripts.len()).unwrap_or(0),
            }))
        },
    );

    register_kv_api(engine, Arc::clone(&env));
    register_db_api(engine, Arc::clone(&env));
    register_message_api(engine, Arc::clone(&env));
    register_script_api(engine, env);
}

fn register_kv_api(engine: &mut Engine, env: Arc<HostEnv>) {
    let get_env = Arc::clone(&env);
    engine.register_fn(
        "get",
        move |_api: &mut KvApi, key: &str| -> Result<Dynamic, Box<EvalAltResult>> {
            validate_kv_key(key)?;
            let unit = require_unit()?;
            ensure_kv_permission(&unit)?;
            let store = get_env
                .kv
                .as_ref()
                .ok_or_else(|| runtime_error("kv store is not configured"))?;
            let value = store
                .get(get_env.workspace_id, &unit.manifest.id, key)
                .map_err(|error| kv_error(&unit, error.to_string()))?;
            match value {
                Some(value) => json_to_dynamic(value),
                None => Ok(Dynamic::UNIT),
            }
        },
    );

    let set_env = Arc::clone(&env);
    engine.register_fn(
        "set",
        move |_api: &mut KvApi, key: &str, value: Dynamic| -> Result<(), Box<EvalAltResult>> {
            validate_kv_key(key)?;
            let unit = require_unit()?;
            ensure_kv_permission(&unit)?;
            let store = set_env
                .kv
                .as_ref()
                .ok_or_else(|| runtime_error("kv store is not configured"))?;
            let value = serde_json::to_value(&value)
                .map_err(|error| runtime_error(format!("kv.set failed: {error}")))?;
            let bytes = serde_json::to_vec(&value)
                .map(|bytes| bytes.len())
                .unwrap_or(0);
            if bytes > MAX_KV_VALUE_BYTES {
                return Err(runtime_error(format!(
                    "kv.set value is {bytes} bytes, exceeding {MAX_KV_VALUE_BYTES} bytes"
                )));
            }
            store
                .set(set_env.workspace_id, &unit.manifest.id, key, value)
                .map_err(|error| kv_error(&unit, error.to_string()))
        },
    );

    let delete_env = Arc::clone(&env);
    engine.register_fn(
        "delete",
        move |_api: &mut KvApi, key: &str| -> Result<bool, Box<EvalAltResult>> {
            validate_kv_key(key)?;
            let unit = require_unit()?;
            ensure_kv_permission(&unit)?;
            let store = delete_env
                .kv
                .as_ref()
                .ok_or_else(|| runtime_error("kv store is not configured"))?;
            store
                .delete(delete_env.workspace_id, &unit.manifest.id, key)
                .map_err(|error| kv_error(&unit, error.to_string()))
        },
    );

    let list_env = Arc::clone(&env);
    engine.register_fn(
        "list",
        move |_api: &mut KvApi| -> Result<Dynamic, Box<EvalAltResult>> {
            list_keys(&list_env, None)
        },
    );
    let list_prefix_env = Arc::clone(&env);
    engine.register_fn(
        "list",
        move |_api: &mut KvApi, prefix: &str| -> Result<Dynamic, Box<EvalAltResult>> {
            list_keys(&list_prefix_env, Some(prefix))
        },
    );
}

fn list_keys(env: &HostEnv, prefix: Option<&str>) -> Result<Dynamic, Box<EvalAltResult>> {
    let unit = require_unit()?;
    ensure_kv_permission(&unit)?;
    if let Some(prefix) = prefix {
        validate_kv_key(prefix)?;
    }
    let store = env
        .kv
        .as_ref()
        .ok_or_else(|| runtime_error("kv store is not configured"))?;
    let keys = store
        .list(env.workspace_id, &unit.manifest.id, prefix)
        .map_err(|error| kv_error(&unit, error.to_string()))?;
    json_to_dynamic(json!(keys))
}

fn register_db_api(engine: &mut Engine, env: Arc<HostEnv>) {
    let query_env = Arc::clone(&env);
    engine.register_fn(
        "query",
        move |_api: &mut DbApi, sql: &str| -> Result<Dynamic, Box<EvalAltResult>> {
            run_query(&query_env, sql, &[])
        },
    );

    let query_params_env = Arc::clone(&env);
    engine.register_fn(
        "query",
        move |_api: &mut DbApi,
              sql: &str,
              params: Dynamic|
              -> Result<Dynamic, Box<EvalAltResult>> {
            let params = parse_db_params(params)?;
            run_query(&query_params_env, sql, &params)
        },
    );

    let exec_env = Arc::clone(&env);
    engine.register_fn(
        "exec",
        move |_api: &mut DbApi, sql: &str| -> Result<i64, Box<EvalAltResult>> {
            run_exec(&exec_env, sql, &[])
        },
    );

    let exec_params_env = Arc::clone(&env);
    engine.register_fn(
        "exec",
        move |_api: &mut DbApi, sql: &str, params: Dynamic| -> Result<i64, Box<EvalAltResult>> {
            let params = parse_db_params(params)?;
            run_exec(&exec_params_env, sql, &params)
        },
    );

    let query_scoped_env = Arc::clone(&env);
    engine.register_fn(
        "query_scoped",
        move |_api: &mut DbApi,
              target: Dynamic,
              sql: &str,
              params: Dynamic|
              -> Result<Dynamic, Box<EvalAltResult>> {
            let params = parse_db_params(params)?;
            run_query_scoped(&query_scoped_env, &target, sql, &params)
        },
    );

    let query_scoped_plain_env = Arc::clone(&env);
    engine.register_fn(
        "query_scoped",
        move |_api: &mut DbApi,
              target: Dynamic,
              sql: &str|
              -> Result<Dynamic, Box<EvalAltResult>> {
            run_query_scoped(&query_scoped_plain_env, &target, sql, &[])
        },
    );

    let exec_scoped_env = Arc::clone(&env);
    engine.register_fn(
        "exec_scoped",
        move |_api: &mut DbApi,
              target: Dynamic,
              sql: &str,
              params: Dynamic|
              -> Result<i64, Box<EvalAltResult>> {
            let params = parse_db_params(params)?;
            run_exec_scoped(&exec_scoped_env, &target, sql, &params)
        },
    );

    let exec_scoped_plain_env = Arc::clone(&env);
    engine.register_fn(
        "exec_scoped",
        move |_api: &mut DbApi, target: Dynamic, sql: &str| -> Result<i64, Box<EvalAltResult>> {
            run_exec_scoped(&exec_scoped_plain_env, &target, sql, &[])
        },
    );
}

fn run_query(env: &HostEnv, sql: &str, params: &[Value]) -> Result<Dynamic, Box<EvalAltResult>> {
    let unit = require_unit()?;
    ensure_db_permission(&unit)?;
    let db = env
        .db
        .as_ref()
        .ok_or_else(|| runtime_error("database is not configured"))?;
    // 受限数据范围下裸查询按公共数据权限列自动拦截；全量范围或系统装配不附加行级条件。
    let result = if let Some(scope) = restricted_data_scope() {
        validate_scoped_sql(sql)?;
        let target = default_scope_target();
        db.query_scoped(sql, params, &target, &scope)
            .map_err(|error| runtime_error(format!("db.query failed: {}", error.message)))?
    } else {
        db.query(sql, params)
            .map_err(|error| runtime_error(format!("db.query failed: {}", error.message)))?
    };
    json_to_dynamic(result)
}

fn run_exec(env: &HostEnv, sql: &str, params: &[Value]) -> Result<i64, Box<EvalAltResult>> {
    let unit = require_unit()?;
    ensure_db_permission(&unit)?;
    let db = env
        .db
        .as_ref()
        .ok_or_else(|| runtime_error("database is not configured"))?;
    // 受限数据范围下裸写入按公共数据权限列自动拦截；仅支持带 WHERE 的 UPDATE / DELETE。
    let affected = if let Some(scope) = restricted_data_scope() {
        validate_scoped_sql(sql)?;
        let target = default_scope_target();
        db.exec_scoped(sql, params, &target, &scope)
            .map_err(|error| runtime_error(format!("db.exec failed: {}", error.message)))?
    } else {
        db.exec(sql, params)
            .map_err(|error| runtime_error(format!("db.exec failed: {}", error.message)))?
    };
    i64::try_from(affected).map_err(|_| runtime_error("db.exec affected row count exceeds i64"))
}

fn parse_db_params(params: Dynamic) -> Result<Vec<Value>, Box<EvalAltResult>> {
    let value = serde_json::to_value(&params)
        .map_err(|error| runtime_error(format!("db params are invalid: {error}")))?;
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(runtime_error("db params must be an array")),
    }
}

fn ensure_db_permission(unit: &ScriptUnit) -> Result<(), Box<EvalAltResult>> {
    if !unit.manifest.permissions.db {
        return Err(runtime_error(format!(
            "script `{}` did not declare the `db` permission",
            unit.manifest.id
        )));
    }
    Ok(())
}

/// 执行带行级数据范围的查询：范围参数取自当前调用上下文，脚本不可修改。
fn run_query_scoped(
    env: &HostEnv,
    target: &Dynamic,
    sql: &str,
    params: &[Value],
) -> Result<Dynamic, Box<EvalAltResult>> {
    let unit = require_unit()?;
    ensure_db_permission(&unit)?;
    let db = env
        .db
        .as_ref()
        .ok_or_else(|| runtime_error("database is not configured"))?;
    let target = parse_scope_target(target)?;
    validate_scoped_sql(sql)?;
    let scope = current_data_scope().ok_or_else(|| {
        runtime_error(format!(
            "script `{}` db.query_scoped requires the caller data scope",
            unit.manifest.id
        ))
    })?;
    let result = db
        .query_scoped(sql, params, &target, &scope)
        .map_err(|error| runtime_error(format!("db.query_scoped failed: {}", error.message)))?;
    json_to_dynamic(result)
}

/// 执行带行级数据范围的写入：范围参数取自当前调用上下文，脚本不可修改。
fn run_exec_scoped(
    env: &HostEnv,
    target: &Dynamic,
    sql: &str,
    params: &[Value],
) -> Result<i64, Box<EvalAltResult>> {
    let unit = require_unit()?;
    ensure_db_permission(&unit)?;
    let db = env
        .db
        .as_ref()
        .ok_or_else(|| runtime_error("database is not configured"))?;
    let target = parse_scope_target(target)?;
    validate_scoped_sql(sql)?;
    let scope = current_data_scope().ok_or_else(|| {
        runtime_error(format!(
            "script `{}` db.exec_scoped requires the caller data scope",
            unit.manifest.id
        ))
    })?;
    let affected = db
        .exec_scoped(sql, params, &target, &scope)
        .map_err(|error| runtime_error(format!("db.exec_scoped failed: {}", error.message)))?;
    i64::try_from(affected)
        .map_err(|_| runtime_error("db.exec_scoped affected row count exceeds i64"))
}

/// 当前调用的调用者上下文；系统装配与无调用者的直接调用返回 `None`。
fn current_caller() -> Option<ScriptCaller> {
    with_active(|state| state.caller.clone()).flatten()
}

/// 当前调用的调用者数据范围；系统装配与无调用者的直接调用返回 `None`。
fn current_data_scope() -> Option<ScriptDataScope> {
    current_caller().map(|caller| caller.data_scope)
}

/// 当前调用的受限数据范围：无调用者或全量范围时不附加行级条件。
fn restricted_data_scope() -> Option<ScriptDataScope> {
    current_data_scope().filter(|scope| !scope.all)
}

/// 脚本业务表的默认数据范围列：公共数据权限字段 `created_dept_id` / `created_by`。
fn default_scope_target() -> ScriptScopeTarget {
    ScriptScopeTarget {
        dept: "created_dept_id".to_owned(),
        owner: "created_by".to_owned(),
    }
}

/// 解析并校验范围查询目标：只接受 `#{ dept: "...", owner: "..." }`。
fn parse_scope_target(input: &Dynamic) -> Result<ScriptScopeTarget, Box<EvalAltResult>> {
    let value = serde_json::to_value(input)
        .map_err(|error| runtime_error(format!("db scope target is invalid: {error}")))?;
    let target: ScriptScopeTarget = serde_json::from_value(value).map_err(|error| {
        runtime_error(format!(
            "db scope target must be `#{{ dept: \"created_dept_id\", owner: \"created_by\" }}`: {error}"
        ))
    })?;
    validate_scope_column(&target.dept, "dept")?;
    validate_scope_column(&target.owner, "owner")?;
    Ok(target)
}

/// 校验范围列名：单列或 `表别名.列名`，只允许小写 SQL 标识符。
fn validate_scope_column(name: &str, field: &str) -> Result<(), Box<EvalAltResult>> {
    let segments: Vec<&str> = name.split('.').collect();
    let valid = (1..=2).contains(&segments.len())
        && segments.iter().all(|segment| {
            let mut chars = segment.chars();
            let first = chars.next();
            matches!(first, Some(ch) if ch.is_ascii_lowercase() || ch == '_')
                && segment.len() <= 63
                && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
        });
    if !valid {
        return Err(runtime_error(format!(
            "scope `{field}` must be a plain column name like `created_dept_id` or `a.created_dept_id`"
        )));
    }
    Ok(())
}

/// 校验带范围查询的 SQL：单条语句且不含注释，避免宿主追加的范围条件被注释或分号截断。
fn validate_scoped_sql(sql: &str) -> Result<(), Box<EvalAltResult>> {
    if sql.trim().is_empty() {
        return Err(runtime_error("scoped db sql must not be empty"));
    }
    let bytes = sql.as_bytes();
    let mut index = 0;
    let mut in_string = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if byte == b'\'' {
                if bytes.get(index + 1) == Some(&b'\'') {
                    index += 2;
                    continue;
                }
                in_string = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' => in_string = true,
            b';' => {
                return Err(runtime_error(
                    "scoped db sql must be a single statement without `;`",
                ));
            }
            b'-' if bytes.get(index + 1) == Some(&b'-') => {
                return Err(runtime_error("scoped db sql must not contain SQL comments"));
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                return Err(runtime_error("scoped db sql must not contain SQL comments"));
            }
            _ => {}
        }
        index += 1;
    }
    if in_string {
        return Err(runtime_error(
            "scoped db sql has an unterminated string literal",
        ));
    }
    Ok(())
}

fn register_message_api(engine: &mut Engine, env: Arc<HostEnv>) {
    let send_env = Arc::clone(&env);
    engine.register_fn(
        "send",
        move |_api: &mut MessageApi, input: Dynamic| -> Result<Dynamic, Box<EvalAltResult>> {
            send_message(&send_env, &input)
        },
    );
}

/// 解析后的 `message.send` 入参。
struct ParsedSendMessage {
    recipients: RecipientInput,
    title: String,
    content: String,
    level: Option<String>,
}

/// `message.send(map)`：校验权限与参数形态，绑定当前工作区与调用者后交给同步端口。
fn send_message(env: &HostEnv, input: &Dynamic) -> Result<Dynamic, Box<EvalAltResult>> {
    let unit = require_unit()?;
    ensure_message_permission(&unit)?;
    let parsed = parse_message_send_input(input)?;
    let sender = env
        .message
        .as_ref()
        .ok_or_else(|| runtime_error("message sender is not configured"))?;
    let sender_id = current_caller().and_then(|caller| caller.user_id);
    let result = sender
        .send(
            env.workspace_id,
            sender_id,
            parsed.recipients,
            &parsed.title,
            &parsed.content,
            parsed.level.as_deref(),
        )
        .map_err(|error| message_error(&unit, error.message))?;
    json_to_dynamic(json!({
        "recipientCount": result.recipient_count,
        "messageIds": result.message_ids,
    }))
}

/// 解析 `message.send` 入参：仅允许四个字段，校验类型后按核心规则归一化。
fn parse_message_send_input(input: &Dynamic) -> Result<ParsedSendMessage, Box<EvalAltResult>> {
    let value = serde_json::to_value(input)
        .map_err(|error| runtime_error(format!("message.send input is invalid: {error}")))?;
    let Value::Object(map) = value else {
        return Err(runtime_error("message.send input must be a map"));
    };
    const ALLOWED_KEYS: [&str; 4] = ["recipients", "title", "content", "level"];
    for key in map.keys() {
        if !ALLOWED_KEYS.contains(&key.as_str()) {
            return Err(runtime_error(format!(
                "message.send does not accept field `{key}`"
            )));
        }
    }
    let recipients = map
        .get("recipients")
        .ok_or_else(|| runtime_error("message.send requires field `recipients`"))?;
    let title = map
        .get("title")
        .ok_or_else(|| runtime_error("message.send requires field `title`"))?;
    let content = map
        .get("content")
        .ok_or_else(|| runtime_error("message.send requires field `content`"))?;
    let title = title
        .as_str()
        .ok_or_else(|| runtime_error("message.send field `title` must be a string"))?;
    let content = content
        .as_str()
        .ok_or_else(|| runtime_error("message.send field `content` must be a string"))?;
    let level = match map.get("level") {
        None => None,
        Some(Value::String(level)) => Some(level.as_str()),
        Some(_) => {
            return Err(runtime_error("message.send field `level` must be a string"));
        }
    };
    let recipients = parse_message_recipients(recipients)?;
    let input = SendMessageInput::parse(recipients, title, content, level)
        .map_err(|error| runtime_error(format!("message.send failed: {error}")))?;
    // 未传 level 时保留 None，由服务补默认级别。
    let level = level.map(|_| input.level.as_str().to_owned());
    let recipients = match input.recipients {
        MessageRecipients::All => RecipientInput::All,
        MessageRecipients::Users(ids) => {
            RecipientInput::Users(ids.iter().map(ToString::to_string).collect())
        }
    };
    Ok(ParsedSendMessage {
        recipients,
        title: input.title,
        content: input.content,
        level,
    })
}

/// 解析收件人：`"all"` 或字符串数组；语义（非空、合法 ID）由核心校验完成。
fn parse_message_recipients(value: &Value) -> Result<RecipientInput, Box<EvalAltResult>> {
    match value {
        Value::String(text) if text == "all" => Ok(RecipientInput::All),
        Value::String(_) => Err(runtime_error(
            "message.send field `recipients` must be \"all\" or an array of user id strings",
        )),
        Value::Array(items) => {
            let mut ids = Vec::with_capacity(items.len());
            for item in items {
                let Value::String(id) = item else {
                    return Err(runtime_error(
                        "message.send field `recipients` must contain user id strings",
                    ));
                };
                ids.push(id.clone());
            }
            Ok(RecipientInput::Users(ids))
        }
        _ => Err(runtime_error(
            "message.send field `recipients` must be \"all\" or an array of user id strings",
        )),
    }
}

fn ensure_message_permission(unit: &ScriptUnit) -> Result<(), Box<EvalAltResult>> {
    if !unit.manifest.permissions.message {
        return Err(runtime_error(format!(
            "script `{}` did not declare the `message` permission",
            unit.manifest.id
        )));
    }
    Ok(())
}

fn message_error(unit: &ScriptUnit, message: String) -> Box<EvalAltResult> {
    runtime_error(format!(
        "script `{}` message.send failed: {message}",
        unit.manifest.id
    ))
}

fn register_script_api(engine: &mut Engine, env: Arc<HostEnv>) {
    let list_env = Arc::clone(&env);
    engine.register_fn(
        "list",
        move |_api: &mut ScriptApi| -> Result<Dynamic, Box<EvalAltResult>> {
            let unit = require_unit()?;
            if unit.manifest.kind != ScriptKind::System {
                return Err(runtime_error(
                    "script.list is only available to system scripts",
                ));
            }
            rhai::serde::to_dynamic(list_env.summaries())
        },
    );

    let call_env = Arc::clone(&env);
    engine.register_fn(
        "invoke",
        move |_api: &mut ScriptApi,
              target: &str,
              entry: &str,
              args: Dynamic|
              -> Result<Dynamic, Box<EvalAltResult>> {
            call_script(&call_env, target, entry, args)
        },
    );

    let menu_env = Arc::clone(&env);
    engine.register_fn(
        "menu",
        move |_api: &mut UiApi, input: Dynamic| -> Result<(), Box<EvalAltResult>> {
            let unit = require_system_unit()?;
            let registration: MenuRegistration = rhai::serde::from_dynamic(&input)
                .map_err(|error| runtime_error(format!("ui.menu input is invalid: {error}")))?;
            let mut ui = menu_env.ui.lock().expect("ui registry lock poisoned");
            ui.add_menu(&unit.manifest.id, registration)
                .map_err(runtime_error)
        },
    );

    let page_env = Arc::clone(&env);
    engine.register_fn(
        "page",
        move |_api: &mut UiApi, input: Dynamic| -> Result<(), Box<EvalAltResult>> {
            let unit = require_system_unit()?;
            let registration: PageRegistration = rhai::serde::from_dynamic(&input)
                .map_err(|error| runtime_error(format!("ui.page input is invalid: {error}")))?;
            let mut ui = page_env.ui.lock().expect("ui registry lock poisoned");
            ui.add_page(&unit.manifest.id, registration)
                .map_err(runtime_error)
        },
    );
}

fn call_script(
    env: &Arc<HostEnv>,
    target: &str,
    entry: &str,
    args: Dynamic,
) -> Result<Dynamic, Box<EvalAltResult>> {
    let caller = require_unit()?;
    if !caller.manifest.requires.iter().any(|item| item == target) {
        return Err(runtime_error(format!(
            "script `{}` did not declare dependency on `{target}`",
            caller.manifest.id
        )));
    }
    let target_unit = env
        .script(target)
        .ok_or_else(|| runtime_error(format!("script `{target}` not found")))?;
    if target_unit.manifest.kind != ScriptKind::Script {
        return Err(runtime_error(format!(
            "script `{target}` is a system script and cannot be called"
        )));
    }
    // 工具相互调用同样受当前调用者的角色授权约束：目标脚本工具码与入口按钮权限都必须在授权快照内。
    let current = current_caller().ok_or_else(|| {
        runtime_error(format!(
            "script `{}` script.invoke requires an authenticated caller",
            caller.manifest.id
        ))
    })?;
    if !current.has_permission(target) {
        return Err(runtime_error(format!(
            "script `{}` is not authorized to invoke `{target}`: missing permission `{target}`",
            caller.manifest.id
        )));
    }
    if !target_unit.manifest.entries().contains(&entry) {
        return Err(runtime_error(format!(
            "script `{target}` does not export entry `{entry}`"
        )));
    }
    if let Some(permission) = target_unit.manifest.entry_permissions.get(entry)
        && !current.has_permission(&permission.code)
    {
        return Err(runtime_error(format!(
            "script `{}` is not authorized to invoke `{target}.{entry}`: missing permission `{}`",
            caller.manifest.id, permission.code
        )));
    }

    with_active(|state| {
        state.calls += 1;
        if state.calls > env.limits.max_calls {
            return Err(runtime_error(format!(
                "script `{}` exceeded max call count {}",
                caller.manifest.id, env.limits.max_calls
            )));
        }
        Ok(())
    })
    .unwrap_or_else(|| Err(runtime_error("script runtime is unavailable")))?;

    let Some(engine) = env.engine.get().and_then(Weak::upgrade) else {
        return Err(runtime_error("script engine is not ready"));
    };
    let args = serde_json::to_value(&args)
        .map_err(|error| runtime_error(format!("script.call args are invalid: {error}")))?;
    let result = execute_unit(
        &engine,
        env,
        &target_unit,
        entry,
        args,
        Some(&caller.manifest.id),
    )
    .map_err(|error| match error {
        ScriptError::Timeout { .. } => Box::new(EvalAltResult::ErrorTerminated(
            Dynamic::from(PROGRESS_DEADLINE),
            Position::NONE,
        )),
        ScriptError::Runtime {
            message, position, ..
        } => {
            let message = position
                .map(|position| format!("{message} ({position})"))
                .unwrap_or(message);
            Box::new(EvalAltResult::ErrorRuntime(
                Dynamic::from(message),
                Position::NONE,
            ))
        }
        other => Box::new(EvalAltResult::ErrorRuntime(
            Dynamic::from(other.to_string()),
            Position::NONE,
        )),
    })?;
    json_to_dynamic(result)
}

fn require_unit() -> Result<Arc<ScriptUnit>, Box<EvalAltResult>> {
    current_unit().ok_or_else(|| runtime_error("script context is missing"))
}

fn require_system_unit() -> Result<Arc<ScriptUnit>, Box<EvalAltResult>> {
    let unit = require_unit()?;
    if unit.manifest.kind != ScriptKind::System {
        return Err(runtime_error(
            "ui registration is only available to system scripts",
        ));
    }
    Ok(unit)
}

fn ensure_kv_permission(unit: &ScriptUnit) -> Result<(), Box<EvalAltResult>> {
    if !unit.manifest.permissions.kv {
        return Err(runtime_error(format!(
            "script `{}` did not declare the `kv` permission",
            unit.manifest.id
        )));
    }
    Ok(())
}

fn record_log(level: LogLevel, message: String) -> Result<(), Box<EvalAltResult>> {
    let unit = require_unit()?;
    let message = truncate_chars(&message, MAX_LOG_CHARS);
    with_active(|state| {
        if state.logs.len() < state.max_log_lines {
            state.logs.push(ScriptLog {
                level,
                message: message.clone(),
            });
        }
    });
    tracing::debug!(
        script = %unit.manifest.id,
        level = level.as_str(),
        message = %message,
        "rhai script log"
    );
    Ok(())
}

fn dynamic_text(value: &Dynamic) -> String {
    value
        .as_immutable_string_ref()
        .map(|text| text.to_string())
        .unwrap_or_else(|_| value.to_string())
}

fn truncate_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_owned();
    }
    let mut truncated: String = value.chars().take(max).collect();
    truncated.push('…');
    truncated
}

fn validate_kv_key(key: &str) -> Result<(), Box<EvalAltResult>> {
    if key.is_empty() || key.chars().count() > MAX_KV_KEY_CHARS {
        return Err(runtime_error(format!(
            "kv key must be 1..={MAX_KV_KEY_CHARS} characters"
        )));
    }
    if key.chars().any(char::is_control) {
        return Err(runtime_error("kv key must not contain control characters"));
    }
    Ok(())
}

fn kv_error(unit: &ScriptUnit, message: String) -> Box<EvalAltResult> {
    runtime_error(format!(
        "script `{}` kv call failed: {message}",
        unit.manifest.id
    ))
}

fn json_to_dynamic(value: Value) -> Result<Dynamic, Box<EvalAltResult>> {
    rhai::serde::to_dynamic(value)
}

fn runtime_error(message: impl Into<String>) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(
        Dynamic::from(message.into()),
        Position::NONE,
    ))
}

/// 在已激活的调用上下文中执行一个脚本入口。
pub(crate) fn execute_unit(
    engine: &Engine,
    env: &HostEnv,
    unit: &Arc<ScriptUnit>,
    entry: &str,
    args: Value,
    caller: Option<&str>,
) -> Result<Value, ScriptError> {
    let script_id = unit.manifest.id.clone();
    enter(unit, env)?;

    let outcome = (|| -> Result<Value, ScriptError> {
        let (channel, deadline_ms, timeout_ms, user) = with_active(|state| {
            (
                state.channel,
                state
                    .deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64,
                state.timeout_ms,
                state
                    .caller
                    .as_ref()
                    .map(caller_json)
                    .unwrap_or(Value::Null),
            )
        })
        .unwrap_or((
            InvocationChannel::System,
            0,
            env.limits.timeout_ms,
            Value::Null,
        ));

        let ctx = json!({
            "channel": channel.as_str(),
            "script": script_id,
            "entry": entry,
            "caller": caller,
            "workspace_id": env.workspace_id.to_string(),
            "deadline_ms": deadline_ms,
            "server_time_ms": now_ms(),
            "user": user,
        });
        let ctx = rhai::serde::to_dynamic(ctx).map_err(|error| ScriptError::Runtime {
            script: script_id.clone(),
            message: format!("failed to build script context: {error}"),
            position: None,
        })?;
        let args = rhai::serde::to_dynamic(args).map_err(|error| ScriptError::Runtime {
            script: script_id.clone(),
            message: format!("failed to convert arguments: {error}"),
            position: None,
        })?;

        let mut scope = Scope::new();
        install_scope(&mut scope);
        let result = engine
            .call_fn::<Dynamic>(&mut scope, &unit.ast, entry, (ctx, args))
            .map_err(|error| map_eval_error(&script_id, timeout_ms, *error))?;

        let value = serde_json::to_value(&result).map_err(|error| ScriptError::Runtime {
            script: script_id.clone(),
            message: format!("result is not JSON serializable: {error}"),
            position: None,
        })?;
        let bytes = serde_json::to_vec(&value)
            .map(|bytes| bytes.len())
            .unwrap_or(0);
        if bytes > env.limits.max_output_bytes {
            return Err(ScriptError::OutputTooLarge {
                script: script_id.clone(),
                bytes,
                max: env.limits.max_output_bytes,
            });
        }
        Ok(value)
    })();

    leave();
    outcome
}

/// 把调用者上下文转换为 `ctx.user`：ID 以字符串输出，数据范围为只读快照。
fn caller_json(caller: &ScriptCaller) -> Value {
    let scope = &caller.data_scope;
    json!({
        "id": caller.user_id.map(|id| id.to_string()),
        "dept_id": caller.dept_id.map(|id| id.to_string()),
        "data_scope": {
            "all": scope.all,
            "dept_ids": scope.dept_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            "self_id": scope.self_id.map(|id| id.to_string()),
        },
    })
}

fn enter(unit: &Arc<ScriptUnit>, env: &HostEnv) -> Result<(), ScriptError> {
    with_active(|state| {
        if state.frames.len() >= env.limits.max_call_depth {
            return Err(ScriptError::CallDepth {
                script: unit.manifest.id.clone(),
                max: env.limits.max_call_depth,
            });
        }
        if Instant::now() >= state.deadline {
            return Err(ScriptError::Timeout {
                script: unit.manifest.id.clone(),
                timeout_ms: state.timeout_ms,
            });
        }
        state.frames.push(Frame {
            unit: Arc::clone(unit),
            vm_ops: 0,
        });
        Ok(())
    })
    .unwrap_or_else(|| {
        Err(ScriptError::Unavailable {
            message: "script context is missing".to_owned(),
        })
    })
}

fn leave() {
    with_active(|state| {
        state.frames.pop();
    });
}

fn map_eval_error(script: &str, timeout_ms: u64, error: EvalAltResult) -> ScriptError {
    let position = error.position();
    let position = (!position.is_none()).then(|| position.to_string());
    match error {
        EvalAltResult::ErrorTerminated(token, _) => {
            let reason = token
                .as_immutable_string_ref()
                .map(|text| text.to_string())
                .unwrap_or_default();
            if reason == PROGRESS_DEADLINE {
                ScriptError::Timeout {
                    script: script.to_owned(),
                    timeout_ms,
                }
            } else {
                ScriptError::Runtime {
                    script: script.to_owned(),
                    message: "operation limit exceeded".to_owned(),
                    position,
                }
            }
        }
        EvalAltResult::ErrorTooManyOperations(_) => ScriptError::Runtime {
            script: script.to_owned(),
            message: "operation limit exceeded".to_owned(),
            position,
        },
        other => ScriptError::Runtime {
            script: script.to_owned(),
            message: other.to_string(),
            position,
        },
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
