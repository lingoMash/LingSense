//! 实时通道协议：JSON 文本帧、事件信号、游标比较与关闭码。
//!
//! 协议版本固定为 `v = 1`。客户端帧必须携带 `v`、`type` 与关联 `id`；
//! 服务端以 `reply` 关联回复或 `event` 投递事件。错误回复复用 REST 的统一错误信封。

use lingsense_core::error::ErrorEnvelope;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 当前协议版本。
pub const PROTOCOL_VERSION: u8 = 1;

/// 正常关闭。
pub const CLOSE_NORMAL: u16 = 1000;
/// 连接异常或心跳超时关闭。
pub const CLOSE_GOING_AWAY: u16 = 1001;
/// 策略违规（非法帧、超限等）。
pub const CLOSE_POLICY_VIOLATION: u16 = 1008;
/// 被同一会话的新连接顶替。
pub const CLOSE_REPLACED: u16 = 4001;
/// 会话失效（踢下线、登出、改密、停用或过期）。
pub const CLOSE_SESSION_INVALID: u16 = 4002;
/// 权限快照变更。
pub const CLOSE_PERMISSIONS_CHANGED: u16 = 4003;
/// 慢消费者（发送队列积压超限）。
pub const CLOSE_SLOW_CONSUMER: u16 = 4004;

/// 帧关联 ID 最大长度。
pub const MAX_FRAME_ID_LEN: usize = 64;
/// 主题名最大长度。
pub const MAX_TOPIC_LEN: usize = 128;

/// 事件资源引用；只含类型与标识，业务详情走 REST。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventResource {
    /// 资源类型，例如 `notification`。
    pub kind: String,
    /// 资源标识。
    pub id: String,
}

/// 事件信号：`{ type, ts, resource?, data? }`。
///
/// 通知/消息/待办等业务信号只带资源引用，详情经 REST 获取；
/// AI 对话等流式内容在 `data` 中携带结构化增量（字段与类型见 [`crate::realtime::message`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventSignal {
    /// 事件类型，例如 `notify.created`、`chat.delta`。
    #[serde(rename = "type")]
    pub kind: String,
    /// 事件时间（毫秒时间戳）。
    pub ts: i64,
    /// 可选资源引用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<EventResource>,
    /// 可选结构化负载；仅在流式增量等必要场景携带，业务详情仍以 REST 为准。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl EventSignal {
    /// 构造不带资源引用与负载的事件信号。
    pub fn new(kind: impl Into<String>, ts: i64) -> Self {
        Self {
            kind: kind.into(),
            ts,
            resource: None,
            data: None,
        }
    }

    /// 附加资源引用。
    pub fn with_resource(mut self, kind: impl Into<String>, id: impl Into<String>) -> Self {
        self.resource = Some(EventResource {
            kind: kind.into(),
            id: id.into(),
        });
        self
    }

    /// 附加结构化负载（JSON 对象）。
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

/// 客户端帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientFrame {
    /// 订阅主题；`cursor` 为空表示从当前时刻开始。
    Subscribe {
        /// 帧关联 ID。
        id: String,
        /// 主题名。
        topic: String,
        /// 续传游标。
        cursor: Option<String>,
    },
    /// 取消订阅。
    Unsubscribe {
        /// 帧关联 ID。
        id: String,
        /// 主题名。
        topic: String,
    },
}

/// 客户端帧解析失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// 无法定位关联 ID 或 JSON 非法，只能以策略违规关闭连接。
    Fatal(&'static str),
    /// 可关联到帧 ID 的参数错误，以统一错误信封回复。
    Invalid {
        /// 帧关联 ID。
        id: String,
        /// 结构化原因。
        reason: &'static str,
    },
}

