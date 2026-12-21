//! 仓库内置示例脚本的装载验证：确保 `scripts/` 始终可发布。

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use lingsense_core::i18n::Locale;
use lingsense_core::id::IdGenerator;
use lingsense_core::message::RecipientInput;
use lingsense_rhai::{
    InvocationChannel, ScriptCaller, ScriptDataScope, ScriptError, ScriptLimits, ScriptRuntime,
    ScriptRuntimeConfig,
};
use serde_json::json;
use support::{MemoryKv, MemoryMessageSender};

fn sample_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

fn load_samples() -> ScriptRuntime {
    load_samples_with_sender(Arc::new(MemoryMessageSender::default()))
}

fn load_samples_with_sender(sender: Arc<MemoryMessageSender>) -> ScriptRuntime {
    let ids = IdGenerator::new(0).expect("valid node id");
    let workspace_id = ids.next_id();
    ScriptRuntime::load(
        ScriptRuntimeConfig::new(sample_root(), workspace_id, ids, ScriptLimits::default())
            .with_kv(Arc::new(MemoryKv::default()))
            .with_message(sender),
    )
    .expect("sample scripts must load")
}

/// 示例测试使用通配权限的调用者，避免逐条维护示例脚本工具码。
fn sample_caller() -> ScriptCaller {
    ScriptCaller {
        user_id: None,
        dept_id: None,
        data_scope: ScriptDataScope::new(true, Vec::new(), None),
        permissions: vec!["*".to_owned()],
    }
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
            "schedule_demo",
            "demo_kv",
            "message_send",
            "asset_manage"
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
async fn message_send_sample_dispatches_through_host_api() {
    let sender = Arc::new(MemoryMessageSender::default());
    let runtime = load_samples_with_sender(Arc::clone(&sender));

    let summary = runtime
        .summary("message_send")
        .expect("message_send summary must exist");
    assert_eq!(summary.entry, "send");
    assert_eq!(summary.entries, vec!["send"]);
    assert_eq!(summary.exposure, vec!["api"]);
    let parameters = summary
        .tool_parameters
        .as_ref()
        .expect("message_send must declare tool parameters schema");
    assert_eq!(parameters["type"], "object");
    assert_eq!(parameters["additionalProperties"], false);
    assert_eq!(
        parameters["required"],
        json!(["recipients", "title", "content"])
    );
    assert_eq!(
        parameters["properties"]["recipients"]["oneOf"][0]["const"],
        "all"
    );
    assert_eq!(
        parameters["properties"]["recipients"]["oneOf"][1]["type"],
        "array"
    );
    assert_eq!(
        parameters["properties"]["recipients"]["oneOf"][1]["minItems"],
        1
    );
    assert_eq!(
        parameters["properties"]["level"]["enum"],
        json!(["info", "success", "warning", "error"])
    );
    assert_eq!(parameters["properties"]["level"]["default"], "info");
    assert_eq!(
        runtime
            .entry_permission("message_send", Some("send"))
            .as_deref(),
        Some("message_send_send")
    );

    let result = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({
                "recipients": ["30", "10"],
                "title": " 测试通知 ",
                "content": " 正文 "
            }),
            InvocationChannel::Api,
            Some(sample_caller()),
        )
        .await
        .expect("message_send sample must run");
    assert_eq!(result.result["recipientCount"], 2);
    assert_eq!(result.result["messageIds"], json!(["1000", "1001"]));

    let calls = sender.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].recipients,
        RecipientInput::Users(vec!["30".to_owned(), "10".to_owned()])
    );
    assert_eq!(calls[0].title, "测试通知");
    assert_eq!(calls[0].content, "正文");
    assert_eq!(calls[0].level.as_deref(), Some("info"));

    for (args, expected) in [
        (
            json!({ "recipients": [], "title": "标题", "content": "正文" }),
            "at least one user id",
        ),
        (
            json!({ "recipients": "all", "content": "正文" }),
            "requires field `title`",
        ),
        (
            json!({
                "recipients": "all",
                "title": "标题",
                "content": "正文",
                "extra": 1
            }),
            "does not accept field `extra`",
        ),
        (
            json!({
                "recipients": "all",
                "title": "标题",
                "content": "正文",
                "level": "fatal"
            }),
            "message level must be one of",
        ),
    ] {
        let error = runtime
            .invoke_with_caller(
                "message_send",
                Some("send"),
                args,
                InvocationChannel::Api,
                Some(sample_caller()),
            )
            .await
            .expect_err("invalid message_send args must fail");
        assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert_eq!(sender.calls().len(), 1, "非法参数不得调用发送端口");
}

