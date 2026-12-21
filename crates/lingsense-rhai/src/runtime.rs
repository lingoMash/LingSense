//! 脚本装载与执行：目录发现、加载顺序、编译、系统脚本装配与对外调用。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use lingsense_core::i18n::Locale;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use lingsense_core::message::MessageSender;
use lingsense_core::script_context::ScriptCaller;
use lingsense_core::script_db::{ScriptDb, ScriptSqlBatch};
use lingsense_core::script_source::ScriptPackageSource;
use rhai::{AST, Engine, FnAccess};
use serde_json::{Value, json};

use crate::error::ScriptError;
use crate::host::{self, HostEnv, InvocationChannel, ScriptInvocation};
use crate::limits::ScriptLimits;
use crate::manifest::{EntryPermission, MANIFEST_FILE, ScriptKind, ScriptManifest};
use crate::source::FsScriptSource;
use crate::ui::{Navigation, UiSnapshot};
use crate::unit::{ScriptSummary, ScriptUnit};

/// 运行时装载配置。
#[derive(Clone)]
pub struct ScriptRuntimeConfig {
    /// 脚本包来源；目录来源与文件库来源都通过它提供包快照。
    pub source: Arc<dyn ScriptPackageSource>,
    /// 当前工作区。
    pub workspace_id: SnowflakeId,
    /// 进程内共享的雪花 ID 生成器；`id.next()` 使用。
    pub ids: IdGenerator,
    /// 默认限额。
    pub limits: ScriptLimits,
    /// KV 实现；为 `None` 时 `kv.*` 在运行期返回错误。
    pub kv: Option<Arc<dyn KvStore>>,
    /// 数据库实现；为 `None` 时装载期 SQL 与 `db.*` 返回错误。
    pub db: Option<Arc<dyn ScriptDb>>,
    /// 站内消息发送实现；为 `None` 时 `message.send` 返回错误。
    pub message: Option<Arc<dyn MessageSender>>,
}

impl ScriptRuntimeConfig {
    /// 以脚本根目录、工作区、ID 生成器与默认限额构造本地目录来源。
    pub fn new(
        root: impl Into<PathBuf>,
        workspace_id: SnowflakeId,
        ids: IdGenerator,
        limits: ScriptLimits,
    ) -> Self {
        Self::from_source(
            Arc::new(FsScriptSource::new(root.into())),
            workspace_id,
            ids,
            limits,
        )
    }

    /// 以任意脚本包来源构造；来源负责产出与目录来源同形的包快照。
    pub fn from_source(
        source: Arc<dyn ScriptPackageSource>,
        workspace_id: SnowflakeId,
        ids: IdGenerator,
        limits: ScriptLimits,
    ) -> Self {
        Self {
            source,
            workspace_id,
            ids,
            limits,
            kv: None,
            db: None,
            message: None,
        }
    }

    /// 注入 KV 实现。
    pub fn with_kv(mut self, kv: Arc<dyn KvStore>) -> Self {
        self.kv = Some(kv);
        self
    }

    /// 注入脚本数据库实现。
    pub fn with_db(mut self, db: Arc<dyn ScriptDb>) -> Self {
        self.db = Some(db);
        self
    }

    /// 注入站内消息发送实现。
    pub fn with_message(mut self, message: Arc<dyn MessageSender>) -> Self {
        self.message = Some(message);
        self
    }
}

/// 当前已装载脚本包的原始文件内容；发布到文件库时与运行版本保持一致。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptPackageContent {
    /// 清单文件（`manifest.toml`）原文。
    pub manifest: String,
    /// 源码文件名（清单 `file` 字段，缺省 `main.rhai`）。
    pub source_file: String,
    /// 源码原文。
    pub source: String,
    /// 脚本 SQL 文件名（清单 `sql` 字段）；未声明时为 `None`。
    pub sql_file: Option<String>,
    /// 脚本 SQL 原文；未声明时为 `None`。
    pub sql: Option<String>,
}