/// 解析客户端文本帧。
pub fn parse_client_frame(text: &str) -> Result<ClientFrame, FrameError> {
    let value: Value = serde_json::from_str(text).map_err(|_| FrameError::Fatal("invalid_json"))?;
    let Some(object) = value.as_object() else {
        return Err(FrameError::Fatal("invalid_frame"));
    };
    let id = match object.get("id") {
        Some(Value::String(id))
            if !id.is_empty()
                && id.len() <= MAX_FRAME_ID_LEN
                && !id.chars().any(char::is_control) =>
        {
            id.clone()
        }
        _ => return Err(FrameError::Fatal("invalid_frame_id")),
    };
    let version_ok = matches!(
        object.get("v"),
        Some(Value::Number(number)) if number.as_u64() == Some(u64::from(PROTOCOL_VERSION))
    );
    if !version_ok {
        return Err(FrameError::Invalid {
            id,
            reason: "unsupported_version",
        });
    }
    let kind = match object.get("type") {
        Some(Value::String(kind)) => kind.as_str(),
        _ => {
            return Err(FrameError::Invalid {
                id,
                reason: "missing_type",
            });
        }
    };
    match kind {
        "subscribe" => {
            ensure_keys(object, &["v", "type", "id", "topic", "cursor"]).map_err(|reason| {
                FrameError::Invalid {
                    id: id.clone(),
                    reason,
                }
            })?;
            let topic = frame_topic(object).map_err(|reason| FrameError::Invalid {
                id: id.clone(),
                reason,
            })?;
            let cursor = match object.get("cursor") {
                None | Some(Value::Null) => None,
                Some(Value::String(cursor)) if cursor.is_empty() => None,
                Some(Value::String(cursor)) => Some(cursor.clone()),
                Some(_) => {
                    return Err(FrameError::Invalid {
                        id,
                        reason: "invalid_cursor",
                    });
                }
            };
            Ok(ClientFrame::Subscribe { id, topic, cursor })
        }
        "unsubscribe" => {
            ensure_keys(object, &["v", "type", "id", "topic"]).map_err(|reason| {
                FrameError::Invalid {
                    id: id.clone(),
                    reason,
                }
            })?;
            let topic = frame_topic(object).map_err(|reason| FrameError::Invalid {
                id: id.clone(),
                reason,
            })?;
            Ok(ClientFrame::Unsubscribe { id, topic })
        }
        _ => Err(FrameError::Invalid {
            id,
            reason: "unknown_type",
        }),
    }
}

/// 仅接受协议已知字段，避免客户端拼写错误被静默忽略。
fn ensure_keys(object: &Map<String, Value>, allowed: &[&str]) -> Result<(), &'static str> {
    let unknown = object.keys().any(|key| !allowed.contains(&key.as_str()));
    if unknown {
        return Err("unknown_field");
    }
    Ok(())
}

/// 提取并做基础校验的主题名。
fn frame_topic(object: &Map<String, Value>) -> Result<String, &'static str> {
    match object.get("topic") {
        Some(Value::String(topic))
            if !topic.is_empty()
                && topic.len() <= MAX_TOPIC_LEN
                && !topic.chars().any(char::is_whitespace) =>
        {
            Ok(topic.clone())
        }
        _ => Err("invalid_topic"),
    }
}

/// 服务端回复帧。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyFrame {
    /// 协议版本。
    pub v: u8,
    /// 固定为 `reply`。
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// 关联的客户端帧 ID。
    pub reply_to: String,
    /// 是否成功。
    pub ok: bool,
    /// 成功时的业务数据；无数据时省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// 失败时的统一错误信封。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorEnvelope>,
}

impl ReplyFrame {
    /// 构造成功回复。
    pub fn ok(reply_to: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "reply",
            reply_to: reply_to.into(),
            ok: true,
            data,
            error: None,
        }
    }

    /// 构造失败回复。
    pub fn error(reply_to: impl Into<String>, error: ErrorEnvelope) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "reply",
            reply_to: reply_to.into(),
            ok: false,
            data: None,
            error: Some(error),
        }
    }
}

/// 服务端事件帧。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventFrame {
    /// 协议版本。
    pub v: u8,
    /// 固定为 `event`。
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// 事件所属主题。
    pub topic: String,
    /// 事件游标（单调递增）。
    pub cursor: String,
    /// 事件信号。
    pub event: EventSignal,
}

impl EventFrame {
    /// 构造事件帧。
    pub fn new(topic: impl Into<String>, cursor: impl Into<String>, event: EventSignal) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            kind: "event",
            topic: topic.into(),
            cursor: cursor.into(),
            event,
        }
    }
}

/// 订阅成功回复的业务数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeReply {
    /// 已订阅主题。
    pub topic: String,
    /// 本次订阅的起始游标；补发事件随后按各自游标推进。
    pub cursor: Option<String>,
    /// 游标是否无法识别或已超出保留窗口。
    pub window_expired: bool,
}

/// 解析 Redis Stream 游标（`<毫秒>-<序号>`）。
pub fn parse_cursor(cursor: &str) -> Option<(u64, u64)> {
    let (millis, sequence) = cursor.split_once('-')?;
    if millis.is_empty()
        || sequence.is_empty()
        || !millis.bytes().all(|byte| byte.is_ascii_digit())
        || !sequence.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((millis.parse().ok()?, sequence.parse().ok()?))
}

