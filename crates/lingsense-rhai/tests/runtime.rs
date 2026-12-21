//! 脚本运行时集成测试：加载顺序、系统脚本注册、跨脚本调用、KV 与限额。

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lingsense_core::i18n::Locale;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::kv::KvStore;
use lingsense_core::script_db::{ScriptDb, ScriptScopeTarget};
use lingsense_core::script_source::{
    ScriptPackageSnapshot, ScriptPackageSource, ScriptPackageSourceError,
};
use lingsense_rhai::{
    InvocationChannel, ScriptCaller, ScriptDataScope, ScriptError, ScriptErrorKind, ScriptHost,
    ScriptLimits, ScriptRuntime, ScriptRuntimeConfig,
};
use serde_json::json;
use support::{MemoryDb, MemoryKv};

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

fn db_config(root: &TempRoot, memory: Arc<MemoryDb>) -> ScriptRuntimeConfig {
    let db: Arc<dyn ScriptDb> = memory;
    ScriptRuntimeConfig::new(root.path(), workspace(), ids(), ScriptLimits::default()).with_db(db)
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
            sql: None,
        },
        ScriptPackageSnapshot {
            label: "snapshot/demo_caller".to_owned(),
            expected_id: None,
            manifest: SNAPSHOT_CALLER_MANIFEST.to_owned(),
            source: SNAPSHOT_CALLER_SOURCE.to_owned(),
            sql: None,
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
        .invoke_with_caller(
            "demo_caller",
            None,
            args.clone(),
            InvocationChannel::Api,
            Some(test_caller()),
        )
        .await
        .expect("invoke directory runtime");
    let memory_result = from_memory
        .invoke_with_caller(
            "demo_caller",
            None,
            args,
            InvocationChannel::Api,
            Some(test_caller()),
        )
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
            sql: None,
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
        sql: None,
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
        sql: None,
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
            sql: None,
        },
        ScriptPackageSnapshot {
            label: "system/script/demo_caller".to_owned(),
            expected_id: Some("demo_caller".to_owned()),
            manifest: SNAPSHOT_CALLER_MANIFEST.to_owned(),
            source: shared.to_owned(),
            sql: None,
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

#[test]
fn exposes_loaded_package_content_for_publishing() {
    let root = TempRoot::new();
    let manifest = r#"
kind = "script"
id = "plain_pkg"
name = "普通脚本"
version = "0.1.0"
"#;
    let source = "fn run(ctx, args) { #{ version: 1 } }";
    root.package("plain_pkg", manifest, source);

    let custom_dir = root.path().join("custom_pkg");
    fs::create_dir_all(&custom_dir).expect("create custom package dir");
    let custom_manifest = r#"
kind = "script"
id = "custom_pkg"
name = "自定义文件"
version = "1.2.3"
file = "entry.rhai"
"#;
    let custom_source = "fn run(ctx, args) { #{ version: 2 } }";
    fs::write(custom_dir.join("manifest.toml"), custom_manifest).expect("write manifest");
    fs::write(custom_dir.join("entry.rhai"), custom_source).expect("write script");

    let runtime = ScriptRuntime::load(ScriptRuntimeConfig::new(
        root.path(),
        workspace(),
        ids(),
        ScriptLimits::default(),
    ))
    .expect("load scripts");

    let plain = runtime.package("plain_pkg").expect("package should exist");
    assert_eq!(plain.manifest, manifest);
    assert_eq!(plain.source_file, "main.rhai");
    assert_eq!(plain.source, source);
    assert!(plain.sql_file.is_none());
    assert!(plain.sql.is_none());

    let custom = runtime.package("custom_pkg").expect("package should exist");
    assert_eq!(custom.manifest, custom_manifest);
    assert_eq!(custom.source_file, "entry.rhai");
    assert_eq!(custom.source, custom_source);

    assert!(runtime.package("missing_pkg").is_none());
}

#[test]
fn loads_declared_sql_file_from_directory_package() {
    let root = TempRoot::new();
    let manifest = r#"
kind = "script"
id = "demo_sql"
name = "带 SQL"
version = "0.1.0"
sql = "schema.sql"
"#;
    let sql = "CREATE TABLE IF NOT EXISTS demo_item (id bigint PRIMARY KEY);\n";
    root.package("demo_sql", manifest, "fn run(ctx, args) { #{ ok: true } }");
    fs::write(root.path().join("demo_sql").join("schema.sql"), sql).expect("write sql");

    let memory = Arc::new(MemoryDb::default());
    let db: Arc<dyn ScriptDb> = memory.clone();
    let runtime = ScriptRuntime::load(
        ScriptRuntimeConfig::new(root.path(), workspace(), ids(), ScriptLimits::default())
            .with_db(db),
    )
    .expect("load package with sql");

    let package = runtime.package("demo_sql").expect("package should exist");
    assert_eq!(package.sql_file.as_deref(), Some("schema.sql"));
    assert_eq!(package.sql.as_deref(), Some(sql));
    let applied = memory.applied();
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0].len(), 1);
    assert_eq!(applied[0][0].script_id, "demo_sql");
    assert_eq!(applied[0][0].sql, sql);
}