/// 已装载的脚本运行时；进程内共享。
pub struct ScriptRuntime {
    engine: Arc<Engine>,
    env: Arc<HostEnv>,
    order: Vec<String>,
    navigation: UiSnapshot,
    packages: HashMap<String, ScriptPackageContent>,
}

impl ScriptRuntime {
    /// 发现、校验、编译并按加载顺序装配全部脚本。
    ///
    /// 系统脚本在返回前执行默认入口；任何注册或执行失败都会中止启动。
    pub fn load(config: ScriptRuntimeConfig) -> Result<Self, ScriptError> {
        let started = Instant::now();
        let snapshots = config.source.load_packages()?;
        if snapshots.is_empty() {
            return Err(ScriptError::Unavailable {
                message: "no script packages found in source".to_owned(),
            });
        }

        let mut manifests = Vec::with_capacity(snapshots.len());
        for snapshot in &snapshots {
            let manifest_path = Path::new(&snapshot.label).join(MANIFEST_FILE);
            let manifest = ScriptManifest::parse(&manifest_path, &snapshot.manifest)?;
            if let Some(expected_id) = &snapshot.expected_id
                && manifest.id != *expected_id
            {
                return Err(ScriptError::Manifest {
                    path: manifest_path,
                    message: format!(
                        "script id `{}` does not match its source folder `{expected_id}`",
                        manifest.id
                    ),
                });
            }
            manifest
                .validate()
                .map_err(|message| ScriptError::Manifest {
                    path: manifest_path,
                    message,
                })?;
            manifests.push(manifest);
        }

        let order = resolve_order(&manifests)?;
        let resolved_ids: Vec<String> = order
            .iter()
            .map(|index| manifests[*index].id.clone())
            .collect();
        let env = Arc::new(HostEnv::new(
            config.limits,
            config.workspace_id,
            config.ids,
            config.kv.clone(),
            config.db.clone(),
            config.message.clone(),
        ));
        let engine = Arc::new(host::build_engine(Arc::clone(&env)));
        let _ = env.engine.set(Arc::downgrade(&engine));

        let mut scripts: HashMap<String, Arc<ScriptUnit>> = HashMap::with_capacity(order.len());
        let mut packages: HashMap<String, ScriptPackageContent> =
            HashMap::with_capacity(order.len());
        let mut sql_batches: Vec<ScriptSqlBatch> = Vec::new();
        for index in order {
            let manifest = &manifests[index];
            let snapshot = &snapshots[index];
            let ast = engine
                .compile(&snapshot.source)
                .map_err(|error| ScriptError::Compile {
                    script: manifest.id.clone(),
                    message: error.to_string(),
                })?;
            let functions = public_functions(&ast);
            validate_entries(manifest, &functions)?;
            if let Some(sql_file) = &manifest.sql {
                let sql = snapshot.sql.as_ref().ok_or_else(|| ScriptError::Sql {
                    message: format!(
                        "script `{}` declares sql file `{sql_file}` but the package snapshot has no SQL content",
                        manifest.id
                    ),
                })?;
                sql_batches.push(ScriptSqlBatch {
                    script_id: manifest.id.clone(),
                    sql: sql.clone(),
                });
            }
            scripts.insert(
                manifest.id.clone(),
                Arc::new(ScriptUnit {
                    manifest: manifest.clone(),
                    ast,
                }),
            );
            packages.insert(
                manifest.id.clone(),
                ScriptPackageContent {
                    manifest: snapshot.manifest.clone(),
                    source_file: manifest.file.clone(),
                    source: snapshot.source.clone(),
                    sql_file: manifest.sql.clone(),
                    sql: snapshot.sql.clone(),
                },
            );
        }

        if let Some(first) = sql_batches.first() {
            let db = config.db.as_ref().ok_or_else(|| ScriptError::Sql {
                message: format!(
                    "script `{}` sql requires a configured database",
                    first.script_id
                ),
            })?;
            db.apply_scripts(&sql_batches)
                .map_err(|error| ScriptError::Sql {
                    message: error.message,
                })?;
            tracing::info!(scripts = sql_batches.len(), "script sql executed");
        }

        {
            let mut registry = env.scripts.write().expect("script registry lock poisoned");
            for (id, unit) in &scripts {
                registry.insert(id.clone(), Arc::clone(unit));
            }
        }

        for id in &resolved_ids {
            let unit = env
                .script(id)
                .ok_or_else(|| ScriptError::NotFound { id: id.clone() })?;
            if unit.manifest.kind != ScriptKind::System {
                continue;
            }
            run_system_init(&engine, &env, &unit)?;
        }

        let navigation = {
            let ui = env.ui.lock().expect("ui registry lock poisoned");
            ui.finalize(&scripts, 1)?
        };

        tracing::info!(
            scripts = scripts.len(),
            load_order = ?resolved_ids,
            menus = navigation.counts().0,
            pages = navigation.counts().1,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "rhai scripts loaded"
        );

        Ok(Self {
            engine,
            env,
            order: resolved_ids,
            navigation,
            packages,
        })
    }