#[tokio::test]
async fn asset_manage_schema_and_actions_work() {
    let runtime = load_samples();

    let schema = runtime
        .invoke(
            "asset_manage",
            Some("schema"),
            json!({}),
            InvocationChannel::Frontend,
        )
        .await
        .expect("schema entry must run");
    assert!(
        lingsense_rhai::ui::validate_schema(&schema.result).is_ok(),
        "schema must be valid: {:?}",
        lingsense_rhai::ui::validate_schema(&schema.result)
    );
    let entries = lingsense_rhai::ui::schema_invoke_entries(&schema.result);
    assert!(entries.contains(&"list".to_owned()));
    assert!(entries.contains(&"create".to_owned()));
    assert!(entries.contains(&"approve".to_owned()));
    assert_eq!(
        lingsense_rhai::ui::schema_permissions(&schema.result),
        vec![
            "asset_manage_create".to_owned(),
            "asset_manage_approve".to_owned(),
            "asset_manage_set_urgent".to_owned(),
        ]
    );
    for (entry, permission) in lingsense_rhai::ui::schema_invoke_permission_contexts(&schema.result)
    {
        if entry == "create" || entry == "approve" {
            assert!(
                permission.is_some(),
                "action entry `{entry}` must carry its button permission"
            );
        }
    }
    assert_eq!(
        runtime
            .entry_permission("asset_manage", Some("create"))
            .as_deref(),
        Some("asset_manage_create")
    );
    assert_eq!(runtime.entry_permission("asset_manage", Some("list")), None);
    let aside = schema.result["props"]["aside"]
        .as_array()
        .expect("schema aside must be an array");
    assert_eq!(aside.len(), 1);
    assert_eq!(aside[0]["children"][0]["props"]["widget"], "deptTree");

    let dept_list = runtime
        .invoke(
            "asset_manage",
            Some("list"),
            json!({ "deptId": "4193001" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("list entry must run");
    assert_eq!(dept_list.result["total"], 3);

    let stats = runtime
        .invoke(
            "asset_manage",
            Some("stats"),
            json!({}),
            InvocationChannel::Frontend,
        )
        .await
        .expect("stats entry must run");
    assert_eq!(stats.result["total"], 5);
    assert_eq!(stats.result["pending"], 2);

    let list = runtime
        .invoke(
            "asset_manage",
            Some("list"),
            json!({ "status": "pending" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("list entry must run");
    assert_eq!(list.result["total"], 2);

    let created = runtime
        .invoke(
            "asset_manage",
            Some("create"),
            json!({ "name": "测试机", "person": "验收员", "type": "笔记本", "note": "demo" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("create entry must run");
    let new_id = created.result["id"]
        .as_str()
        .expect("created record id")
        .to_owned();
    assert_eq!(created.result["status"], "pending");

    let approved = runtime
        .invoke(
            "asset_manage",
            Some("approve"),
            json!({ "id": new_id, "decision": "approved" }),
            InvocationChannel::Frontend,
        )
        .await
        .expect("approve entry must run");
    assert_eq!(approved.result["status"], "approved");

    let stats_after = runtime
        .invoke(
            "asset_manage",
            Some("stats"),
            json!({}),
            InvocationChannel::Frontend,
        )
        .await
        .expect("stats entry must run");
    assert_eq!(stats_after.result["total"], 6);
    assert_eq!(stats_after.result["approved"], 3);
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
        .invoke_with_caller(
            "demo_caller",
            None,
            json!({ "name": "samples" }),
            InvocationChannel::Frontend,
            Some(sample_caller()),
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
        .invoke_with_caller(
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
            Some(sample_caller()),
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
        .invoke_with_caller(
            "demo_form",
            Some("submit"),
            json!({ "name": "第二次" }),
            InvocationChannel::Frontend,
            Some(sample_caller()),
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
        .invoke_with_caller(
            "demo_form",
            Some("submit"),
            json!({ "name": "", "priority": 9 }),
            InvocationChannel::Frontend,
            Some(sample_caller()),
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
