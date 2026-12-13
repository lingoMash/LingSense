//! 仓库内置示例脚本的装载验证：确保 `scripts/` 始终可发布。

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use lingsense_core::i18n::Locale;
use lingsense_core::id::IdGenerator;
use lingsense_core::kv::KvStore;
use lingsense_rhai::{
    InputKind, InvocationChannel, PageView, ScriptLimits, ScriptRuntime, ScriptRuntimeConfig,
};
use serde_json::json;
use support::MemoryKv;

fn sample_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

fn load_samples() -> ScriptRuntime {
    load_samples_with_kv(Arc::new(MemoryKv::default()))
}

fn load_samples_with_kv(kv: Arc<dyn KvStore>) -> ScriptRuntime {
    let ids = IdGenerator::new(0).expect("valid node id");
    let workspace_id = ids.next_id();
    ScriptRuntime::load(
        ScriptRuntimeConfig::new(sample_root(), workspace_id, ids, ScriptLimits::default())
            .with_kv(kv),
    )
    .expect("sample scripts must load")
}

#[test]
fn samples_load_in_expected_order_and_register_pages() {
    let runtime = load_samples();
    assert_eq!(
        runtime.load_order(),
        [
            "system_navigation",
            "system_showcase",
            "demo_echo",
            "demo_form",
            "demo_caller",
            "demo_kv"
        ]
    );

    let navigation = runtime.navigation(Locale::ZhCn);
    assert_eq!(navigation.menus.len(), 2);
    assert!(
        navigation
            .menus
            .iter()
            .any(|menu| menu.key == "extensions" && menu.title == "扩展脚本")
    );
    assert!(
        navigation
            .menus
            .iter()
            .any(|menu| menu.key == "showcase" && menu.title == "互动示例")
    );
    assert_eq!(navigation.pages.len(), 8);
    assert!(
        navigation
            .pages
            .iter()
            .filter(|page| page.path.starts_with("/extensions/"))
            .all(|page| page.menu.as_deref() == Some("extensions"))
    );
    assert!(
        navigation
            .pages
            .iter()
            .any(|page| page.script == "demo_echo" && page.path == "/extensions/demo_echo")
    );

    let board = navigation
        .pages
        .iter()
        .find(|page| page.path == "/showcase/board")
        .expect("standalone board page must be registered");
    assert_eq!(board.script, "demo_form");
    assert_eq!(board.entry, "submit");
    assert_eq!(board.component.as_deref(), Some("showcase.board"));
    assert_eq!(board.view, PageView::Form);
    assert_eq!(board.inputs.len(), 5);

    let builder = navigation
        .pages
        .iter()
        .find(|page| page.path == "/showcase/builder")
        .expect("schema builder page must be registered");
    assert_eq!(builder.script, "demo_form");
    assert_eq!(builder.entry, "submit");
    assert_eq!(builder.view, PageView::Schema);
    let schema = builder
        .schema
        .as_ref()
        .expect("schema builder page must carry a schema");
    assert_eq!(schema["type"], "page");
    assert_eq!(schema["children"][0]["type"], "grid");
    assert_eq!(schema["children"][0]["props"]["columns"], 3);
    assert_eq!(
        schema["children"][1]["children"][0]["props"]["title"],
        "填写任务"
    );

    let submit = navigation
        .pages
        .iter()
        .find(|page| page.path == "/showcase/submit")
        .expect("showcase form page must be registered");
    assert_eq!(submit.script, "demo_form");
    assert_eq!(submit.entry, "submit");
    assert!(submit.component.is_none());
    assert_eq!(submit.menu.as_deref(), Some("showcase"));
    assert_eq!(submit.view, PageView::Form);
    let names: Vec<&str> = submit
        .inputs
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    assert_eq!(names, ["name", "message", "priority", "notify", "payload"]);
    assert_eq!(submit.inputs[2].kind, InputKind::Number);
    assert_eq!(submit.inputs[3].kind, InputKind::Boolean);
    assert_eq!(submit.inputs[4].kind, InputKind::Json);

    let stats = navigation
        .pages
        .iter()
        .find(|page| page.path == "/showcase/stats")
        .expect("showcase stats page must be registered");
    assert_eq!(stats.script, "demo_form");
    assert_eq!(stats.entry, "stats");
    assert_eq!(stats.view, PageView::Json);

    let english = runtime.navigation(Locale::EnUs);
    assert!(
        english
            .menus
            .iter()
            .any(|menu| menu.key == "extensions" && menu.title == "Extensions")
    );
    assert!(english.menus.iter().any(|menu| menu.title == "Showcase"));
    assert!(
        english
            .pages
            .iter()
            .any(|page| page.title == "Script caller")
    );
    assert!(english.pages.iter().any(|page| page.title == "Form submit"));
    let english_builder = english
        .pages
        .iter()
        .find(|page| page.path == "/showcase/builder")
        .expect("english schema builder page must exist");
    assert_eq!(
        english_builder
            .schema
            .as_ref()
            .expect("english schema must exist")["children"][1]["children"][0]["props"]["title"],
        "Task details"
    );
}

