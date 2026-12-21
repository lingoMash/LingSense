//! 实时消息类型契约：统一承载 AI 对话流、系统通知、消息与待办。
//!
//! 业务消息（通知/消息/待办）只携带资源引用，详情由 REST 获取；
//! AI 对话在 `EventSignal.data` 中携带结构化增量与用量等必要负载。
//! 前端 `web/src/realtime/message-types.ts` 与本模块保持字段名一致（camelCase）。

use lingsense_core::id::SnowflakeId;
use serde::{Deserialize, Serialize};

use crate::realtime::protocol::EventSignal;

/// 事件类型常量。
pub mod kind {
    /// AI 对话开始。
    pub const CHAT_STARTED: &str = "chat.started";
    /// AI 对话文本增量。
    pub const CHAT_DELTA: &str = "chat.delta";
    /// AI 对话工具调用。
    pub const CHAT_TOOL_CALL: &str = "chat.tool_call";
    /// AI 对话用量汇总。
    pub const CHAT_USAGE: &str = "chat.usage";
    /// AI 对话完成。
    pub const CHAT_COMPLETED: &str = "chat.completed";
    /// AI 对话失败。
    pub const CHAT_FAILED: &str = "chat.failed";
    /// 系统通知创建。
    pub const NOTIFY_CREATED: &str = "notify.created";
    /// 站内消息创建。
    pub const MESSAGE_CREATED: &str = "message.created";
    /// 待办创建。
    pub const TODO_CREATED: &str = "todo.created";
    /// 待办更新。
    pub const TODO_UPDATED: &str = "todo.updated";
    /// 待办完成。
    pub const TODO_COMPLETED: &str = "todo.completed";
}

/// 事件类别：前端按类别分发到对应展示模块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageCategory {
    /// AI 对话流。
    Chat,
    /// 系统通知。
    Notification,
    /// 站内消息。
    Message,
    /// 待办。
    Todo,
    /// 未识别类型。
    Unknown,
}

impl MessageCategory {
    /// 按事件类型前缀归类；未知类型返回 `Unknown`。
    pub fn of(event_type: &str) -> Self {
        if event_type.starts_with("chat.") {
            return Self::Chat;
        }
        if event_type.starts_with("notify.") {
            return Self::Notification;
        }
        if event_type.starts_with("message.") {
            return Self::Message;
        }
        if event_type.starts_with("todo.") {
            return Self::Todo;
        }
        Self::Unknown
    }
}

/// AI 对话开始负载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatStartedData {
    /// 会话 ID。
    pub conversation_id: String,
    /// 助手消息 ID。
    pub message_id: String,
    /// 模型名；可选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl ChatStartedData {
    /// 由会话与消息 ID 构造。
    pub fn new(conversation_id: impl Into<String>, message_id: impl Into<String>) -> Self {
        Self {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            model: None,
        }
    }

    /// 附加模型名。
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }
}

/// AI 对话文本增量负载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatDeltaData {
    /// 会话 ID。
    pub conversation_id: String,
    /// 助手消息 ID。
    pub message_id: String,
    /// 本次增量文本。
    pub delta: String,
}

impl ChatDeltaData {
    /// 构造文本增量。
    pub fn new(
        conversation_id: impl Into<String>,
        message_id: impl Into<String>,
        delta: impl Into<String>,
    ) -> Self {
        Self {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            delta: delta.into(),
        }
    }
}

/// AI 对话工具调用负载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatToolCallData {
    /// 会话 ID。
    pub conversation_id: String,
    /// 助手消息 ID。
    pub message_id: String,
    /// 供应商调用 ID。
    pub id: String,
    /// 工具名。
    pub name: String,
    /// JSON 参数文本。
    pub arguments: String,
}

/// AI 对话用量汇总负载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatUsageData {
    /// 会话 ID。
    pub conversation_id: String,
    /// 助手消息 ID。
    pub message_id: String,
    /// 输入 Token 数。
    pub input_tokens: u64,
    /// 输出 Token 数。
    pub output_tokens: u64,
    /// 是否为估算值。
    pub estimated: bool,
}

/// AI 对话完成负载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatCompletedData {
    /// 会话 ID。
    pub conversation_id: String,
    /// 助手消息 ID。
    pub message_id: String,
    /// 归一化结束原因；可选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

