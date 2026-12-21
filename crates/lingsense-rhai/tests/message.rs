//! `message.send` Host API 运行时测试：权限、参数映射、错误传播与调用者身份绑定。

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::message::RecipientInput;
use lingsense_rhai::{
    InvocationChannel, ScriptCaller, ScriptDataScope, ScriptError, ScriptLimits, ScriptRuntime,
    ScriptRuntimeConfig,
};
use serde_json::{Value, json};
use support::MemoryMessageSender;

fn ids() -> IdGenerator {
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
        let path = std::env::temp_dir().join(format!("lingsense-rhai-message-{}", ids().next_id()));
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

fn manifest(id: &str, permissions: &str) -> String {
    format!(
        "kind = \"script\"\nid = \"{id}\"\nname = \"消息测试\"\nversion = \"0.1.0\"\nexposure = [\"api\"]\n{permissions}\n"
    )
}

const MESSAGE_PERMISSION: &str = "permissions = { message = true }";

fn load(root: &TempRoot, sender: Arc<MemoryMessageSender>) -> (ScriptRuntime, SnowflakeId) {
    load_with_config(root, Some(sender))
}

fn load_with_config(
    root: &TempRoot,
    sender: Option<Arc<MemoryMessageSender>>,
) -> (ScriptRuntime, SnowflakeId) {
    let workspace_id = ids().next_id();
    let mut config =
        ScriptRuntimeConfig::new(root.path(), workspace_id, ids(), ScriptLimits::default());
    if let Some(sender) = sender {
        config = config.with_message(sender);
    }
    let runtime = ScriptRuntime::load(config).expect("load scripts");
    (runtime, workspace_id)
}

fn caller(user_id: Option<i64>, permissions: &[&str]) -> ScriptCaller {
    ScriptCaller {
        user_id: user_id.map(SnowflakeId::from),
        dept_id: None,
        data_scope: ScriptDataScope::new(true, Vec::new(), None),
        permissions: permissions.iter().map(|code| (*code).to_owned()).collect(),
    }
}

fn message_script() -> TempRoot {
    let root = TempRoot::new();
    root.package(
        "demo_message",
        &manifest("demo_message", MESSAGE_PERMISSION),
        "fn run(ctx, args) { message.send(args) }\n",
    );
    root
}

#[tokio::test]
async fn message_send_requires_declared_permission_and_configured_sender() {
    let root = TempRoot::new();
    root.package(
        "demo_no_message",
        &manifest("demo_no_message", ""),
        "fn run(ctx, args) { message.send(#{ recipients: \"all\", title: \"标题\", content: \"正文\" }) }\n",
    );
    let sender = Arc::new(MemoryMessageSender::default());
    let (runtime, _) = load(&root, Arc::clone(&sender));

    let error = runtime
        .invoke_with_caller(
            "demo_no_message",
            None,
            json!({}),
            InvocationChannel::Api,
            Some(caller(Some(7), &["*"])),
        )
        .await
        .expect_err("undeclared message permission must fail");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    assert!(
        error
            .to_string()
            .contains("did not declare the `message` permission"),
        "{error}"
    );
    assert!(sender.calls().is_empty());

    // 声明了权限但运行时未注入端口：返回可读错误。
    let root = message_script();
    let (runtime, _) = load_with_config(&root, None);
    let error = runtime
        .invoke_with_caller(
            "demo_message",
            None,
            json!({ "recipients": "all", "title": "标题", "content": "正文" }),
            InvocationChannel::Api,
            Some(caller(Some(7), &["*"])),
        )
        .await
        .expect_err("missing message sender must fail");
    assert!(
        error
            .to_string()
            .contains("message sender is not configured"),
        "{error}"
    );
}

#[tokio::test]
async fn message_send_maps_arguments_and_result_for_all_and_user_lists() {
    let root = message_script();
    let sender = Arc::new(MemoryMessageSender::default());
    let (runtime, workspace_id) = load(&root, Arc::clone(&sender));

    let all = runtime
        .invoke_with_caller(
            "demo_message",
            None,
            json!({
                "recipients": "all",
                "title": "  全员通知  ",
                "content": "  正文  ",
                "level": "warning"
            }),
            InvocationChannel::Api,
            Some(caller(Some(7), &["*"])),
        )
        .await
        .expect("all-recipient send must run");
    assert_eq!(all.result["recipientCount"], 2);
    assert_eq!(all.result["messageIds"], json!(["1000", "1001"]));

    let users = runtime
        .invoke_with_caller(
            "demo_message",
            None,
            json!({
                "recipients": ["30", "10"],
                "title": "定向通知",
                "content": "定向正文"
            }),
            InvocationChannel::Api,
            Some(caller(Some(7), &["*"])),
        )
        .await
        .expect("user-list send must run");
    assert_eq!(users.result["recipientCount"], 2);
    assert_eq!(users.result["messageIds"], json!(["1002", "1003"]));

    let calls = sender.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].workspace_id, workspace_id);
    assert_eq!(calls[0].sender_id, Some(SnowflakeId::from(7)));
    assert_eq!(calls[0].recipients, RecipientInput::All);
    assert_eq!(calls[0].title, "全员通知");
    assert_eq!(calls[0].content, "正文");
    assert_eq!(calls[0].level.as_deref(), Some("warning"));

    assert_eq!(calls[1].workspace_id, workspace_id);
    assert_eq!(calls[1].sender_id, Some(SnowflakeId::from(7)));
    assert_eq!(
        calls[1].recipients,
        RecipientInput::Users(vec!["30".to_owned(), "10".to_owned()])
    );
    assert_eq!(calls[1].title, "定向通知");
    assert_eq!(calls[1].content, "定向正文");
    assert!(calls[1].level.is_none(), "缺省级别应保持 None 交由服务补齐");
}

