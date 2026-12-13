//! 脚本装载与执行：目录发现、加载顺序、编译、系统脚本装配与对外调用。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use lingsense_core::i18n::Locale;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use rhai::{AST, Engine, FnAccess};
use serde_json::{Value, json};

use crate::error::ScriptError;
use crate::host::{self, HostEnv, InvocationChannel, ScriptInvocation};
use crate::limits::ScriptLimits;
use crate::manifest::{MANIFEST_FILE, ScriptKind, ScriptManifest};
use crate::ui::{Navigation, UiSnapshot};
use crate::unit::{ScriptSummary, ScriptUnit};

/// 运行时装载配置。
#[derive(Clone)]
pub struct ScriptRuntimeConfig {
    /// 脚本根目录；每个包含 `manifest.toml` 的目录是一个脚本包。
    pub root: PathBuf,
    /// 当前工作区。
    pub workspace_id: SnowflakeId,
    /// 进程内共享的雪花 ID 生成器；`id.next()` 使用。
    pub ids: IdGenerator,
    /// 默认限额。
    pub limits: ScriptLimits,
    /// KV 实现；为 `None` 时 `kv.*` 在运行期返回错误。
    pub kv: Option<Arc<dyn KvStore>>,
}

impl ScriptRuntimeConfig {
    /// 以脚本根目录、工作区、ID 生成器与默认限额构造。
    pub fn new(
        root: impl Into<PathBuf>,
        workspace_id: SnowflakeId,
        ids: IdGenerator,
        limits: ScriptLimits,
    ) -> Self {
        Self {
            root: root.into(),
            workspace_id,
            ids,
            limits,
            kv: None,
        }
    }

    /// 注入 KV 实现。
    pub fn with_kv(mut self, kv: Arc<dyn KvStore>) -> Self {
        self.kv = Some(kv);
        self
    }
}

/// 已装载的脚本运行时；进程内共享。
pub struct ScriptRuntime {
    engine: Arc<Engine>,
    env: Arc<HostEnv>,
    order: Vec<String>,
    navigation: UiSnapshot,
}