impl ChatCompletedData {
    /// 由会话与消息 ID 构造。
    pub fn new(conversation_id: impl Into<String>, message_id: impl Into<String>) -> Self {
        Self {
            conversation_id: conversation_id.into(),
            message_id: message_id.into(),
            finish_reason: None,
        }
    }

    /// 附加结束原因。
    pub fn with_finish_reason(mut self, finish_reason: impl Into<String>) -> Self {
        self.finish_reason = Some(finish_reason.into());
        self
    }
}

/// AI 对话失败负载。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatFailedData {
    /// 会话 ID。
    pub conversation_id: String,
    /// 助手消息 ID。
    pub message_id: String,
    /// 错误码。
    pub code: String,
    /// 错误说明。
    pub message: String,
    /// 是否建议重试。
    pub retryable: bool,
}

/// 构造系统通知创建信号（仅含资源引用）。
pub fn notify_created(ts_ms: i64, notification_id: SnowflakeId) -> EventSignal {
    resource_signal(
        kind::NOTIFY_CREATED,
        ts_ms,
        "notification",
        notification_id.to_string(),
    )
}

/// 构造站内消息创建信号（仅含资源引用）。
pub fn message_created(ts_ms: i64, message_id: impl Into<String>) -> EventSignal {
    resource_signal(kind::MESSAGE_CREATED, ts_ms, "message", message_id.into())
}

/// 构造待办创建信号（仅含资源引用）。
pub fn todo_created(ts_ms: i64, todo_id: impl Into<String>) -> EventSignal {
    resource_signal(kind::TODO_CREATED, ts_ms, "todo", todo_id.into())
}

/// 构造待办更新信号（仅含资源引用）。
pub fn todo_updated(ts_ms: i64, todo_id: impl Into<String>) -> EventSignal {
    resource_signal(kind::TODO_UPDATED, ts_ms, "todo", todo_id.into())
}

/// 构造待办完成信号（仅含资源引用）。
pub fn todo_completed(ts_ms: i64, todo_id: impl Into<String>) -> EventSignal {
    resource_signal(kind::TODO_COMPLETED, ts_ms, "todo", todo_id.into())
}

/// 构造 AI 对话开始信号。
pub fn chat_started(ts_ms: i64, data: ChatStartedData) -> EventSignal {
    chat_signal(kind::CHAT_STARTED, ts_ms, &data.message_id, &data)
}

/// 构造 AI 对话文本增量信号。
pub fn chat_delta(ts_ms: i64, data: ChatDeltaData) -> EventSignal {
    chat_signal(kind::CHAT_DELTA, ts_ms, &data.message_id, &data)
}

/// 构造 AI 对话工具调用信号。
pub fn chat_tool_call(ts_ms: i64, data: ChatToolCallData) -> EventSignal {
    chat_signal(kind::CHAT_TOOL_CALL, ts_ms, &data.message_id, &data)
}

/// 构造 AI 对话用量汇总信号。
pub fn chat_usage(ts_ms: i64, data: ChatUsageData) -> EventSignal {
    chat_signal(kind::CHAT_USAGE, ts_ms, &data.message_id, &data)
}

/// 构造 AI 对话完成信号。
pub fn chat_completed(ts_ms: i64, data: ChatCompletedData) -> EventSignal {
    chat_signal(kind::CHAT_COMPLETED, ts_ms, &data.message_id, &data)
}

/// 构造 AI 对话失败信号。
pub fn chat_failed(ts_ms: i64, data: ChatFailedData) -> EventSignal {
    chat_signal(kind::CHAT_FAILED, ts_ms, &data.message_id, &data)
}

fn resource_signal(
    event_type: &str,
    ts_ms: i64,
    resource_kind: &str,
    resource_id: String,
) -> EventSignal {
    EventSignal::new(event_type, ts_ms).with_resource(resource_kind, resource_id)
}

fn chat_signal<T: Serialize>(
    event_type: &str,
    ts_ms: i64,
    message_id: &str,
    data: &T,
) -> EventSignal {
    let payload = serde_json::to_value(data).expect("chat message payload must serialize");
    EventSignal::new(event_type, ts_ms)
        .with_resource("chat_message", message_id)
        .with_data(payload)
}