    /// 读取指定脚本当前已装载的包原文；脚本不存在时返回 `None`。
    pub fn package(&self, id: &str) -> Option<&ScriptPackageContent> {
        self.packages.get(id)
    }

    /// 已本地化的菜单与页面快照。
    pub fn navigation(&self, locale: Locale) -> Navigation {
        self.navigation.navigation(locale)
    }

    /// 全部脚本摘要。
    pub fn summaries(&self) -> Vec<ScriptSummary> {
        self.env.summaries()
    }

    /// 按 ID 读取单个脚本摘要。
    pub fn summary(&self, id: &str) -> Option<ScriptSummary> {
        self.env.script(id).map(|unit| unit.summary())
    }

    /// 指定脚本的 `invoke` / `schema` 业务接口是否强制加密传输；脚本不存在时返回 `None`。
    pub fn requires_encryption(&self, id: &str) -> Option<bool> {
        self.env
            .script(id)
            .map(|unit| unit.manifest.require_encryption)
    }

    /// 读取脚本声明的入口级按钮权限（入口 -> 声明）。
    pub fn entry_permissions(&self, id: &str) -> Option<BTreeMap<String, EntryPermission>> {
        self.env
            .script(id)
            .map(|unit| unit.manifest.entry_permissions.clone())
    }

    /// 读取指定入口所需按钮权限码；未声明时返回 `None`。
    pub fn entry_permission(&self, script_id: &str, entry: Option<&str>) -> Option<String> {
        let unit = self.env.script(script_id)?;
        let entry = entry
            .map(str::to_owned)
            .unwrap_or_else(|| unit.manifest.entry().to_owned());
        unit.manifest
            .entry_permissions
            .get(&entry)
            .map(|permission| permission.code.clone())
    }

    /// 实际加载顺序。
    pub fn load_order(&self) -> &[String] {
        &self.order
    }

    /// 调用一个脚本入口；校验通道与入口后在阻塞线程池中执行。
    pub async fn invoke(
        &self,
        script_id: &str,
        entry: Option<&str>,
        args: Value,
        channel: InvocationChannel,
    ) -> Result<ScriptInvocation, ScriptError> {
        self.invoke_with_caller(script_id, entry, args, channel, None)
            .await
    }