const SQL_ECHO_MANIFEST: &str = r#"
kind = "script"
id = "demo_echo"
name = "回显"
version = "0.1.0"
load_order = 10
exposure = ["api"]
sql = "schema.sql"
"#;

const SQL_CALLER_MANIFEST: &str = r#"
kind = "script"
id = "demo_caller"
name = "调用方"
version = "0.1.0"
load_order = 0
requires = ["demo_echo"]
exposure = ["api"]
sql = "schema.sql"
"#;

fn sql_snapshots(echo_sql: Option<&str>, caller_sql: Option<&str>) -> Vec<ScriptPackageSnapshot> {
    vec![
        ScriptPackageSnapshot {
            label: "memory/demo_echo".to_owned(),
            expected_id: None,
            manifest: SQL_ECHO_MANIFEST.to_owned(),
            source: SNAPSHOT_ECHO_SOURCE.to_owned(),
            sql: echo_sql.map(str::to_owned),
        },
        ScriptPackageSnapshot {
            label: "memory/demo_caller".to_owned(),
            expected_id: None,
            manifest: SQL_CALLER_MANIFEST.to_owned(),
            source: SNAPSHOT_CALLER_SOURCE.to_owned(),
            sql: caller_sql.map(str::to_owned),
        },
    ]
}

#[test]
fn executes_sql_batches_in_load_order_during_load() {
    let memory = Arc::new(MemoryDb::default());
    let db: Arc<dyn ScriptDb> = memory.clone();
    let config = ScriptRuntimeConfig::from_source(
        Arc::new(MemorySource::new(sql_snapshots(
            Some("CREATE TABLE IF NOT EXISTS echo_item (id bigint);"),
            Some("CREATE TABLE IF NOT EXISTS caller_item (id bigint);"),
        ))),
        workspace(),
        ids(),
        ScriptLimits::default(),
    )
    .with_db(db);
    let runtime = ScriptRuntime::load(config).expect("load with sql");
    assert_eq!(runtime.load_order(), ["demo_echo", "demo_caller"]);
    let applied = memory.applied();
    assert_eq!(applied.len(), 1);
    let batch_ids: Vec<&str> = applied[0]
        .iter()
        .map(|batch| batch.script_id.as_str())
        .collect();
    assert_eq!(batch_ids, ["demo_echo", "demo_caller"]);
    assert_eq!(
        applied[0][0].sql,
        "CREATE TABLE IF NOT EXISTS echo_item (id bigint);"
    );
    assert_eq!(
        applied[0][1].sql,
        "CREATE TABLE IF NOT EXISTS caller_item (id bigint);"
    );
}