/// 统一消息枚举：便于后续业务按消息类型构造信号而不散落字符串与字段名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserMessage {
    /// 系统通知创建。
    NotifyCreated {
        /// 通知 ID。
        notification_id: SnowflakeId,
    },
    /// 站内消息创建。
    MessageCreated {
        /// 消息 ID。
        message_id: String,
    },
    /// 待办创建。
    TodoCreated {
        /// 待办 ID。
        todo_id: String,
    },
    /// 待办更新。
    TodoUpdated {
        /// 待办 ID。
        todo_id: String,
    },
    /// 待办完成。
    TodoCompleted {
        /// 待办 ID。
        todo_id: String,
    },
    /// AI 对话开始。
    ChatStarted(ChatStartedData),
    /// AI 对话文本增量。
    ChatDelta(ChatDeltaData),
    /// AI 对话工具调用。
    ChatToolCall(ChatToolCallData),
    /// AI 对话用量汇总。
    ChatUsage(ChatUsageData),
    /// AI 对话完成。
    ChatCompleted(ChatCompletedData),
    /// AI 对话失败。
    ChatFailed(ChatFailedData),
}

impl UserMessage {
    /// 消息事件类型。
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::NotifyCreated { .. } => kind::NOTIFY_CREATED,
            Self::MessageCreated { .. } => kind::MESSAGE_CREATED,
            Self::TodoCreated { .. } => kind::TODO_CREATED,
            Self::TodoUpdated { .. } => kind::TODO_UPDATED,
            Self::TodoCompleted { .. } => kind::TODO_COMPLETED,
            Self::ChatStarted(_) => kind::CHAT_STARTED,
            Self::ChatDelta(_) => kind::CHAT_DELTA,
            Self::ChatToolCall(_) => kind::CHAT_TOOL_CALL,
            Self::ChatUsage(_) => kind::CHAT_USAGE,
            Self::ChatCompleted(_) => kind::CHAT_COMPLETED,
            Self::ChatFailed(_) => kind::CHAT_FAILED,
        }
    }

    /// 消息类别。
    pub fn category(&self) -> MessageCategory {
        MessageCategory::of(self.event_type())
    }

    /// 转为下行事件信号；`ts_ms` 由调用方提供以保证时间戳口径一致。
    pub fn into_signal(self, ts_ms: i64) -> EventSignal {
        match self {
            Self::NotifyCreated { notification_id } => notify_created(ts_ms, notification_id),
            Self::MessageCreated { message_id } => message_created(ts_ms, message_id),
            Self::TodoCreated { todo_id } => todo_created(ts_ms, todo_id),
            Self::TodoUpdated { todo_id } => todo_updated(ts_ms, todo_id),
            Self::TodoCompleted { todo_id } => todo_completed(ts_ms, todo_id),
            Self::ChatStarted(data) => chat_started(ts_ms, data),
            Self::ChatDelta(data) => chat_delta(ts_ms, data),
            Self::ChatToolCall(data) => chat_tool_call(ts_ms, data),
            Self::ChatUsage(data) => chat_usage(ts_ms, data),
            Self::ChatCompleted(data) => chat_completed(ts_ms, data),
            Self::ChatFailed(data) => chat_failed(ts_ms, data),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn classifies_message_categories_by_type_prefix() {
        let cases = [
            (kind::CHAT_DELTA, MessageCategory::Chat),
            (kind::CHAT_COMPLETED, MessageCategory::Chat),
            (kind::NOTIFY_CREATED, MessageCategory::Notification),
            (kind::MESSAGE_CREATED, MessageCategory::Message),
            (kind::TODO_UPDATED, MessageCategory::Todo),
            ("unknown.event", MessageCategory::Unknown),
        ];
        for (event_type, expected) in cases {
            assert_eq!(
                MessageCategory::of(event_type),
                expected,
                "用例：{event_type}"
            );
        }
    }

    #[test]
    fn business_messages_only_carry_resource_reference() {
        let cases = [
            (
                notify_created(10, SnowflakeId::from(42)),
                kind::NOTIFY_CREATED,
                "notification",
                "42",
            ),
            (
                message_created(11, "msg-1"),
                kind::MESSAGE_CREATED,
                "message",
                "msg-1",
            ),
            (
                todo_created(12, "todo-1"),
                kind::TODO_CREATED,
                "todo",
                "todo-1",
            ),
            (
                todo_updated(13, "todo-1"),
                kind::TODO_UPDATED,
                "todo",
                "todo-1",
            ),
            (
                todo_completed(14, "todo-1"),
                kind::TODO_COMPLETED,
                "todo",
                "todo-1",
            ),
        ];
        for (signal, expected_type, resource_kind, resource_id) in cases {
            let value = serde_json::to_value(&signal).expect("序列化消息");
            assert_eq!(value["type"], expected_type);
            assert_eq!(value["resource"]["kind"], resource_kind);
            assert_eq!(value["resource"]["id"], resource_id);
            assert!(value.get("data").is_none(), "业务信号不应携带正文负载");
        }
    }

    #[test]
    fn chat_messages_serialize_structured_data() {
        let started = chat_started(
            1,
            ChatStartedData::new("conv-1", "msg-1").with_model("gpt-4o-mini"),
        );
        let value = serde_json::to_value(&started).expect("序列化");
        assert_eq!(value["type"], kind::CHAT_STARTED);
        assert_eq!(
            value["resource"],
            json!({ "kind": "chat_message", "id": "msg-1" })
        );
        assert_eq!(
            value["data"],
            json!({ "conversationId": "conv-1", "messageId": "msg-1", "model": "gpt-4o-mini" })
        );

        let delta = chat_delta(2, ChatDeltaData::new("conv-1", "msg-1", "你好"));
        let value = serde_json::to_value(&delta).expect("序列化");
        assert_eq!(value["type"], kind::CHAT_DELTA);
        assert_eq!(
            value["data"],
            json!({ "conversationId": "conv-1", "messageId": "msg-1", "delta": "你好" })
        );

        let tool_call = chat_tool_call(
            3,
            ChatToolCallData {
                conversation_id: "conv-1".to_owned(),
                message_id: "msg-1".to_owned(),
                id: "call-1".to_owned(),
                name: "search".to_owned(),
                arguments: r#"{"q":"rust"}"#.to_owned(),
            },
        );
        let value = serde_json::to_value(&tool_call).expect("序列化");
        assert_eq!(value["type"], kind::CHAT_TOOL_CALL);
        assert_eq!(value["data"]["name"], "search");
        assert_eq!(value["data"]["arguments"], r#"{"q":"rust"}"#);

        let usage = chat_usage(
            4,
            ChatUsageData {
                conversation_id: "conv-1".to_owned(),
                message_id: "msg-1".to_owned(),
                input_tokens: 10,
                output_tokens: 20,
                estimated: false,
            },
        );
        let value = serde_json::to_value(&usage).expect("序列化");
        assert_eq!(value["type"], kind::CHAT_USAGE);
        assert_eq!(value["data"]["inputTokens"], 10);
        assert_eq!(value["data"]["outputTokens"], 20);
        assert_eq!(value["data"]["estimated"], false);

        let completed = chat_completed(
            5,
            ChatCompletedData::new("conv-1", "msg-1").with_finish_reason("stop"),
        );
        let value = serde_json::to_value(&completed).expect("序列化");
        assert_eq!(value["type"], kind::CHAT_COMPLETED);
        assert_eq!(value["data"]["finishReason"], "stop");

        let failed = chat_failed(
            6,
            ChatFailedData {
                conversation_id: "conv-1".to_owned(),
                message_id: "msg-1".to_owned(),
                code: "upstream_error".to_owned(),
                message: "模型暂不可用".to_owned(),
                retryable: true,
            },
        );
        let value = serde_json::to_value(&failed).expect("序列化");
        assert_eq!(value["type"], kind::CHAT_FAILED);
        assert_eq!(value["data"]["code"], "upstream_error");
        assert_eq!(value["data"]["retryable"], true);
    }

    #[test]
    fn user_message_enum_maps_to_signal_and_category() {
        let message = UserMessage::ChatDelta(ChatDeltaData::new("conv-1", "msg-1", "ok"));
        assert_eq!(message.event_type(), kind::CHAT_DELTA);
        assert_eq!(message.category(), MessageCategory::Chat);
        let signal = message.into_signal(100);
        assert_eq!(signal.kind, kind::CHAT_DELTA);
        assert_eq!(signal.ts, 100);
        assert!(signal.data.is_some());

        let todo = UserMessage::TodoCompleted {
            todo_id: "todo-9".to_owned(),
        }
        .into_signal(200);
        assert_eq!(todo.kind, kind::TODO_COMPLETED);
        assert_eq!(
            todo.resource.map(|resource| resource.id),
            Some("todo-9".to_owned())
        );
        assert!(todo.data.is_none());
    }
}
