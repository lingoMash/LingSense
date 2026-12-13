//! 仓库内置示例脚本的装载验证：确保 `scripts/` 始终可发布。

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use lingsense_core::i18n::Locale;
use lingsense_core::id::IdGenerator;
use lingsense_core::kv::KvStore;
use lingsense_rhai::{InvocationChannel, ScriptLimits, ScriptRuntime, ScriptRuntimeConfig};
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
fn samples_load_in_expected_order_without_frontend_pages() {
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

    // 前端菜单只保留「系统管理」；系统脚本保留页面代码但不再注册菜单与页面。
    for locale in [Locale::ZhCn, Locale::EnUs] {
        let navigation = runtime.navigation(locale);
        assert!(navigation.menus.is_empty(), "系统脚本不应注册前端菜单");
        assert!(navigation.pages.is_empty(), "系统脚本不应注册前端页面");
    }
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