    /// 带调用者上下文调用脚本入口。
    ///
    /// 调用者身份与数据范围随 `ctx.user` 下传，并作为 `db.query_scoped` 的唯一范围来源；
    /// `caller` 为 `None` 时脚本拿不到数据范围，`db.query_scoped` 会拒绝执行。
    pub async fn invoke_with_caller(
        &self,
        script_id: &str,
        entry: Option<&str>,
        args: Value,
        channel: InvocationChannel,
        caller: Option<ScriptCaller>,
    ) -> Result<ScriptInvocation, ScriptError> {
        let unit = self
            .env
            .script(script_id)
            .ok_or_else(|| ScriptError::NotFound {
                id: script_id.to_owned(),
            })?;
        if unit.manifest.kind != ScriptKind::Script {
            return Err(ScriptError::NotExposed {
                script: script_id.to_owned(),
                channel: channel.as_str().to_owned(),
            });
        }
        if !unit.manifest.is_exposed(channel.as_str()) {
            return Err(ScriptError::NotExposed {
                script: script_id.to_owned(),
                channel: channel.as_str().to_owned(),
            });
        }
        let entry = entry
            .map(str::to_owned)
            .unwrap_or_else(|| unit.manifest.entry().to_owned());
        if !unit.manifest.entries().contains(&entry.as_str()) {
            return Err(ScriptError::EntryMissing {
                script: script_id.to_owned(),
                entry,
            });
        }

        let engine = Arc::clone(&self.engine);
        let env = Arc::clone(&self.env);
        let timeout_ms = unit
            .manifest
            .limits
            .timeout_ms
            .unwrap_or(self.env.limits.timeout_ms);
        let script_id_clone = unit.manifest.id.clone();
        let entry_clone = entry.clone();

        let started = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            let _guard =
                host::begin_invocation(channel, caller, timeout_ms, env.limits.max_log_lines);
            let result = host::execute_unit(&engine, &env, &unit, &entry_clone, args, None)?;
            Ok::<_, ScriptError>(ScriptInvocation {
                script_id: script_id_clone,
                entry: entry_clone,
                result,
                logs: host::take_logs(),
                duration_ms: started.elapsed().as_millis() as u64,
                operations: host::total_operations(),
            })
        })
        .await
        .map_err(|error| ScriptError::Unavailable {
            message: format!("script task panicked or was cancelled: {error}"),
        })??;

        record_metrics(channel, &result, result.duration_ms);
        tracing::info!(
            script = %result.script_id,
            entry = %result.entry,
            channel = channel.as_str(),
            duration_ms = result.duration_ms,
            operations = result.operations,
            "script invocation completed"
        );
        Ok(result)
    }
}

/// 可替换的脚本运行时句柄：支持按原装载配置重新加载并原子切换。
pub struct ScriptHost {
    config: ScriptRuntimeConfig,
    current: RwLock<Arc<ScriptRuntime>>,
    reload_lock: tokio::sync::Mutex<()>,
}