#[tokio::test]
async fn samples_invoke_and_call_each_other() {
    let runtime = load_samples();

    let echo = runtime
        .invoke(
            "demo_echo",
            None,
            json!({ "hello": "world" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("echo sample must run");
    assert_eq!(echo.result["echo"]["hello"], "world");
    assert_eq!(echo.result["channel"], "frontend");
    assert!(echo.result["platform"]["version"].as_str().is_some());

    let caller = runtime
        .invoke(
            "demo_caller",
            None,
            json!({ "name": "samples" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("caller sample must run");
    assert_eq!(caller.result["inner"]["echo"]["name"], "samples");
    assert_eq!(caller.result["inner"]["echo"]["from"], "demo_caller");
}

#[tokio::test]
async fn showcase_form_invokes_business_script_and_persists_stats() {
    let runtime = load_samples();

    let first = runtime
        .invoke(
            "demo_form",
            Some("submit"),
            json!({
                "name": "前端",
                "message": "你好",
                "priority": 2,
                "notify": true,
                "payload": { "source": "samples" }
            }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("form submit must run");

    assert_eq!(first.result["accepted"], json!(true));
    assert_eq!(first.result["channel"], "frontend");
    assert_eq!(first.result["receipt"]["name"], "前端");
    assert_eq!(first.result["receipt"]["notify"], json!(true));
    assert_eq!(first.result["echo"]["echo"]["name"], "前端");
    assert_eq!(first.result["echo"]["echo"]["from"], "demo_form");
    assert_eq!(first.result["stats"]["total"], 1);
    assert!(
        first.result["stats"]["last_at_ms"]
            .as_i64()
            .unwrap_or_default()
            > 0
    );
    assert!(!first.logs.is_empty());

    let second = runtime
        .invoke(
            "demo_form",
            Some("submit"),
            json!({ "name": "第二次" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("second submit must run");
    assert_eq!(second.result["stats"]["total"], 2);
    assert_eq!(second.result["receipt"]["priority"], 3);
    assert_eq!(second.result["receipt"]["message"], "来自前端页面的问候");

    let stats = runtime
        .invoke(
            "demo_form",
            Some("stats"),
            json!({}),
            InvocationChannel::Api,
        )
        .await
        .expect("stats must run");
    assert_eq!(stats.result["total"], 2);
    assert_eq!(stats.result["last"]["name"], "第二次");
    assert_eq!(stats.result["last"]["channel"], "frontend");
    assert_eq!(stats.result["keys"], json!(["last", "total"]));
}

#[tokio::test]
async fn showcase_form_returns_validation_errors_without_touching_kv() {
    let runtime = load_samples();

    let rejected = runtime
        .invoke(
            "demo_form",
            Some("submit"),
            json!({ "name": "", "priority": 9 }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("validation result must be returned");

    assert_eq!(rejected.result["accepted"], json!(false));
    assert_eq!(rejected.result["errors"].as_array().map(Vec::len), Some(2));

    let stats = runtime
        .invoke(
            "demo_form",
            Some("stats"),
            json!({}),
            InvocationChannel::Api,
        )
        .await
        .expect("stats must run");
    assert!(stats.result["total"].is_null());
}
