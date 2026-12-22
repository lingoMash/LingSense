//! 站内消息契约：级别、收件人范围、字段校验与发送结果。
//!
//! 本模块不做任何 IO：字段去空白、长度边界、级别枚举与收件人去重都在这里完成，
//! 收件人是否存在、是否属于当前工作区并处于启用状态由存储层在事务内校验。

use std::collections::HashSet;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::id::SnowflakeId;

/// 标题最大字符数（按 Unicode 字符计，与数据库 `char_length` 一致）。
pub const MESSAGE_TITLE_MAX_CHARS: usize = 200;
/// 正文最大字符数（按 Unicode 字符计，与数据库 `char_length` 一致）。
pub const MESSAGE_CONTENT_MAX_CHARS: usize = 10_000;

/// 消息级别。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageLevel {
    /// 普通信息。
    #[default]
    Info,
    /// 成功提示。
    Success,
    /// 警告提示。
    Warning,
    /// 错误提示。
    Error,
}

impl MessageLevel {
    /// 数据库与接口使用的稳定字面值。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    /// 解析级别字面值；仅接受四个枚举值。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "info" => Some(Self::Info),
            "success" => Some(Self::Success),
            "warning" => Some(Self::Warning),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// 统一发送入口的消息类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SendKind {
    /// 站内通知。
    Notification,
    /// 站内消息。
    Message,
    /// 站内待办。
    Todo,
}

impl SendKind {
    /// 接口与审计使用的稳定字面值。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Notification => "notification",
            Self::Message => "message",
            Self::Todo => "todo",
        }
    }

    /// 解析类别字面值；仅接受当前支持的三类。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "notification" => Some(Self::Notification),
            "message" => Some(Self::Message),
            "todo" => Some(Self::Todo),
            _ => None,
        }
    }
}

/// 解析统一发送类别；去除首尾空白后只接受已支持的类别。
pub fn normalize_kind(raw: &str) -> Result<SendKind, MessageValidationError> {
    SendKind::parse(raw.trim()).ok_or(MessageValidationError::InvalidKind)
}

/// 收件人入参（未解析）：全员或用户 ID 字符串数组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipientInput {
    /// 当前工作区全部启用成员。
    All,
    /// 指定的 1..n 个用户 ID 字符串。
    Users(Vec<String>),
}

/// 收件人范围（已解析）：全员或去重后的用户 ID。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageRecipients {
    /// 当前工作区全部启用成员。
    All,
    /// 指定用户；已去重并保留首次出现顺序。
    Users(Vec<SnowflakeId>),
}

/// 校验后的发送消息入参。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendMessageInput {
    /// 收件人范围。
    pub recipients: MessageRecipients,
    /// 去除首尾空白后的标题。
    pub title: String,
    /// 去除首尾空白后的正文。
    pub content: String,
    /// 消息级别；缺省为 `info`。
    pub level: MessageLevel,
}

impl SendMessageInput {
    /// 校验并归一化发送入参。
    ///
    /// - `title` / `content` 去除首尾空白后校验非空与字符数上限；
    /// - `level` 缺省为 `info`，传入时必须为四个枚举值之一；
    /// - 指定用户列表至少 1 个元素，逐个解析雪花 ID 并去重（保留首次顺序）。
    pub fn parse(
        recipients: RecipientInput,
        title: &str,
        content: &str,
        level: Option<&str>,
    ) -> Result<Self, MessageValidationError> {
        let title = normalize_title(title)?;
        let content = normalize_content(content)?;
        let level = normalize_level(level)?;
        let recipients = normalize_recipients(recipients)?;
        Ok(Self {
            recipients,
            title,
            content,
            level,
        })
    }
}

/// 发送结果：按解析后收件人顺序排列的消息 ID 列表与实际投递人数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendMessageResult {
    /// 实际投递人数。
    pub recipient_count: usize,
    /// 与解析后收件人顺序一一对应的消息 ID。
    pub message_ids: Vec<SnowflakeId>,
}

/// 同步消息发送错误；只包含可对外展示的简短说明。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct MessageSendError {
    /// 失败原因。
    pub message: String,
}