#[test]
fn fails_when_snapshot_lacks_declared_sql_content() {
    let memory = Arc::new(MemoryDb::default());
    let db: Arc<dyn ScriptDb> = memory.clone();
    let config = ScriptRuntimeConfig::from_source(
        Arc::new(MemorySource::new(sql_snapshots(None, Some("SELECT 1;")))),
        workspace(),
        ids(),
        ScriptLimits::default(),
    )
    .with_db(db);
    let error = match ScriptRuntime::load(config) {
        Ok(_) => panic!("missing snapshot sql must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Sql { .. }), "{error:?}");
    assert_eq!(error.kind(), ScriptErrorKind::Sql);
    let message = error.to_string();
    assert!(message.contains("demo_echo"), "{message}");
    assert!(message.contains("schema.sql"), "{message}");
    assert!(memory.applied().is_empty(), "不得执行不完整批次");
}

#[test]
fn fails_when_sql_declared_without_database() {
    let config = ScriptRuntimeConfig::from_source(
        Arc::new(MemorySource::new(sql_snapshots(
            Some("SELECT 1;"),
            Some("SELECT 1;"),
        ))),
        workspace(),
        ids(),
        ScriptLimits::default(),
    );
    let error = match ScriptRuntime::load(config) {
        Ok(_) => panic!("missing database must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Sql { .. }), "{error:?}");
    assert!(
        error.to_string().contains("requires a configured database"),
        "{error}"
    );
}

#[tokio::test]
async fn reload_sql_failure_reports_sql_error_and_keeps_old_runtime() {
    let source = Arc::new(MemorySource::new(sql_snapshots(
        Some("CREATE TABLE IF NOT EXISTS echo_item (id bigint);"),
        Some("CREATE TABLE IF NOT EXISTS caller_item (id bigint);"),
    )));
    let memory = Arc::new(MemoryDb::default());
    let db: Arc<dyn ScriptDb> = memory.clone();
    let config = ScriptRuntimeConfig::from_source(
        source.clone(),
        workspace(),
        ids(),
        ScriptLimits::default(),
    )
    .with_db(db);
    let runtime = ScriptRuntime::load(config.clone()).expect("initial load");
    let host = ScriptHost::new(config, runtime);
    let initial = host
        .current()
        .invoke("demo_echo", None, json!({}), InvocationChannel::Api)
        .await
        .expect("invoke initial runtime");
    assert_eq!(initial.result["script"], "demo_echo");

    memory.set_failure(Some("script `demo_echo` sql failed: syntax error"));
    source.replace(sql_snapshots(
        Some("CREATE TABLE broken ("),
        Some("CREATE TABLE broken ("),
    ));
    let error = match host.reload().await {
        Ok(_) => panic!("sql failure must fail reload"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Sql { .. }), "{error:?}");
    assert_eq!(error.kind(), ScriptErrorKind::Sql);
    assert!(error.to_string().contains("syntax error"), "{error}");

    let retained = host
        .current()
        .invoke("demo_echo", None, json!({}), InvocationChannel::Api)
        .await
        .expect("old runtime must be retained");
    assert_eq!(retained.result["script"], "demo_echo");
}

#[test]
fn fails_when_declared_sql_file_is_missing_from_directory_package() {
    let root = TempRoot::new();
    let manifest = r#"
kind = "script"
id = "demo_sql"
name = "带 SQL"
version = "0.1.0"
sql = "schema.sql"
"#;
    root.package("demo_sql", manifest, "fn run(ctx, args) { #{ ok: true } }");

    let error = match ScriptRuntime::load(ScriptRuntimeConfig::new(
        root.path(),
        workspace(),
        ids(),
        ScriptLimits::default(),
    )) {
        Ok(_) => panic!("missing sql file must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, ScriptError::Io { .. }), "{error:?}");
    assert!(error.to_string().contains("schema.sql"), "{error}");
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
        .invoke_with_caller(
            "demo_caller",
            None,
            json!({ "name": "Rhai" }),
            InvocationChannel::Frontend,
            Some(test_caller()),
        )
        .await
        .expect("invoke caller");

    assert_eq!(result.result["caller"], "demo_caller");
    assert_eq!(result.result["inner"]["echo"]["name"], "Rhai");
    assert_eq!(result.result["inner"]["echo"]["from"], "demo_caller");
}

#[tokio::test]
async fn nested_script_calls_stay_within_caller_role_permissions() {
    let root = TempRoot::new();
    root.package(
        "demo_guarded",
        r#"
kind = "script"
id = "demo_guarded"
name = "被调脚本"
version = "0.1.0"
entries = ["run", "approve"]
exposure = ["api"]

[entry_permissions]
approve = { code = "demo_guarded_approve", name = "审批" }
"#,
        r#"
fn run(ctx, args) {
    #{ entry: "run" }
}

fn approve(ctx, args) {
    #{ entry: "approve" }
}
"#,
    );
    root.package(
        "demo_bridge",
        r#"
kind = "script"
id = "demo_bridge"
name = "桥接脚本"
version = "0.1.0"
exposure = ["api"]
requires = ["demo_guarded"]
"#,
        r#"
fn run(ctx, args) {
    script.invoke("demo_guarded", args.entry, #{})
}
"#,
    );
    root.package(
        "demo_top",
        r#"
kind = "script"
id = "demo_top"
name = "入口脚本"
version = "0.1.0"
exposure = ["api"]
requires = ["demo_bridge"]
"#,
        r#"
fn run(ctx, args) {
    script.invoke("demo_bridge", "run", #{ entry: args.entry })
}
"#,
    );
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    let error = runtime
        .invoke_with_caller(
            "demo_bridge",
            None,
            json!({ "entry": "run" }),
            InvocationChannel::Api,
            Some(caller_with_permissions(&["demo_bridge"])),
        )
        .await
        .expect_err("missing target tool code must be denied");
    assert!(
        error
            .to_string()
            .contains("missing permission `demo_guarded`"),
        "{error}"
    );

    let error = runtime
        .invoke_with_caller(
            "demo_bridge",
            None,
            json!({ "entry": "approve" }),
            InvocationChannel::Api,
            Some(caller_with_permissions(&["demo_bridge", "demo_guarded"])),
        )
        .await
        .expect_err("missing entry permission must be denied");
    assert!(
        error
            .to_string()
            .contains("missing permission `demo_guarded_approve`"),
        "{error}"
    );

    let error = runtime
        .invoke_with_caller(
            "demo_top",
            None,
            json!({ "entry": "run" }),
            InvocationChannel::Api,
            Some(caller_with_permissions(&["demo_top", "demo_bridge"])),
        )
        .await
        .expect_err("multi-hop call must be denied");
    assert!(
        error
            .to_string()
            .contains("missing permission `demo_guarded`"),
        "{error}"
    );

    let error = runtime
        .invoke(
            "demo_bridge",
            None,
            json!({ "entry": "run" }),
            InvocationChannel::Api,
        )
        .await
        .expect_err("anonymous nested call must be denied");
    assert!(
        error
            .to_string()
            .contains("requires an authenticated caller"),
        "{error}"
    );

    let result = runtime
        .invoke_with_caller(
            "demo_bridge",
            None,
            json!({ "entry": "run" }),
            InvocationChannel::Api,
            Some(caller_with_permissions(&["demo_bridge", "demo_guarded"])),
        )
        .await
        .expect("target tool code grants plain entry");
    assert_eq!(result.result["entry"], "run");

    let result = runtime
        .invoke_with_caller(
            "demo_bridge",
            None,
            json!({ "entry": "approve" }),
            InvocationChannel::Api,
            Some(caller_with_permissions(&[
                "demo_bridge",
                "demo_guarded",
                "demo_guarded_approve",
            ])),
        )
        .await
        .expect("entry permission grants guarded entry");
    assert_eq!(result.result["entry"], "approve");

    let result = runtime
        .invoke_with_caller(
            "demo_top",
            None,
            json!({ "entry": "run" }),
            InvocationChannel::Api,
            Some(caller_with_permissions(&[
                "demo_top",
                "demo_bridge",
                "demo_guarded",
            ])),
        )
        .await
        .expect("multi-hop with all tool codes succeeds");
    assert_eq!(result.result["entry"], "run");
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
async fn db_host_api_queries_and_executes_with_positional_params() {
    let root = TempRoot::new();
    root.package(
        "demo_db",
        r#"
kind = "script"
id = "demo_db"
name = "数据库脚本"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    let rows = db.query("select id from demo_item where id = $1", [args.id, "label", true, 1.5, #{ nested: 1 }]);
    let affected = db.exec("update demo_item set name = $1 where id = $2", ["new", 7]);
    let plain_rows = db.query("select 1");
    let plain_affected = db.exec("delete from demo_item");
    #{ rows: rows, affected: affected, plain_rows: plain_rows, plain_affected: plain_affected }
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");

    let result = runtime
        .invoke("demo_db", None, json!({ "id": 5 }), InvocationChannel::Api)
        .await
        .expect("invoke db script");
    assert_eq!(
        result.result["rows"][0]["params"],
        json!([5, "label", true, 1.5, { "nested": 1 }])
    );
    assert_eq!(result.result["affected"], json!(3));
    assert_eq!(result.result["plain_rows"][0]["params"], json!([]));
    assert_eq!(result.result["plain_affected"], json!(3));

    let queries = memory.queries();
    assert_eq!(queries[0].0, "select id from demo_item where id = $1");
    assert_eq!(queries[1], ("select 1".to_owned(), Vec::new()));
    let execs = memory.execs();
    assert_eq!(execs[0].0, "update demo_item set name = $1 where id = $2");
    assert_eq!(execs[0].1, vec![json!("new"), json!(7)]);
    assert_eq!(execs[1], ("delete from demo_item".to_owned(), Vec::new()));
}

#[tokio::test]
async fn db_host_api_requires_declared_permission() {
    let root = TempRoot::new();
    root.package(
        "demo_no_db",
        r#"
kind = "script"
id = "demo_no_db"
name = "无权限"
version = "0.1.0"
exposure = ["api"]
"#,
        r#"
fn run(ctx, args) {
    db.query("select 1");
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");

    let error = runtime
        .invoke("demo_no_db", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("undeclared db permission must fail");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    assert!(
        error
            .to_string()
            .contains("did not declare the `db` permission"),
        "{error}"
    );
    assert!(memory.queries().is_empty());
}

fn test_caller() -> ScriptCaller {
    ScriptCaller {
        user_id: Some(SnowflakeId::from_raw(7)),
        dept_id: Some(SnowflakeId::from_raw(9)),
        data_scope: ScriptDataScope::new(
            false,
            vec![SnowflakeId::from_raw(9), SnowflakeId::from_raw(11)],
            Some(SnowflakeId::from_raw(7)),
        ),
        permissions: vec!["*".to_owned()],
    }
}

fn caller_with_permissions(permissions: &[&str]) -> ScriptCaller {
    ScriptCaller {
        user_id: Some(SnowflakeId::from_raw(7)),
        dept_id: Some(SnowflakeId::from_raw(9)),
        data_scope: ScriptDataScope::new(
            false,
            vec![SnowflakeId::from_raw(9), SnowflakeId::from_raw(11)],
            Some(SnowflakeId::from_raw(7)),
        ),
        permissions: permissions.iter().map(|code| (*code).to_owned()).collect(),
    }
}

fn unrestricted_caller() -> ScriptCaller {
    ScriptCaller {
        user_id: Some(SnowflakeId::from_raw(7)),
        dept_id: Some(SnowflakeId::from_raw(9)),
        data_scope: ScriptDataScope::new(true, Vec::new(), None),
        permissions: vec!["*".to_owned()],
    }
}

#[tokio::test]
async fn db_query_and_exec_apply_default_scope_for_restricted_caller() {
    let root = TempRoot::new();
    root.package(
        "demo_db_scoped_default",
        r#"
kind = "script"
id = "demo_db_scoped_default"
name = "默认范围"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    let rows = db.query("select id from asset_item where status = $1", ["active"]);
    let affected = db.exec("update asset_item set name = $1 where id = $2", ["new", 7]);
    let plain_affected = db.exec("delete from asset_item where id = 9");
    #{ rows: rows, affected: affected, plain_affected: plain_affected }
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
    let caller = test_caller();

    let result = runtime
        .invoke_with_caller(
            "demo_db_scoped_default",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("invoke db script");
    assert_eq!(result.result["rows"][0]["params"], json!(["active"]));
    assert_eq!(result.result["affected"], json!(3));
    assert_eq!(result.result["plain_affected"], json!(3));
    assert!(memory.queries().is_empty(), "受限范围下不得走裸查询");
    assert!(memory.execs().is_empty(), "受限范围下不得走裸写入");

    let default_target = ScriptScopeTarget {
        dept: "created_dept_id".to_owned(),
        owner: "created_by".to_owned(),
    };
    let queries = memory.scoped_queries();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].0, "select id from asset_item where status = $1");
    assert_eq!(queries[0].1, vec![json!("active")]);
    assert_eq!(queries[0].2, default_target);
    assert_eq!(queries[0].3, caller.data_scope);

    let execs = memory.scoped_execs();
    assert_eq!(execs.len(), 2);
    assert_eq!(execs[0].0, "update asset_item set name = $1 where id = $2");
    assert_eq!(execs[0].1, vec![json!("new"), json!(7)]);
    assert_eq!(execs[0].2, default_target);
    assert_eq!(execs[0].3, caller.data_scope);
    assert_eq!(execs[1].0, "delete from asset_item where id = 9");
    assert_eq!(execs[1].1, Vec::<serde_json::Value>::new());
    assert_eq!(execs[1].2, default_target);
    assert_eq!(execs[1].3, caller.data_scope);
}

#[tokio::test]
async fn db_query_and_exec_skip_scope_for_unrestricted_caller_and_system() {
    let root = TempRoot::new();
    root.package(
        "demo_db_all",
        r#"
kind = "script"
id = "demo_db_all"
name = "全量范围"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    let rows = db.query("select 1");
    let affected = db.exec("delete from asset_item");
    #{ rows: rows, affected: affected }
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
    runtime
        .invoke_with_caller(
            "demo_db_all",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(unrestricted_caller()),
        )
        .await
        .expect("invoke with unrestricted caller");
    assert!(memory.scoped_queries().is_empty());
    assert!(memory.scoped_execs().is_empty());
    assert_eq!(memory.queries().len(), 1);
    assert_eq!(memory.execs().len(), 1);

    let system_memory = Arc::new(MemoryDb::default());
    let system_runtime =
        ScriptRuntime::load(db_config(&root, Arc::clone(&system_memory))).expect("load scripts");
    system_runtime
        .invoke("demo_db_all", None, json!({}), InvocationChannel::Api)
        .await
        .expect("system invoke has no data scope");
    assert!(system_memory.scoped_queries().is_empty());
    assert!(system_memory.scoped_execs().is_empty());
    assert_eq!(system_memory.queries().len(), 1);
    assert_eq!(system_memory.execs().len(), 1);
}

#[tokio::test]
async fn db_query_and_exec_reject_unscoped_sql_shapes_for_restricted_caller() {
    let root = TempRoot::new();
    root.package(
        "demo_db_unsafe",
        r#"
kind = "script"
id = "demo_db_unsafe"
name = "非法 SQL"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    if args.kind == "query_comment" {
        db.query("select * from asset_item where true --");
    } else if args.kind == "query_semicolon" {
        db.query("select * from asset_item where true; delete from asset_item");
    } else if args.kind == "exec_comment" {
        db.exec("delete from asset_item where true /*");
    } else {
        db.exec_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "delete from asset_item where id = $1", [5]);
    }
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
    for (kind, expected) in [
        ("query_comment", "must not contain SQL comments"),
        ("query_semicolon", "single statement"),
        ("exec_comment", "must not contain SQL comments"),
    ] {
        let error = match runtime
            .invoke_with_caller(
                "demo_db_unsafe",
                None,
                json!({ "kind": kind }),
                InvocationChannel::Api,
                Some(test_caller()),
            )
            .await
        {
            Ok(_) => panic!("{kind} must be rejected"),
            Err(error) => error,
        };
        assert!(error.to_string().contains(expected), "{kind}: {error}");
    }
    assert!(memory.queries().is_empty());
    assert!(memory.execs().is_empty());
    assert!(memory.scoped_queries().is_empty());
    assert!(memory.scoped_execs().is_empty());

    let affected = runtime
        .invoke_with_caller(
            "demo_db_unsafe",
            None,
            json!({ "kind": "scoped" }),
            InvocationChannel::Api,
            Some(test_caller()),
        )
        .await
        .expect("exec_scoped works");
    assert_eq!(affected.result, json!(3));
    let execs = memory.scoped_execs();
    assert_eq!(execs.len(), 1);
    assert_eq!(execs[0].0, "delete from asset_item where id = $1");
    assert_eq!(execs[0].1, vec![json!(5)]);
    assert_eq!(
        execs[0].2,
        ScriptScopeTarget {
            dept: "created_dept_id".to_owned(),
            owner: "created_by".to_owned(),
        }
    );
    assert_eq!(execs[0].3, test_caller().data_scope);

    let error = runtime
        .invoke(
            "demo_db_unsafe",
            None,
            json!({ "kind": "scoped" }),
            InvocationChannel::Api,
        )
        .await
        .expect_err("exec_scoped requires caller scope");
    assert!(
        error.to_string().contains("requires the caller data scope"),
        "{error}"
    );
}

#[tokio::test]
async fn ctx_carries_caller_identity_and_data_scope() {
    let root = TempRoot::new();
    root.package(
        "demo_ctx",
        r#"
kind = "script"
id = "demo_ctx"
name = "上下文"
version = "0.1.0"
exposure = ["api"]
"#,
        r#"
fn run(ctx, args) {
    #{ user: ctx.user }
}
"#,
    );
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");

    let result = runtime
        .invoke_with_caller(
            "demo_ctx",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(test_caller()),
        )
        .await
        .expect("invoke with caller");
    assert_eq!(
        result.result["user"],
        json!({
            "id": "7",
            "dept_id": "9",
            "data_scope": {
                "all": false,
                "dept_ids": ["9", "11"],
                "self_id": "7",
            }
        })
    );

    let anonymous = runtime
        .invoke("demo_ctx", None, json!({}), InvocationChannel::Api)
        .await
        .expect("invoke without caller");
    assert!(anonymous.result["user"].is_null());
}

#[tokio::test]
async fn db_query_scoped_uses_target_and_host_generated_scope() {
    let root = TempRoot::new();
    root.package(
        "demo_scoped",
        r#"
kind = "script"
id = "demo_scoped"
name = "范围查询"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    let rows = db.query_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "select * from asset_item where status = $1", ["active"]);
    let plain = db.query_scoped(#{ dept: "a.created_dept_id", owner: "a.created_by" }, "select * from asset_item a where true");
    #{ rows: rows, plain: plain }
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
    let caller = test_caller();

    let result = runtime
        .invoke_with_caller(
            "demo_scoped",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("invoke scoped script");
    assert_eq!(result.result["rows"][0]["params"], json!(["active"]));

    let calls = memory.scoped_queries();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, "select * from asset_item where status = $1");
    assert_eq!(calls[0].1, vec![json!("active")]);
    assert_eq!(
        calls[0].2,
        ScriptScopeTarget {
            dept: "created_dept_id".to_owned(),
            owner: "created_by".to_owned(),
        }
    );
    assert_eq!(calls[0].3, caller.data_scope);
    assert_eq!(calls[1].0, "select * from asset_item a where true");
    assert_eq!(calls[1].1, Vec::<serde_json::Value>::new());
    assert_eq!(
        calls[1].2,
        ScriptScopeTarget {
            dept: "a.created_dept_id".to_owned(),
            owner: "a.created_by".to_owned(),
        }
    );
    assert_eq!(calls[1].3, caller.data_scope);
}

#[tokio::test]
async fn db_query_scoped_rejects_missing_scope_permission_and_invalid_inputs() {
    let root = TempRoot::new();
    root.package(
        "demo_scoped_guard",
        r#"
kind = "script"
id = "demo_scoped_guard"
name = "范围查询校验"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    db.query_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "select * from asset_item where true");
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
    let error = runtime
        .invoke("demo_scoped_guard", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("missing caller scope must fail");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    assert!(
        error.to_string().contains("requires the caller data scope"),
        "{error}"
    );
    assert!(memory.scoped_queries().is_empty());

    let no_permission = TempRoot::new();
    no_permission.package(
        "demo_scoped_denied",
        r#"
kind = "script"
id = "demo_scoped_denied"
name = "无权限"
version = "0.1.0"
exposure = ["api"]
"#,
        r#"
fn run(ctx, args) {
    db.query_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "select * from asset_item where true");
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime =
        ScriptRuntime::load(db_config(&no_permission, Arc::clone(&memory))).expect("load scripts");
    let error = runtime
        .invoke_with_caller(
            "demo_scoped_denied",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(test_caller()),
        )
        .await
        .expect_err("undeclared db permission must fail");
    assert!(
        error
            .to_string()
            .contains("did not declare the `db` permission"),
        "{error}"
    );
    assert!(memory.scoped_queries().is_empty());

    let cases = [
        (
            r#"db.query_scoped(#{ dept: "created_dept_id; drop table asset_item", owner: "created_by" }, "select * from asset_item where true")"#,
            "plain column name",
        ),
        (
            r#"db.query_scoped(#{ dept: "created_dept_id" }, "select * from asset_item where true")"#,
            "scope target",
        ),
        (
            r#"db.query_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "select * from asset_item where true --")"#,
            "must not contain SQL comments",
        ),
        (
            r#"db.query_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "select * from asset_item where true; delete from asset_item")"#,
            "single statement",
        ),
    ];
    for (index, (call, expected)) in cases.into_iter().enumerate() {
        let root = TempRoot::new();
        root.package(
            "demo_scoped_bad",
            r#"
kind = "script"
id = "demo_scoped_bad"
name = "范围查询非法输入"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
            &format!("fn run(ctx, args) {{\n    {call};\n}}\n"),
        );
        let memory = Arc::new(MemoryDb::default());
        let runtime =
            ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
        let error = match runtime
            .invoke_with_caller(
                "demo_scoped_bad",
                None,
                json!({}),
                InvocationChannel::Api,
                Some(test_caller()),
            )
            .await
        {
            Ok(_) => panic!("case {index} must fail"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains(expected),
            "case {index}: {error}"
        );
        assert!(memory.scoped_queries().is_empty(), "case {index}");
    }
}

#[tokio::test]
async fn cross_script_call_reuses_caller_data_scope() {
    let root = TempRoot::new();
    root.package(
        "demo_outer",
        r#"
kind = "script"
id = "demo_outer"
name = "外层"
version = "0.1.0"
exposure = ["api"]
requires = ["demo_inner"]
"#,
        r#"
fn run(ctx, args) {
    script.invoke("demo_inner", "run", #{})
}
"#,
    );
    root.package(
        "demo_inner",
        r#"
kind = "script"
id = "demo_inner"
name = "内层"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    let rows = db.query_scoped(#{ dept: "created_dept_id", owner: "created_by" }, "select * from asset_item where true");
    #{ rows: rows, user: ctx.user }
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime = ScriptRuntime::load(db_config(&root, Arc::clone(&memory))).expect("load scripts");
    let caller = test_caller();
    let result = runtime
        .invoke_with_caller(
            "demo_outer",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("invoke outer script");
    assert_eq!(result.result["user"]["id"], json!("7"));
    let calls = memory.scoped_queries();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].3, caller.data_scope);
}

#[tokio::test]
async fn db_host_api_reports_missing_database_and_invalid_params() {
    let root = TempRoot::new();
    root.package(
        "demo_db_missing",
        r#"
kind = "script"
id = "demo_db_missing"
name = "缺少数据库"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    db.query("select 1");
}
"#,
    );
    let runtime =
        ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default()))).expect("load scripts");
    let error = runtime
        .invoke("demo_db_missing", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("missing database must fail");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    assert!(
        error.to_string().contains("database is not configured"),
        "{error}"
    );

    let other = TempRoot::new();
    other.package(
        "demo_db_params",
        r#"
kind = "script"
id = "demo_db_params"
name = "参数错误"
version = "0.1.0"
exposure = ["api"]
permissions = { db = true }
"#,
        r#"
fn run(ctx, args) {
    db.query("select 1", #{ a: 1 });
}
"#,
    );
    let memory = Arc::new(MemoryDb::default());
    let runtime =
        ScriptRuntime::load(db_config(&other, Arc::clone(&memory))).expect("load scripts");
    let error = runtime
        .invoke("demo_db_params", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("non-array params must fail");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    assert!(
        error.to_string().contains("db params must be an array"),
        "{error}"
    );
    assert!(memory.queries().is_empty());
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

#[tokio::test]
async fn schedule_exposure_is_opt_in_and_channel_isolated() {
    let root = TempRoot::new();
    root.package(
        "demo_sched",
        r#"
kind = "script"
id = "demo_sched"
name = "排程脚本"
version = "0.1.0"
exposure = ["schedule"]
"#,
        r#"
fn run(ctx, args) {
    #{ channel: ctx.channel, args: args }
}
"#,
    );
    root.package(
        "demo_api_only",
        r#"
kind = "script"
id = "demo_api_only"
name = "仅接口"
version = "0.1.0"
exposure = ["api"]
"#,
        "fn run(ctx, args) { 1 }",
    );
    let runtime = ScriptRuntime::load(config(&root, Arc::new(MemoryKv::default())))
        .expect("load schedule package");

    let invoked = runtime
        .invoke_with_caller(
            "demo_sched",
            None,
            json!({ "tick": 1 }),
            InvocationChannel::Schedule,
            Some(test_caller()),
        )
        .await
        .expect("schedule channel invokes");
    assert_eq!(invoked.result["channel"], "schedule");
    assert_eq!(invoked.result["args"]["tick"], 1);

    let api_denied = runtime
        .invoke("demo_sched", None, json!({}), InvocationChannel::Api)
        .await
        .expect_err("api channel must be rejected");
    assert!(
        matches!(api_denied, ScriptError::NotExposed { .. }),
        "{api_denied:?}"
    );

    let schedule_denied = runtime
        .invoke(
            "demo_api_only",
            None,
            json!({}),
            InvocationChannel::Schedule,
        )
        .await
        .expect_err("scripts without schedule exposure must be rejected");
    assert!(
        matches!(schedule_denied, ScriptError::NotExposed { .. }),
        "{schedule_denied:?}"
    );
}