impl ScriptHost {
    /// 由装载配置与首次加载得到的运行时构造。
    pub fn new(config: ScriptRuntimeConfig, runtime: ScriptRuntime) -> Self {
        Self {
            config,
            current: RwLock::new(Arc::new(runtime)),
            reload_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// 当前生效的运行时快照；在途调用继续持有旧快照。
    pub fn current(&self) -> Arc<ScriptRuntime> {
        Arc::clone(
            &self
                .current
                .read()
                .expect("script host runtime lock poisoned"),
        )
    }

    /// 重新扫描并装载脚本；失败时保留旧运行时，成功时原子切换。
    pub async fn reload(&self) -> Result<Arc<ScriptRuntime>, ScriptError> {
        let _guard = self.reload_lock.lock().await;
        let config = self.config.clone();
        let runtime = tokio::task::spawn_blocking(move || ScriptRuntime::load(config))
            .await
            .map_err(|error| ScriptError::Unavailable {
                message: format!("script reload task failed: {error}"),
            })??;
        let runtime = Arc::new(runtime);
        *self
            .current
            .write()
            .expect("script host runtime lock poisoned") = Arc::clone(&runtime);
        tracing::info!(
            scripts = runtime.summaries().len(),
            load_order = ?runtime.load_order(),
            "rhai scripts reloaded"
        );
        Ok(runtime)
    }
}

fn run_system_init(
    engine: &Arc<Engine>,
    env: &Arc<HostEnv>,
    unit: &Arc<ScriptUnit>,
) -> Result<(), ScriptError> {
    let entry = unit.manifest.entry().to_owned();
    let timeout_ms = unit
        .manifest
        .limits
        .timeout_ms
        .unwrap_or(env.limits.timeout_ms);
    let _guard = host::begin_invocation(
        InvocationChannel::System,
        None,
        timeout_ms,
        env.limits.max_log_lines,
    );
    host::execute_unit(engine, env, unit, &entry, json!({}), None)?;
    let logs = host::take_logs();
    tracing::info!(
        script = %unit.manifest.id,
        entry = %entry,
        logs = logs.len(),
        "system script initialized"
    );
    Ok(())
}

fn record_metrics(channel: InvocationChannel, result: &ScriptInvocation, duration_ms: u64) {
    metrics::counter!(
        "lingsense_script_invocations_total",
        "script" => result.script_id.clone(),
        "entry" => result.entry.clone(),
        "channel" => channel.as_str(),
        "status" => "ok",
    )
    .increment(1);
    metrics::histogram!(
        "lingsense_script_duration_seconds",
        "script" => result.script_id.clone(),
        "entry" => result.entry.clone(),
    )
    .record(duration_ms as f64 / 1000.0);
    metrics::counter!(
        "lingsense_rhai_ops",
        "script" => result.script_id.clone(),
    )
    .increment(result.operations);
}

/// 收集公开顶层函数及其参数名。
fn public_functions(ast: &AST) -> HashMap<String, Vec<String>> {
    let mut functions = HashMap::new();
    for function in ast.iter_functions() {
        if function.access == FnAccess::Public {
            functions.insert(
                function.name.to_owned(),
                function
                    .params
                    .iter()
                    .map(|param| (*param).to_owned())
                    .collect(),
            );
        }
    }
    functions
}

/// 入口必须是 `fn entry(ctx, args)`。
fn validate_entries(
    manifest: &ScriptManifest,
    functions: &HashMap<String, Vec<String>>,
) -> Result<(), ScriptError> {
    for entry in manifest.entries() {
        let valid = functions
            .get(entry)
            .is_some_and(|params| params.len() == 2 && params[0] == "ctx" && params[1] == "args");
        if !valid {
            return Err(ScriptError::EntryMissing {
                script: manifest.id.clone(),
                entry: entry.to_owned(),
            });
        }
    }
    Ok(())
}

/// 依赖优先的确定性拓扑排序：系统脚本排在前，随后按 `load_order` 与 ID。
fn resolve_order(manifests: &[ScriptManifest]) -> Result<Vec<usize>, ScriptError> {
    let mut by_id = HashMap::with_capacity(manifests.len());
    for (index, manifest) in manifests.iter().enumerate() {
        if by_id.insert(manifest.id.clone(), index).is_some() {
            return Err(ScriptError::DuplicateId {
                id: manifest.id.clone(),
            });
        }
    }

    let mut indegree = vec![0_usize; manifests.len()];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); manifests.len()];
    for (index, manifest) in manifests.iter().enumerate() {
        for dependency in &manifest.requires {
            let Some(&dependency_index) = by_id.get(dependency) else {
                return Err(ScriptError::DependencyMissing {
                    script: manifest.id.clone(),
                    missing: dependency.clone(),
                });
            };
            if manifest.kind == ScriptKind::System
                && manifests[dependency_index].kind != ScriptKind::System
            {
                return Err(ScriptError::SystemDependency {
                    script: manifest.id.clone(),
                    dependency: dependency.clone(),
                });
            }
            indegree[index] += 1;
            dependents[dependency_index].push(index);
        }
    }

    let mut ready = BinaryHeap::new();
    for (index, degree) in indegree.iter().enumerate() {
        if *degree == 0 {
            ready.push(Reverse(priority(&manifests[index])));
        }
    }