impl ScriptRuntime {
    /// 发现、校验、编译并按加载顺序装配全部脚本。
    ///
    /// 系统脚本在返回前执行默认入口；任何注册或执行失败都会中止启动。
    pub fn load(config: ScriptRuntimeConfig) -> Result<Self, ScriptError> {
        let started = Instant::now();
        let packages = discover(&config.root)?;
        if packages.is_empty() {
            return Err(ScriptError::Unavailable {
                message: format!("no `{MANIFEST_FILE}` found under {}", config.root.display()),
            });
        }

        let mut manifests = Vec::with_capacity(packages.len());
        for directory in &packages {
            let manifest_path = directory.join(MANIFEST_FILE);
            let manifest = ScriptManifest::load(&manifest_path)?;
            manifest
                .validate()
                .map_err(|message| ScriptError::Manifest {
                    path: manifest_path,
                    message,
                })?;
            manifests.push((directory.clone(), manifest));
        }

        let order = resolve_order(&manifests)?;
        let resolved_ids: Vec<String> = order
            .iter()
            .map(|index| manifests[*index].1.id.clone())
            .collect();
        let env = Arc::new(HostEnv::new(
            config.limits,
            config.workspace_id,
            config.ids,
            config.kv.clone(),
        ));
        let engine = Arc::new(host::build_engine(Arc::clone(&env)));
        let _ = env.engine.set(Arc::downgrade(&engine));

        let mut scripts: HashMap<String, Arc<ScriptUnit>> = HashMap::with_capacity(order.len());
        for index in order {
            let (directory, manifest) = &manifests[index];
            let source_path = directory.join(&manifest.file);
            let source =
                std::fs::read_to_string(&source_path).map_err(|error| ScriptError::Io {
                    script: manifest.id.clone(),
                    path: source_path.clone(),
                    message: error.to_string(),
                })?;
            let ast = engine
                .compile(&source)
                .map_err(|error| ScriptError::Compile {
                    script: manifest.id.clone(),
                    message: error.to_string(),
                })?;
            let functions = public_functions(&ast);
            validate_entries(manifest, &functions)?;
            scripts.insert(
                manifest.id.clone(),
                Arc::new(ScriptUnit {
                    manifest: manifest.clone(),
                    ast,
                }),
            );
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
        })
    }

    /// 已本地化的菜单与页面快照。
    pub fn navigation(&self, locale: Locale) -> Navigation {
        self.navigation.navigation(locale)
    }

    /// 全部脚本摘要。
    pub fn summaries(&self) -> Vec<ScriptSummary> {
        self.env.summaries()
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
            let _guard = host::begin_invocation(channel, timeout_ms, env.limits.max_log_lines);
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
fn resolve_order(manifests: &[(PathBuf, ScriptManifest)]) -> Result<Vec<usize>, ScriptError> {
    let mut by_id = HashMap::with_capacity(manifests.len());
    for (index, (_, manifest)) in manifests.iter().enumerate() {
        if by_id.insert(manifest.id.clone(), index).is_some() {
            return Err(ScriptError::DuplicateId {
                id: manifest.id.clone(),
            });
        }
    }

    let mut indegree = vec![0_usize; manifests.len()];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); manifests.len()];
    for (index, (_, manifest)) in manifests.iter().enumerate() {
        for dependency in &manifest.requires {
            let Some(&dependency_index) = by_id.get(dependency) else {
                return Err(ScriptError::DependencyMissing {
                    script: manifest.id.clone(),
                    missing: dependency.clone(),
                });
            };
            if manifest.kind == ScriptKind::System
                && manifests[dependency_index].1.kind != ScriptKind::System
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
            ready.push(Reverse(priority(&manifests[index].1)));
        }
    }

    let mut order = Vec::with_capacity(manifests.len());
    while let Some(Reverse((_, _, id))) = ready.pop() {
        let index = by_id[&id];
        order.push(index);
        for &next in &dependents[index] {
            indegree[next] -= 1;
            if indegree[next] == 0 {
                ready.push(Reverse(priority(&manifests[next].1)));
            }
        }
    }

    if order.len() != manifests.len() {
        let mut remaining: Vec<String> = manifests
            .iter()
            .enumerate()
            .filter(|(index, _)| indegree[*index] > 0)
            .map(|(_, (_, manifest))| manifest.id.clone())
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

/// 递归发现包含清单的脚本包目录；不进入已识别包的子目录。
fn discover(root: &Path) -> Result<Vec<PathBuf>, ScriptError> {
    if !root.is_dir() {
        return Err(ScriptError::Unavailable {
            message: format!("script root {} is not a directory", root.display()),
        });
    }
    let mut packages = Vec::new();
    walk(root, 0, &mut packages).map_err(|error| ScriptError::Unavailable {
        message: format!("failed to scan {}: {error}", root.display()),
    })?;
    packages.sort();
    Ok(packages)
}

fn walk(directory: &Path, depth: usize, packages: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if depth > 3 {
        return Ok(());
    }
    if directory.join(MANIFEST_FILE).is_file() {
        packages.push(directory.to_path_buf());
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(directory)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        walk(&entry.path(), depth + 1, packages)?;
    }
    Ok(())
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
            load_order: order,
            requires: requires.iter().map(|item| (*item).to_owned()).collect(),
            entry: None,
            entries: Vec::new(),
            exposure: Vec::new(),
            permissions: Default::default(),
            limits: Default::default(),
        }
    }

    fn packages(values: Vec<ScriptManifest>) -> Vec<(PathBuf, ScriptManifest)> {
        values
            .into_iter()
            .map(|manifest| (PathBuf::from(&manifest.id), manifest))
            .collect()
    }

    #[test]
    fn order_prefers_system_then_load_order() {
        let values = packages(vec![
            manifest("demo_b", ScriptKind::Script, 10, &[]),
            manifest("demo_a", ScriptKind::Script, 0, &[]),
            manifest("system_z", ScriptKind::System, 99, &[]),
            manifest("system_a", ScriptKind::System, 0, &[]),
        ]);
        let order = resolve_order(&values).expect("order");
        let ids: Vec<&str> = order
            .iter()
            .map(|index| values[*index].1.id.as_str())
            .collect();
        assert_eq!(ids, vec!["system_a", "system_z", "demo_a", "demo_b"]);
    }

    #[test]
    fn order_honors_dependencies_across_load_order() {
        let values = packages(vec![
            manifest("demo_first", ScriptKind::Script, 100, &["demo_late"]),
            manifest("demo_late", ScriptKind::Script, 0, &[]),
        ]);
        let order = resolve_order(&values).expect("order");
        let ids: Vec<&str> = order
            .iter()
            .map(|index| values[*index].1.id.as_str())
            .collect();
        assert_eq!(ids, vec!["demo_late", "demo_first"]);
    }

    #[test]
    fn detects_cycles_and_system_dependency_violations() {
        let values = packages(vec![
            manifest("demo_a", ScriptKind::Script, 0, &["demo_b"]),
            manifest("demo_b", ScriptKind::Script, 0, &["demo_a"]),
        ]);
        assert!(matches!(
            resolve_order(&values),
            Err(ScriptError::DependencyCycle { .. })
        ));

        let values = packages(vec![
            manifest("system_a", ScriptKind::System, 0, &["demo_b"]),
            manifest("demo_b", ScriptKind::Script, 0, &[]),
        ]);
        assert!(matches!(
            resolve_order(&values),
            Err(ScriptError::SystemDependency { .. })
        ));
    }

    #[test]
    fn unknown_dependency_is_reported() {
        let values = packages(vec![manifest(
            "demo_a",
            ScriptKind::Script,
            0,
            &["demo_missing"],
        )]);
        assert!(matches!(
            resolve_order(&values),
            Err(ScriptError::DependencyMissing { .. })
        ));
    }
}
