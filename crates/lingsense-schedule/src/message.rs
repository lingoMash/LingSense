//! run 派发队列消息契约。
//!
//! 消息只携带 run 标识（同时作为 `Nats-Msg-Id` 去重键）；执行所需的目标、参数与执行身份
//! 由 run worker 从运行台账读取，避免消息体与台账漂移。

use serde::{Deserialize, Serialize};

use crate::error::ScheduleError;

/// run 派发消息的当前版本。
pub const RUN_DISPATCH_MESSAGE_VERSION: u8 = 1;

/// `runs.queued` 队列消息体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunDispatchMessage {
    /// 消息协议版本，当前固定为 [`RUN_DISPATCH_MESSAGE_VERSION`]。
    pub version: u8,
    /// 运行台账 ID（雪花 ID 字符串；同时作为 `Nats-Msg-Id`）。
    pub run_id: String,
}

impl RunDispatchMessage {
    /// 以当前版本构造消息。
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            version: RUN_DISPATCH_MESSAGE_VERSION,
            run_id: run_id.into(),
        }
    }

    /// 校验版本受支持且 run ID 非空白。
    pub fn validate(&self) -> Result<(), ScheduleError> {
        if self.version != RUN_DISPATCH_MESSAGE_VERSION {
            return Err(ScheduleError::UnsupportedRunMessageVersion {
                found: self.version,
                expected: RUN_DISPATCH_MESSAGE_VERSION,
            });
        }
        if self.run_id.trim().is_empty() {
            return Err(ScheduleError::InvalidRunMessage(
                "runId must not be empty".to_owned(),
            ));
        }
        Ok(())
    }

    /// 编码为 JSON 字节。
    pub fn encode(&self) -> Result<Vec<u8>, ScheduleError> {
        self.validate()?;
        serde_json::to_vec(self)
            .map_err(|error| ScheduleError::InvalidRunMessage(error.to_string()))
    }

    /// 从 JSON 字节解码并校验版本与字段。
    pub fn decode(payload: &[u8]) -> Result<Self, ScheduleError> {
        let message: Self = serde_json::from_slice(payload)
            .map_err(|error| ScheduleError::InvalidRunMessage(error.to_string()))?;
        message.validate()?;
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_wire_shape() {
        let message = RunDispatchMessage::new("123456789");
        let bytes = message.encode().unwrap();
        assert_eq!(bytes, br#"{"version":1,"runId":"123456789"}"#);
        assert_eq!(RunDispatchMessage::decode(&bytes).unwrap(), message);
    }

    #[test]
    fn rejects_version_mismatch_and_empty_run_id() {
        assert_eq!(
            RunDispatchMessage::decode(br#"{"version":2,"runId":"1"}"#),
            Err(ScheduleError::UnsupportedRunMessageVersion {
                found: 2,
                expected: 1,
            })
        );
        assert!(matches!(
            RunDispatchMessage::decode(br#"{"version":1,"runId":""}"#),
            Err(ScheduleError::InvalidRunMessage(_))
        ));
        assert!(matches!(
            RunDispatchMessage::decode(br#"{"version":1,"runId":"   "}"#),
            Err(ScheduleError::InvalidRunMessage(_))
        ));
        let blank = RunDispatchMessage::new(" ");
        assert!(matches!(
            blank.encode(),
            Err(ScheduleError::InvalidRunMessage(_))
        ));
    }

    #[test]
    fn rejects_unknown_fields_and_malformed_payloads() {
        assert!(matches!(
            RunDispatchMessage::decode(br#"{"version":1,"runId":"1","extra":true}"#),
            Err(ScheduleError::InvalidRunMessage(_))
        ));
        assert!(matches!(
            RunDispatchMessage::decode(br#"{"version":1}"#),
            Err(ScheduleError::InvalidRunMessage(_))
        ));
        assert!(matches!(
            RunDispatchMessage::decode(b"not json"),
            Err(ScheduleError::InvalidRunMessage(_))
        ));
    }
}
