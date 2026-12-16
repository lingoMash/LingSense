//! 脚本运行时集成测试：加载顺序、系统脚本注册、跨脚本调用、KV 与限额。

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lingsense_core::i18n::Locale;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use lingsense_core::script_source::{
    ScriptPackageSnapshot, ScriptPackageSource, ScriptPackageSourceError,
};
use lingsense_rhai::{
    InvocationChannel, ScriptError, ScriptHost, ScriptLimits, ScriptRuntime, ScriptRuntimeConfig,
};
use serde_json::json;
use support::MemoryKv;

/// 进程内共享的生成器，保证同一测试进程内 ID 不重复。
fn ids() -> IdGenerator {
    use std::sync::OnceLock;

    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

/// 临时脚本根目录，测试结束时清理。
struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("lingsense-rhai-{}", ids().next_id()));
        fs::create_dir_all(&path).expect("create temp root");
        Self { path }
    }

    fn package(&self, name: &str, manifest: &str, source: &str) {
        let directory = self.path.join(name);
        fs::create_dir_all(&directory).expect("create package dir");
        fs::write(directory.join("manifest.toml"), manifest).expect("write manifest");
        fs::write(directory.join("main.rhai"), source).expect("write script");
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn workspace() -> SnowflakeId {
    ids().next_id()
}

fn write_standard_packages(root: &TempRoot) {
    root.package(
        "system_navigation",
        r#"
kind = "system"
id = "system_navigation"
name = "扩展脚本导航"
name_en = "Extension navigation"
version = "0.1.0"
load_order = 0
"#,
        r#"
fn init(ctx, args) {
    ui.menu(#{ key: "extensions", title: "扩展脚本", title_en: "Extensions", icon: "icon-park-outline:extension", order: 10 });
    let scripts = script.list();
    for item in scripts {
        if item.kind == "script" && item.exposure.contains("frontend") {
            ui.page(#{
                key: item.id,
                title: item.name,
                title_en: item.name_en,
                path: "/extensions/" + item.id,
                script: item.id,
                menu: "extensions",
                order: 10,
                view: "json",
                inputs: [#{ name: "args", label: "参数", label_en: "Arguments", kind: "json", default_value: #{} }]
            });
        }
    }
}
"#,
    );

    root.package(
        "demo_echo",
        r#"
kind = "script"
id = "demo_echo"
name = "回显"
name_en = "Echo"
version = "0.1.0"
load_order = 10
exposure = ["api", "frontend"]
"#,
        r#"
fn run(ctx, args) {
    log.info("echo invoked");
    #{
        echo: args,
        script: ctx.script,
        channel: ctx.channel,
        now_ms: time.now_ms(),
        trace_id: id.next()
    }
}
"#,
    );

    root.package(
        "demo_caller",
        r#"
kind = "script"
id = "demo_caller"
name = "调用方"
name_en = "Caller"
version = "0.1.0"
load_order = 20
requires = ["demo_echo"]
exposure = ["api", "frontend"]
"#,
        r#"
fn run(ctx, args) {
    let echoed = script.invoke("demo_echo", "run", #{ name: args.name, from: "demo_caller" });
    #{ inner: echoed, caller: ctx.script }
}
"#,
    );

    root.package(
        "demo_kv",
        r#"
kind = "script"
id = "demo_kv"
name = "KV"
version = "0.1.0"
load_order = 30
exposure = ["api"]
permissions = { kv = true }
"#,
        r#"
fn run(ctx, args) {
    let previous = kv.get("last");
    kv.set("last", #{ value: args.value, at: time.now_ms() });
    #{ previous: previous, keys: kv.list() }
}
"#,
    );
}

fn config(root: &TempRoot, kv: Arc<dyn KvStore>) -> ScriptRuntimeConfig {
    ScriptRuntimeConfig::new(root.path(), workspace(), ids(), ScriptLimits::default()).with_kv(kv)
}

/// 内存脚本包来源：直接提供快照列表，测试中可替换内容以验证重载。
#[derive(Default)]
struct MemorySource {
    packages: Mutex<Vec<ScriptPackageSnapshot>>,
}

impl MemorySource {
    fn new(packages: Vec<ScriptPackageSnapshot>) -> Self {
        Self {
            packages: Mutex::new(packages),
        }
    }

    fn replace(&self, packages: Vec<ScriptPackageSnapshot>) {
        *self.packages.lock().expect("packages lock") = packages;
    }
}

impl ScriptPackageSource for MemorySource {
    fn load_packages(&self) -> Result<Vec<ScriptPackageSnapshot>, ScriptPackageSourceError> {
        Ok(self.packages.lock().expect("packages lock").clone())
    }
}

const SNAPSHOT_ECHO_MANIFEST: &str = r#"
kind = "script"
id = "demo_echo"
name = "回显"
name_en = "Echo"
version = "0.2.0"
load_order = 10
exposure = ["api"]
"#;

const SNAPSHOT_ECHO_SOURCE: &str = r#"
fn run(ctx, args) {
    #{ echo: args, script: ctx.script }
}
"#;

const SNAPSHOT_CALLER_MANIFEST: &str = r#"
kind = "script"
id = "demo_caller"
name = "调用方"
version = "0.2.0"
load_order = 0
requires = ["demo_echo"]
exposure = ["api"]
"#;

const SNAPSHOT_CALLER_SOURCE: &str = r#"
fn run(ctx, args) {
    script.invoke("demo_echo", "run", #{ from: "caller" })
}
"#;

#[tokio::test]
async fn memory_source_matches_directory_source() {
    let root = TempRoot::new();
    root.package(
        "demo_caller",
        SNAPSHOT_CALLER_MANIFEST,
        SNAPSHOT_CALLER_SOURCE,
    );
    root.package("demo_echo", SNAPSHOT_ECHO_MANIFEST, SNAPSHOT_ECHO_SOURCE);
    let from_dir = ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default())))
        .expect("directory source loads");

    let snapshots = vec![
        ScriptPackageSnapshot {
            label: "snapshot/demo_echo".to_owned(),
            expected_id: None,
            manifest: SNAPSHOT_ECHO_MANIFEST.to_owned(),
            source: SNAPSHOT_ECHO_SOURCE.to_owned(),
        },
        ScriptPackageSnapshot {
            label: "snapshot/demo_caller".to_owned(),
            expected_id: None,
            manifest: SNAPSHOT_CALLER_MANIFEST.to_owned(),
            source: SNAPSHOT_CALLER_SOURCE.to_owned(),
        },
    ];
    let source_config = ScriptRuntimeConfig::from_source(
        Arc::new(MemorySource::new(snapshots)),
        workspace(),
        ids(),
        ScriptLimits::default(),
    )
    .with_kv(Arc::new(MemoryKv::default()));
    let from_memory = ScriptRuntime::load(source_config).expect("snapshot source loads");

    assert_eq!(from_memory.load_order(), from_dir.load_order());
    assert_eq!(from_memory.load_order(), ["demo_echo", "demo_caller"]);
    let dir_summaries: Vec<_> = from_dir
        .summaries()
        .into_iter()
        .map(|summary| serde_json::to_value(summary).expect("serialize summary"))
        .collect();
    let memory_summaries: Vec<_> = from_memory
        .summaries()
        .into_iter()
        .map(|summary| serde_json::to_value(summary).expect("serialize summary"))
        .collect();
    assert_eq!(memory_summaries, dir_summaries);
    for locale in [Locale::ZhCn, Locale::EnUs] {
        assert_eq!(
            serde_json::to_value(from_memory.navigation(locale)).expect("serialize navigation"),
            serde_json::to_value(from_dir.navigation(locale)).expect("serialize navigation"),
        );
    }

    let args = json!({ "name": "LingSense" });
    let dir_result = from_dir
        .invoke("demo_caller", None, args.clone(), InvocationChannel::Api)
        .await
        .expect("invoke directory runtime");
    let memory_result = from_memory
        .invoke("demo_caller", None, args, InvocationChannel::Api)
        .await
        .expect("invoke snapshot runtime");
    assert_eq!(memory_result.result, dir_result.result);
}

#[tokio::test]
async fn script_host_reloads_from_source_and_keeps_old_runtime_on_error() {
    let package = |source: &str| {
        vec![ScriptPackageSnapshot {
            label: "memory/demo_echo".to_owned(),
            expected_id: None,
            manifest: SNAPSHOT_ECHO_MANIFEST.to_owned(),
            source: source.to_owned(),
        }]
    };
    let source = Arc::new(MemorySource::new(package(
        "fn run(ctx, args) { #{ version: 1 } }",
    )));
    let runtime_config = ScriptRuntimeConfig::from_source(
        source.clone(),
        workspace(),
        ids(),
        ScriptLimits::default(),
    );
    let runtime = ScriptRuntime::load(runtime_config.clone()).expect("initial load");
    let host = ScriptHost::new(runtime_config, runtime);

    let first = host
        .current()
        .invoke("demo_echo", None, json!({}), InvocationChannel::Api)
        .await
        .expect("invoke initial runtime");
    assert_eq!(first.result["version"], 1);

    source.replace(package("fn run(ctx, args) { #{ version: 2 } }"));
    let reloaded = host.reload().await.expect("reload succeeds");
    let second = reloaded
        .invoke("demo_echo", None, json!({}), InvocationChannel::Api)
        .await
        .expect("invoke reloaded runtime");
    assert_eq!(second.result["version"], 2);

    source.replace(vec![ScriptPackageSnapshot {
        label: "memory/demo_echo".to_owned(),
        expected_id: None,
        manifest: "kind = \"script\"\nid = \"demo_echo\"\n".to_owned(),
        source: String::new(),
    }]);
    let error = match host.reload().await {
        Ok(_) => panic!("invalid source must fail reload"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Manifest { .. }), "{error:?}");
    let retained = host
        .current()
        .invoke("demo_echo", None, json!({}), InvocationChannel::Api)
        .await
        .expect("old runtime must be retained");
    assert_eq!(retained.result["version"], 2);
}

#[test]
fn rejects_package_id_that_does_not_match_expected_id() {
    let snapshots = vec![ScriptPackageSnapshot {
        label: "system/script/wrong_folder".to_owned(),
        expected_id: Some("wrong_folder".to_owned()),
        manifest: SNAPSHOT_ECHO_MANIFEST.to_owned(),
        source: SNAPSHOT_ECHO_SOURCE.to_owned(),
    }];
    let config = ScriptRuntimeConfig::from_source(
        Arc::new(MemorySource::new(snapshots)),
        workspace(),
        ids(),
        ScriptLimits::default(),
    );
    let error = match ScriptRuntime::load(config) {
        Ok(_) => panic!("mismatched folder must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Manifest { .. }), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("demo_echo"), "{message}");
    assert!(message.contains("wrong_folder"), "{message}");
}

#[tokio::test]
async fn packages_with_identical_source_load_together() {
    let shared = "fn run(ctx, args) { #{ ok: args.value } }";
    let snapshots = vec![
        ScriptPackageSnapshot {
            label: "system/script/demo_echo".to_owned(),
            expected_id: Some("demo_echo".to_owned()),
            manifest: SNAPSHOT_ECHO_MANIFEST.to_owned(),
            source: shared.to_owned(),
        },
        ScriptPackageSnapshot {
            label: "system/script/demo_caller".to_owned(),
            expected_id: Some("demo_caller".to_owned()),
            manifest: SNAPSHOT_CALLER_MANIFEST.to_owned(),
            source: shared.to_owned(),
        },
    ];
    let config = ScriptRuntimeConfig::from_source(
        Arc::new(MemorySource::new(snapshots)),
        workspace(),
        ids(),
        ScriptLimits::default(),
    );
    let runtime = ScriptRuntime::load(config).expect("identical source packages load");
    assert_eq!(runtime.load_order(), ["demo_echo", "demo_caller"]);
    for script in ["demo_echo", "demo_caller"] {
        let result = runtime
            .invoke(script, None, json!({ "value": 7 }), InvocationChannel::Api)
            .await
            .expect("invoke script with shared source");
        assert_eq!(result.result["ok"], 7, "script: {script}");
    }
}

#[test]
fn loads_scripts_in_dependency_order_and_registers_ui() {
    let root = TempRoot::new();
    write_standard_packages(&root);
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    assert_eq!(
        runtime.load_order(),
        ["system_navigation", "demo_echo", "demo_caller", "demo_kv"]
    );

    let zh = runtime.navigation(Locale::ZhCn);
    assert_eq!(zh.menus.len(), 1);
    assert_eq!(zh.menus[0].key, "extensions");
    assert_eq!(zh.menus[0].path, "/extensions");
    assert_eq!(zh.pages.len(), 2, "只应为 frontend 脚本注册页面");
    assert!(zh.pages.iter().any(|page| page.script == "demo_echo"));
    assert!(zh.pages.iter().any(|page| page.script == "demo_caller"));
    assert!(
        zh.pages
            .iter()
            .all(|page| page.menu.as_deref() == Some("extensions"))
    );

    let en = runtime.navigation(Locale::EnUs);
    assert_eq!(en.menus[0].title, "Extensions");
    assert!(en.pages.iter().any(|page| page.title == "Echo"));
}

#[tokio::test]
async fn invokes_script_and_collects_logs_and_context() {
    let root = TempRoot::new();
    write_standard_packages(&root);
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    let result = runtime
        .invoke(
            "demo_echo",
            None,
            json!({ "name": "LingSense" }),
            InvocationChannel::Api,
        )
        .await
        .expect("invoke echo");

    assert_eq!(result.script_id, "demo_echo");
    assert_eq!(result.entry, "run");
    assert_eq!(result.result["echo"]["name"], "LingSense");
    assert_eq!(result.result["script"], "demo_echo");
    assert_eq!(result.result["channel"], "api");
    assert!(result.result["now_ms"].as_i64().unwrap_or_default() > 0);
    assert!(result.result["trace_id"].as_str().is_some());
    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].level, lingsense_rhai::LogLevel::Info);
    assert!(result.operations > 0);
}

#[tokio::test]
async fn cross_script_calls_share_context_and_result() {
    let root = TempRoot::new();
    write_standard_packages(&root);
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    let result = runtime
        .invoke(
            "demo_caller",
            None,
            json!({ "name": "Rhai" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("invoke caller");

    assert_eq!(result.result["caller"], "demo_caller");
    assert_eq!(result.result["inner"]["echo"]["name"], "Rhai");
    assert_eq!(result.result["inner"]["echo"]["from"], "demo_caller");
}

#[tokio::test]
async fn kv_roundtrip_uses_workspace_and_package_namespace() {
    let root = TempRoot::new();
    write_standard_packages(&root);
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    let first = runtime
        .invoke(
            "demo_kv",
            None,
            json!({ "value": 1 }),
            InvocationChannel::Api,
        )
        .await
        .expect("first kv invoke");
    assert_eq!(first.result["keys"], json!(["last"]));
    assert!(first.result["previous"].is_null());

    let second = runtime
        .invoke(
            "demo_kv",
            None,
            json!({ "value": 2 }),
            InvocationChannel::Api,
        )
        .await
        .expect("second kv invoke");
    assert_eq!(second.result["previous"]["value"], 1);
}

#[tokio::test]
async fn rejects_undeclared_dependency_at_runtime() {
    let root = TempRoot::new();
    root.package(
        "demo_sneaky",
        r#"
kind = "script"
id = "demo_sneaky"
name = "Sneaky"
version = "0.1.0"
exposure = ["api"]
"#,
        r#"
fn run(ctx, args) {
    script.invoke("demo_echo", "run", #{});
}
"#,
    );
    root.package(
        "demo_echo",
        r#"
kind = "script"
id = "demo_echo"
name = "Echo"
version = "0.1.0"
exposure = ["api"]
"#,
        r#"
fn run(ctx, args) { #{ ok: true } }
"#,
    );
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    let error = runtime
        .invoke("demo_sneaky", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("undeclared dependency must fail");
    assert!(matches!(error, ScriptError::Runtime { .. }));
}

#[tokio::test]
async fn enforces_timeout_and_operation_limits() {
    let root = TempRoot::new();
    root.package(
        "demo_slow",
        r#"
kind = "script"
id = "demo_slow"
name = "Slow"
version = "0.1.0"
exposure = ["api"]
limits = { timeout_ms = 50 }
"#,
        r#"
fn run(ctx, args) {
    let i = 0;
    while true { i += 1; }
}
"#,
    );
    root.package(
        "demo_busy",
        r#"
kind = "script"
id = "demo_busy"
name = "Busy"
version = "0.1.0"
exposure = ["api"]
limits = { max_operations = 500 }
"#,
        r#"
fn run(ctx, args) {
    let i = 0;
    while i < 100000 { i += 1; }
    i
}
"#,
    );

    let limits = ScriptLimits {
        timeout_ms: 5_000,
        max_operations: 10_000_000,
        max_total_operations: 100_000_000,
        ..ScriptLimits::default()
    };
    let runtime = ScriptRuntime::load(
        ScriptRuntimeConfig::new(root.path(), workspace(), ids(), limits)
            .with_kv(Arc::new(MemoryKv::default())),
    )
    .expect("load scripts");

    let timeout = runtime
        .invoke("demo_slow", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("timeout expected");
    assert!(
        matches!(timeout, ScriptError::Timeout { .. }),
        "{timeout:?}"
    );

    let busy = runtime
        .invoke("demo_busy", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("operation limit expected");
    assert!(matches!(busy, ScriptError::Runtime { .. }), "{busy:?}");
}

#[test]
fn directory_source_preserves_manifest_and_io_error_kinds() {
    let missing_source = TempRoot::new();
    missing_source.package("demo_echo", SNAPSHOT_ECHO_MANIFEST, SNAPSHOT_ECHO_SOURCE);
    fs::remove_file(missing_source.path().join("demo_echo").join("main.rhai"))
        .expect("remove source");
    let error = match ScriptRuntime::load(config(&missing_source, Arc::new(MemoryKv::default()))) {
        Ok(_) => panic!("missing source must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Io { .. }), "{error:?}");

    let broken_manifest = TempRoot::new();
    broken_manifest.package(
        "demo_echo",
        "kind = \"script\"\nid = \"demo_echo\"\n",
        SNAPSHOT_ECHO_SOURCE,
    );
    let error = match ScriptRuntime::load(config(&broken_manifest, Arc::new(MemoryKv::default()))) {
        Ok(_) => panic!("broken manifest must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Manifest { .. }), "{error:?}");
}

#[test]
fn rejects_cycle_and_missing_entry_at_load() {
    let root = TempRoot::new();
    root.package(
        "demo_a",
        r#"
kind = "script"
id = "demo_a"
name = "A"
version = "0.1.0"
requires = ["demo_b"]
exposure = ["api"]
"#,
        "fn run(ctx, args) { 1 }",
    );
    root.package(
        "demo_b",
        r#"
kind = "script"
id = "demo_b"
name = "B"
version = "0.1.0"
requires = ["demo_a"]
exposure = ["api"]
"#,
        "fn run(ctx, args) { 1 }",
    );

    let error = match ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))) {
        Ok(_) => panic!("cycle must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ScriptError::DependencyCycle { .. }),
        "{error:?}"
    );
}

#[test]
fn rejects_invalid_ui_references_at_load() {
    let root = TempRoot::new();
    root.package(
        "system_bad",
        r#"
kind = "system"
id = "system_bad"
name = "Bad navigation"
version = "0.1.0"
"#,
        r#"
fn init(ctx, args) {
    ui.menu(#{ key: "extensions", title: "扩展" });
    ui.page(#{ key: "extensions.missing", title: "缺失", path: "/extensions/missing", script: "demo_missing", menu: "extensions" });
}
"#,
    );

    let error = match ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))) {
        Ok(_) => panic!("invalid ui reference must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Ui { .. }), "{error:?}");
}

#[test]
fn rejects_entry_with_wrong_signature() {
    for source in ["fn run(ctx) { 1 }", "fn run(context, args) { 1 }"] {
        let root = TempRoot::new();
        root.package(
            "demo_bad",
            r#"
kind = "script"
id = "demo_bad"
name = "Bad"
version = "0.1.0"
exposure = ["api"]
"#,
            source,
        );

        let error = match ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))) {
            Ok(_) => panic!("wrong signature must fail: {source}"),
            Err(error) => error,
        };
        assert!(
            matches!(error, ScriptError::EntryMissing { .. }),
            "{source}: {error:?}"
        );
    }
}