/// 候选游标是否严格晚于最近游标；最近游标缺失时只要候选可解析即为真。
pub fn cursor_is_newer(candidate: &str, last: Option<&str>) -> bool {
    let Some(parsed_candidate) = parse_cursor(candidate) else {
        return false;
    };
    let Some(last) = last else {
        return true;
    };
    match parse_cursor(last) {
        Some(parsed_last) => parsed_candidate > parsed_last,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_valid_subscribe_and_unsubscribe_frames() {
        let subscribe = parse_client_frame(
            r#"{"v":1,"type":"subscribe","id":"sub-1","topic":"sys.user","cursor":"1734652800000-0"}"#,
        )
        .expect("合法订阅帧");
        assert_eq!(
            subscribe,
            ClientFrame::Subscribe {
                id: "sub-1".to_owned(),
                topic: "sys.user".to_owned(),
                cursor: Some("1734652800000-0".to_owned()),
            }
        );

        let no_cursor =
            parse_client_frame(r#"{"v":1,"type":"subscribe","id":"sub-2","topic":"sys.user"}"#)
                .expect("缺省游标");
        assert_eq!(
            no_cursor,
            ClientFrame::Subscribe {
                id: "sub-2".to_owned(),
                topic: "sys.user".to_owned(),
                cursor: None,
            }
        );

        let null_cursor = parse_client_frame(
            r#"{"v":1,"type":"subscribe","id":"sub-3","topic":"sys.user","cursor":null}"#,
        )
        .expect("游标为 null");
        assert!(matches!(
            null_cursor,
            ClientFrame::Subscribe { cursor: None, .. }
        ));

        let empty_cursor = parse_client_frame(
            r#"{"v":1,"type":"subscribe","id":"sub-4","topic":"sys.user","cursor":""}"#,
        )
        .expect("空游标按未传处理");
        assert!(matches!(
            empty_cursor,
            ClientFrame::Subscribe { cursor: None, .. }
        ));

        let unsubscribe =
            parse_client_frame(r#"{"v":1,"type":"unsubscribe","id":"un-1","topic":"sys.user"}"#)
                .expect("合法取消订阅帧");
        assert_eq!(
            unsubscribe,
            ClientFrame::Unsubscribe {
                id: "un-1".to_owned(),
                topic: "sys.user".to_owned(),
            }
        );
    }

    #[test]
    fn rejects_malformed_frames_as_fatal() {
        let cases = [
            ("", "invalid_json"),
            ("not-json", "invalid_json"),
            ("[]", "invalid_frame"),
            (
                r#"{"v":1,"type":"subscribe","topic":"sys.user"}"#,
                "invalid_frame_id",
            ),
            (
                r#"{"v":1,"type":"subscribe","id":"","topic":"sys.user"}"#,
                "invalid_frame_id",
            ),
            (
                r#"{"v":1,"type":"subscribe","id":12,"topic":"sys.user"}"#,
                "invalid_frame_id",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(
                parse_client_frame(text),
                Err(FrameError::Fatal(expected)),
                "用例：{text}"
            );
        }
        let long_id = "a".repeat(MAX_FRAME_ID_LEN + 1);
        let text = format!(r#"{{"v":1,"type":"subscribe","id":"{long_id}","topic":"sys.user"}}"#);
        assert_eq!(
            parse_client_frame(&text),
            Err(FrameError::Fatal("invalid_frame_id")),
            "超长关联 ID"
        );
    }

    #[test]
    fn rejects_invalid_frames_with_replyable_errors() {
        let cases = [
            // 版本缺失或不受支持
            (
                r#"{"type":"subscribe","id":"a","topic":"sys.user"}"#,
                "unsupported_version",
            ),
            (
                r#"{"v":2,"type":"subscribe","id":"b","topic":"sys.user"}"#,
                "unsupported_version",
            ),
            // 类型缺失或未知
            (r#"{"v":1,"id":"c","topic":"sys.user"}"#, "missing_type"),
            (
                r#"{"v":1,"type":"call","id":"d","method":"x"}"#,
                "unknown_type",
            ),
            // 主题缺失、空、超长或含空白
            (r#"{"v":1,"type":"subscribe","id":"e"}"#, "invalid_topic"),
            (
                r#"{"v":1,"type":"subscribe","id":"f","topic":""}"#,
                "invalid_topic",
            ),
            (
                r#"{"v":1,"type":"subscribe","id":"g","topic":"sys user"}"#,
                "invalid_topic",
            ),
            // 游标类型非法
            (
                r#"{"v":1,"type":"subscribe","id":"h","topic":"sys.user","cursor":1}"#,
                "invalid_cursor",
            ),
            // 未知字段
            (
                r#"{"v":1,"type":"subscribe","id":"i","topic":"sys.user","extra":1}"#,
                "unknown_field",
            ),
            (
                r#"{"v":1,"type":"unsubscribe","id":"j","topic":"sys.user","cursor":"0-0"}"#,
                "unknown_field",
            ),
        ];
        for (text, expected_reason) in cases {
            match parse_client_frame(text) {
                Err(FrameError::Invalid { id, reason }) => {
                    assert!(!id.is_empty(), "应保留关联 ID：{text}");
                    assert_eq!(reason, expected_reason, "用例：{text}");
                }
                other => panic!("用例 {text} 应返回可回复错误，实际：{other:?}"),
            }
        }

        let long_topic = "a".repeat(MAX_TOPIC_LEN + 1);
        let text = format!(r#"{{"v":1,"type":"subscribe","id":"k","topic":"{long_topic}"}}"#);
        assert!(matches!(
            parse_client_frame(&text),
            Err(FrameError::Invalid {
                reason: "invalid_topic",
                ..
            })
        ));
    }

    #[test]
    fn serializes_reply_and_event_frames_with_version() {
        let reply = ReplyFrame::ok(
            "sub-1",
            Some(
                serde_json::to_value(SubscribeReply {
                    topic: "sys.user".to_owned(),
                    cursor: None,
                    window_expired: false,
                })
                .expect("序列化订阅回复"),
            ),
        );
        let value = serde_json::to_value(&reply).expect("序列化回复帧");
        assert_eq!(
            value,
            json!({
                "v": 1,
                "type": "reply",
                "replyTo": "sub-1",
                "ok": true,
                "data": { "topic": "sys.user", "cursor": null, "windowExpired": false }
            })
        );

        let error = ErrorEnvelope::new(
            lingsense_core::error::ErrorCode::InvalidArguments,
            "参数不合法",
            "req-1",
        )
        .with_details(json!({ "reason": "invalid_topic" }));
        let reply = ReplyFrame::error("bad-1", error);
        let value = serde_json::to_value(&reply).expect("序列化错误回复");
        assert_eq!(value["type"], "reply");
        assert_eq!(value["ok"], false);
        assert!(value.get("data").is_none());
        assert_eq!(value["error"]["code"], 400);
        assert_eq!(value["error"]["error_code"], "invalid_arguments");
        assert_eq!(value["error"]["requestId"], "req-1");
        assert_eq!(value["error"]["details"]["reason"], "invalid_topic");
        assert_eq!(value["error"]["retryable"], true);

        let event = EventFrame::new(
            "sys.user",
            "1734652800000-0",
            EventSignal::new("notify.created", 1_734_652_800_000)
                .with_resource("notification", "42"),
        );
        let value = serde_json::to_value(&event).expect("序列化事件帧");
        assert_eq!(value["v"], 1);
        assert_eq!(value["type"], "event");
        assert_eq!(value["topic"], "sys.user");
        assert_eq!(value["cursor"], "1734652800000-0");
        assert_eq!(value["event"]["type"], "notify.created");
        assert_eq!(value["event"]["ts"], 1_734_652_800_000_i64);
        assert_eq!(value["event"]["resource"]["kind"], "notification");
        assert_eq!(value["event"]["resource"]["id"], "42");
    }

    #[test]
    fn event_signal_omits_missing_resource() {
        let signal = EventSignal::new("notify.created", 10);
        let value = serde_json::to_value(&signal).expect("序列化信号");
        assert_eq!(value, json!({ "type": "notify.created", "ts": 10 }));
    }

    #[test]
    fn event_signal_round_trips_optional_data() {
        let signal = EventSignal::new("chat.delta", 10)
            .with_resource("chat_message", "m-1")
            .with_data(json!({ "conversationId": "c-1", "messageId": "m-1", "delta": "你好" }));
        let value = serde_json::to_value(&signal).expect("序列化信号");
        assert_eq!(value["data"]["delta"], "你好");
        let decoded: EventSignal = serde_json::from_value(value).expect("反序列化信号");
        assert_eq!(decoded, signal);

        let plain = EventSignal::new("notify.created", 10);
        let value = serde_json::to_value(&plain).expect("序列化信号");
        assert!(value.get("data").is_none(), "无负载时不输出 data 字段");
    }

    #[test]
    fn compares_cursors_numerically() {
        assert_eq!(
            parse_cursor("1734652800000-0"),
            Some((1_734_652_800_000, 0))
        );
        for invalid in [
            "",
            "1",
            "1-x",
            "-1-0",
            "1-2-3",
            "abc",
            "18446744073709551616-0",
        ] {
            assert!(parse_cursor(invalid).is_none(), "非法游标：{invalid}");
        }
        assert!(
            cursor_is_newer("10-0", Some("9-0")),
            "应按数值而非字典序比较"
        );
        assert!(!cursor_is_newer("9-0", Some("10-0")));
        assert!(!cursor_is_newer("10-0", Some("10-0")), "相等不算更新");
        assert!(cursor_is_newer("10-1", Some("10-0")));
        assert!(cursor_is_newer("10-0", None));
        assert!(!cursor_is_newer("bad", None));
        assert!(!cursor_is_newer("bad", Some("10-0")));
    }
}