    let mut order = Vec::with_capacity(manifests.len());
    while let Some(Reverse((_, _, id))) = ready.pop() {
        let index = by_id[&id];
        order.push(index);
        for &next in &dependents[index] {
            indegree[next] -= 1;
            if indegree[next] == 0 {
                ready.push(Reverse(priority(&manifests[next])));
            }
        }
    }

    if order.len() != manifests.len() {
        let mut remaining: Vec<String> = manifests
            .iter()
            .enumerate()
            .filter(|(index, _)| indegree[*index] > 0)
            .map(|(_, manifest)| manifest.id.clone())
            .collect();
        remaining.sort();
        return Err(ScriptError::DependencyCycle {
            chain: remaining.join(" -> "),
        });
    }
    Ok(order)
}

/// 排序键：系统脚本优先，其次 load_order，最后 ID。
fn priority(manifest: &ScriptManifest) -> (u8, i32, String) {
    let kind_rank = match manifest.kind {
        ScriptKind::System => 0,
        ScriptKind::Script => 1,
    };
    (kind_rank, manifest.load_order, manifest.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, kind: ScriptKind, order: i32, requires: &[&str]) -> ScriptManifest {
        ScriptManifest {
            kind,
            id: id.to_owned(),
            name: id.to_owned(),
            name_en: None,
            version: "0.1.0".to_owned(),
            description: String::new(),
            description_en: None,
            file: "main.rhai".to_owned(),
            sql: None,
            load_order: order,
            requires: requires.iter().map(|item| (*item).to_owned()).collect(),
            entry: None,
            entries: Vec::new(),
            exposure: Vec::new(),
            require_encryption: true,
            permissions: Default::default(),
            entry_permissions: BTreeMap::new(),
            tool: None,
            limits: Default::default(),
        }
    }

    #[test]
    fn order_prefers_system_then_load_order() {
        let values = vec![
            manifest("demo_b", ScriptKind::Script, 10, &[]),
            manifest("demo_a", ScriptKind::Script, 0, &[]),
            manifest("system_z", ScriptKind::System, 99, &[]),
            manifest("system_a", ScriptKind::System, 0, &[]),
        ];
        let order = resolve_order(&values).expect("order");
        let ids: Vec<&str> = order
            .iter()
            .map(|index| values[*index].id.as_str())
            .collect();
        assert_eq!(ids, vec!["system_a", "system_z", "demo_a", "demo_b"]);
    }

    #[test]
    fn order_honors_dependencies_across_load_order() {
        let values = vec![
            manifest("demo_first", ScriptKind::Script, 100, &["demo_late"]),
            manifest("demo_late", ScriptKind::Script, 0, &[]),
        ];
        let order = resolve_order(&values).expect("order");
        let ids: Vec<&str> = order
            .iter()
            .map(|index| values[*index].id.as_str())
            .collect();
        assert_eq!(ids, vec!["demo_late", "demo_first"]);
    }

    #[test]
    fn detects_cycles_and_system_dependency_violations() {
        let values = vec![
            manifest("demo_a", ScriptKind::Script, 0, &["demo_b"]),
            manifest("demo_b", ScriptKind::Script, 0, &["demo_a"]),
        ];
        assert!(matches!(
            resolve_order(&values),
            Err(ScriptError::DependencyCycle { .. })
        ));

        let values = vec![
            manifest("system_a", ScriptKind::System, 0, &["demo_b"]),
            manifest("demo_b", ScriptKind::Script, 0, &[]),
        ];
        assert!(matches!(
            resolve_order(&values),
            Err(ScriptError::SystemDependency { .. })
        ));
    }

    #[test]
    fn unknown_dependency_is_reported() {
        let values = vec![manifest("demo_a", ScriptKind::Script, 0, &["demo_missing"])];
        assert!(matches!(
            resolve_order(&values),
            Err(ScriptError::DependencyMissing { .. })
        ));
    }
}