#[tokio::test]
async fn message_send_binds_caller_identity_and_rejects_forged_fields() {
    let root = message_script();
    let sender = Arc::new(MemoryMessageSender::default());
    let (runtime, workspace_id) = load(&root, Arc::clone(&sender));

    for user_id in [Some(7), Some(8)] {
        runtime
            .invoke_with_caller(
                "demo_message",
                None,
                json!({ "recipients": "all", "title": "标题", "content": "正文" }),
                InvocationChannel::Api,
                Some(caller(user_id, &["*"])),
            )
            .await
            .expect("send must run");
    }
    let calls = sender.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].sender_id, Some(SnowflakeId::from(7)));
    assert_eq!(calls[1].sender_id, Some(SnowflakeId::from(8)));
    assert!(calls.iter().all(|call| call.workspace_id == workspace_id));

    // 脚本尝试通过参数伪造工作区或发送者：未知字段被拒绝且不会触达端口。
    for forged in [
        json!({
            "recipients": "all",
            "title": "标题",
            "content": "正文",
            "workspace_id": "1"
        }),
        json!({
            "recipients": "all",
            "title": "标题",
            "content": "正文",
            "sender_id": "1"
        }),
    ] {
        let error = runtime
            .invoke_with_caller(
                "demo_message",
                None,
                forged,
                InvocationChannel::Api,
                Some(caller(Some(7), &["*"])),
            )
            .await
            .expect_err("unknown fields must be rejected");
        assert!(
            error.to_string().contains("does not accept field"),
            "{error}"
        );
    }
    assert_eq!(sender.calls().len(), 2);

    // 无调用者的系统路径：发送者为空，工作区仍取运行时工作区。
    runtime
        .invoke(
            "demo_message",
            None,
            json!({ "recipients": "all", "title": "标题", "content": "正文" }),
            InvocationChannel::Api,
        )
        .await
        .expect("anonymous system path must run");
    let calls = sender.calls();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].sender_id.is_none());
    assert_eq!(calls[2].workspace_id, workspace_id);
}