impl MessageSendError {
    /// 以说明文本创建错误。
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// 站内消息发送端口；实现必须允许在 Rhai 的阻塞执行线程中调用。
pub trait MessageSender: Send + Sync {
    /// 向指定工作区的收件人发送消息，返回实际投递人数与消息 ID 列表。
    fn send(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        recipients: RecipientInput,
        title: &str,
        content: &str,
        level: Option<&str>,
    ) -> Result<SendMessageResult, MessageSendError>;
}

/// 消息字段与收件人参数校验错误；说明文本可直接展示给脚本调用者。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MessageValidationError {
    /// 标题为空。
    #[error("message title is required")]
    TitleEmpty,
    /// 标题超长。
    #[error("message title must not exceed {MESSAGE_TITLE_MAX_CHARS} characters")]
    TitleTooLong,
    /// 正文为空。
    #[error("message content is required")]
    ContentEmpty,
    /// 正文超长。
    #[error("message content must not exceed {MESSAGE_CONTENT_MAX_CHARS} characters")]
    ContentTooLong,
    /// 级别不在枚举内。
    #[error("message level must be one of: info, success, warning, error")]
    InvalidLevel,
    /// 消息类别不在支持的枚举内。
    #[error("message kind must be one of: notification, message, todo")]
    InvalidKind,
    /// 收件人列表为空。
    #[error("recipients must contain at least one user id")]
    RecipientsEmpty,
    /// 收件人 ID 字符串非法。
    #[error("recipient id is invalid: {0}")]
    InvalidRecipient(String),
}

/// 去除首尾空白并校验标题长度。
pub fn normalize_title(raw: &str) -> Result<String, MessageValidationError> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(MessageValidationError::TitleEmpty);
    }
    if value.chars().count() > MESSAGE_TITLE_MAX_CHARS {
        return Err(MessageValidationError::TitleTooLong);
    }
    Ok(value.to_owned())
}

/// 去除首尾空白并校验正文长度。
pub fn normalize_content(raw: &str) -> Result<String, MessageValidationError> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(MessageValidationError::ContentEmpty);
    }
    if value.chars().count() > MESSAGE_CONTENT_MAX_CHARS {
        return Err(MessageValidationError::ContentTooLong);
    }
    Ok(value.to_owned())
}

/// 解析级别；缺省为 `info`，传入时去除首尾空白后只接受四个枚举值。
pub fn normalize_level(raw: Option<&str>) -> Result<MessageLevel, MessageValidationError> {
    match raw {
        None => Ok(MessageLevel::Info),
        Some(value) => {
            MessageLevel::parse(value.trim()).ok_or(MessageValidationError::InvalidLevel)
        }
    }
}