#[tokio::test]
async fn message_send_rejects_invalid_arguments_without_calling_port() {
    let cases: Vec<(Value, &str)> = vec![
        (
            json!({ "recipients": "all", "title": "标题", "content": "正文", "extra": true }),
            "does not accept field `extra`",
        ),
        (
            json!({ "title": "标题", "content": "正文" }),
            "requires field `recipients`",
        ),
        (
            json!({ "recipients": "all", "content": "正文" }),
            "requires field `title`",
        ),
        (
            json!({ "recipients": "all", "title": "标题" }),
            "requires field `content`",
        ),
        (
            json!({ "recipients": 123, "title": "标题", "content": "正文" }),
            "must be \"all\" or an array of user id strings",
        ),
        (
            json!({ "recipients": "everyone", "title": "标题", "content": "正文" }),
            "must be \"all\" or an array of user id strings",
        ),
        (
            json!({ "recipients": [1], "title": "标题", "content": "正文" }),
            "must contain user id strings",
        ),
        (
            json!({ "recipients": [], "title": "标题", "content": "正文" }),
            "recipients must contain at least one user id",
        ),
        (
            json!({ "recipients": ["abc"], "title": "标题", "content": "正文" }),
            "recipient id is invalid: abc",
        ),
        (
            json!({ "recipients": "all", "title": 1, "content": "正文" }),
            "field `title` must be a string",
        ),
        (
            json!({ "recipients": "all", "title": "标题", "content": false }),
            "field `content` must be a string",
        ),
        (
            json!({ "recipients": "all", "title": "标题", "content": "正文", "level": 1 }),
            "field `level` must be a string",
        ),
        (
            json!({ "recipients": "all", "title": "标题", "content": "正文", "level": "fatal" }),
            "message level must be one of: info, success, warning, error",
        ),
        (
            json!({ "recipients": "all", "title": "   ", "content": "正文" }),
            "message title is required",
        ),
        (json!("all"), "input must be a map"),
    ];

    // 通过 args.payload 传入任意 JSON 结构，覆盖 Host API 的全部结构校验分支。
    let root = TempRoot::new();
    root.package(
        "demo_payload",
        &manifest("demo_payload", MESSAGE_PERMISSION),
        "fn run(ctx, args) { message.send(args.payload) }\n",
    );
    let sender = Arc::new(MemoryMessageSender::default());
    let (runtime, _) = load(&root, Arc::clone(&sender));
    for (payload, expected) in cases {
        let error = match runtime
            .invoke_with_caller(
                "demo_payload",
                None,
                json!({ "payload": payload }),
                InvocationChannel::Api,
                Some(caller(Some(7), &["*"])),
            )
            .await
        {
            Ok(_) => panic!("invalid payload must fail: {payload}"),
            Err(error) => error,
        };
        assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
        assert!(
            error.to_string().contains(expected),
            "payload {payload}: {error}"
        );
    }
    assert!(sender.calls().is_empty(), "非法参数不得调用发送端口");
}

#[tokio::test]
async fn message_send_propagates_sender_failure() {
    let root = message_script();
    let sender = Arc::new(MemoryMessageSender::default());
    let (runtime, _) = load(&root, Arc::clone(&sender));
    sender.set_failure(Some("recipient 99 is disabled"));

    let error = runtime
        .invoke_with_caller(
            "demo_message",
            None,
            json!({ "recipients": ["99"], "title": "标题", "content": "正文" }),
            InvocationChannel::Api,
            Some(caller(Some(7), &["*"])),
        )
        .await
        .expect_err("sender failure must propagate");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("message.send failed"), "{message}");
    assert!(message.contains("recipient 99 is disabled"), "{message}");
    assert_eq!(sender.calls().len(), 1, "失败调用应已到达端口");
}