/// 解析收件人入参：`all` 原样保留；用户列表非空、逐个解析并去重保留首次顺序。
pub fn normalize_recipients(
    recipients: RecipientInput,
) -> Result<MessageRecipients, MessageValidationError> {
    match recipients {
        RecipientInput::All => Ok(MessageRecipients::All),
        RecipientInput::Users(values) => {
            if values.is_empty() {
                return Err(MessageValidationError::RecipientsEmpty);
            }
            let mut seen = HashSet::with_capacity(values.len());
            let mut ids = Vec::with_capacity(values.len());
            for value in values {
                let trimmed = value.trim();
                let id = SnowflakeId::from_str(trimmed)
                    .map_err(|_| MessageValidationError::InvalidRecipient(value.clone()))?;
                if seen.insert(id) {
                    ids.push(id);
                }
            }
            Ok(MessageRecipients::Users(ids))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user_id(raw: i64) -> SnowflakeId {
        SnowflakeId::from(raw)
    }

    #[test]
    fn trims_and_bounds_title() {
        assert_eq!(normalize_title("  通知  ").expect("合法标题"), "通知");
        assert_eq!(
            normalize_title(&"标".repeat(200))
                .expect("200 字符应允许")
                .chars()
                .count(),
            200
        );

        for raw in ["", "   ", "\t\n"] {
            assert_eq!(
                normalize_title(raw),
                Err(MessageValidationError::TitleEmpty),
                "用例：{raw:?}"
            );
        }
        assert_eq!(
            normalize_title(&"a".repeat(201)),
            Err(MessageValidationError::TitleTooLong)
        );
    }

    #[test]
    fn trims_and_bounds_content() {
        assert_eq!(normalize_content("  正文  ").expect("合法正文"), "正文");
        assert_eq!(
            normalize_content(&"文".repeat(10_000))
                .expect("10000 字符应允许")
                .chars()
                .count(),
            10_000
        );

        for raw in ["", "   ", "\n\t"] {
            assert_eq!(
                normalize_content(raw),
                Err(MessageValidationError::ContentEmpty),
                "用例：{raw:?}"
            );
        }
        assert_eq!(
            normalize_content(&"a".repeat(10_001)),
            Err(MessageValidationError::ContentTooLong)
        );
    }

    #[test]
    fn parses_level_enum_with_default_info() {
        assert_eq!(normalize_level(None), Ok(MessageLevel::Info));
        let cases = [
            ("info", MessageLevel::Info),
            ("success", MessageLevel::Success),
            ("warning", MessageLevel::Warning),
            ("error", MessageLevel::Error),
            (" info ", MessageLevel::Info),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize_level(Some(raw)), Ok(expected), "用例：{raw}");
            assert_eq!(expected.as_str(), raw.trim());
        }
        for raw in ["", "fatal", "INFO", "warn"] {
            assert_eq!(
                normalize_level(Some(raw)),
                Err(MessageValidationError::InvalidLevel),
                "用例：{raw}"
            );
        }
    }

    #[test]
    fn parses_recipients_all_and_deduplicates_users() {
        assert_eq!(
            normalize_recipients(RecipientInput::All),
            Ok(MessageRecipients::All)
        );
        assert_eq!(
            normalize_recipients(RecipientInput::Users(Vec::new())),
            Err(MessageValidationError::RecipientsEmpty)
        );

        let parsed = normalize_recipients(RecipientInput::Users(vec![
            " 30 ".to_owned(),
            "10".to_owned(),
            "30".to_owned(),
            "20".to_owned(),
            "10".to_owned(),
        ]))
        .expect("合法用户列表");
        assert_eq!(
            parsed,
            MessageRecipients::Users(vec![user_id(30), user_id(10), user_id(20)]),
            "应按首次出现顺序去重"
        );

        for raw in ["", "abc", "0", "-1", "1.5"] {
            assert_eq!(
                normalize_recipients(RecipientInput::Users(vec![raw.to_owned()])),
                Err(MessageValidationError::InvalidRecipient(raw.to_owned())),
                "用例：{raw:?}"
            );
        }
    }

    #[test]
    fn parses_supported_send_kinds() {
        let cases = [
            ("notification", SendKind::Notification),
            ("message", SendKind::Message),
            (" message ", SendKind::Message),
            ("todo", SendKind::Todo),
            (" todo ", SendKind::Todo),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize_kind(raw), Ok(expected), "用例：{raw}");
            assert_eq!(expected.as_str(), raw.trim());
        }
        for raw in ["", "notice", "NOTIFICATION", "bogus"] {
            assert_eq!(
                normalize_kind(raw),
                Err(MessageValidationError::InvalidKind),
                "用例：{raw}"
            );
        }
        let encoded = serde_json::to_string(&SendKind::Notification).expect("序列化失败");
        assert_eq!(encoded, "\"notification\"");
        let encoded = serde_json::to_string(&SendKind::Todo).expect("序列化失败");
        assert_eq!(encoded, "\"todo\"");
    }

    #[test]
    fn parses_send_input_with_defaults_and_errors() {
        let input = SendMessageInput::parse(
            RecipientInput::Users(vec!["7".to_owned(), "7".to_owned()]),
            "  标题  ",
            "  正文  ",
            None,
        )
        .expect("合法发送入参");
        assert_eq!(input.title, "标题");
        assert_eq!(input.content, "正文");
        assert_eq!(input.level, MessageLevel::Info);
        assert_eq!(input.recipients, MessageRecipients::Users(vec![user_id(7)]));

        let cases = [
            (
                SendMessageInput::parse(RecipientInput::All, " ", "正文", None),
                Err(MessageValidationError::TitleEmpty),
            ),
            (
                SendMessageInput::parse(RecipientInput::All, "标题", " ", None),
                Err(MessageValidationError::ContentEmpty),
            ),
            (
                SendMessageInput::parse(RecipientInput::All, "标题", "正文", Some("fatal")),
                Err(MessageValidationError::InvalidLevel),
            ),
            (
                SendMessageInput::parse(RecipientInput::Users(vec![]), "标题", "正文", None),
                Err(MessageValidationError::RecipientsEmpty),
            ),
        ];
        for (actual, expected) in cases {
            assert_eq!(actual, expected);
        }
    }
}
