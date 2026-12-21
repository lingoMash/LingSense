//! 主题解析与订阅授权。
//!
//! - `sys.user`：个人主题，免权限码；只接收当前用户自己的事件。
//! - 平台主题：代码内注册表「主题名 → 权限码」，首期注册表为空。
//! - 脚本主题：只接受命名空间 `script:{脚本ID}:*`，需持有等于脚本 ID 的权限码。

use lingsense_auth::{Principal, ToolCode};

/// 个人主题名。
pub const SYS_USER_TOPIC: &str = "sys.user";
/// 平台主题注册表：主题名 → 所需权限码；首期为空。
pub const PLATFORM_TOPICS: &[(&str, &str)] = &[];
/// 主题名最大长度。
const MAX_TOPIC_LEN: usize = 128;

/// 解析并授权通过的主题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Topic {
    /// 个人主题。
    User,
    /// 平台主题。
    Platform {
        /// 主题名。
        name: String,
        /// 所需权限码。
        permission: ToolCode,
    },
    /// 脚本命名空间。
    Script {
        /// 脚本 ID。
        script_id: String,
    },
}

/// 主题解析失败原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopicError {
    /// 主题格式非法。
    InvalidName,
    /// 平台主题未注册。
    Unknown {
        /// 原始主题名。
        topic: String,
    },
    /// 缺少主题所需权限码。
    Forbidden {
        /// 缺失的权限码。
        tool: String,
    },
}

/// 解析主题并按当前主体授权。
pub fn resolve_topic(raw: &str, principal: &Principal) -> Result<Topic, TopicError> {
    resolve_with_registry(raw, principal, PLATFORM_TOPICS)
}

/// 按指定平台注册表解析与授权；供测试覆盖注册表分支。
fn resolve_with_registry(
    raw: &str,
    principal: &Principal,
    registry: &[(&str, &str)],
) -> Result<Topic, TopicError> {
    if raw == SYS_USER_TOPIC {
        return Ok(Topic::User);
    }
    if let Some(rest) = raw.strip_prefix("script:") {
        let Some(script_id) = rest.strip_suffix(":*") else {
            return Err(TopicError::InvalidName);
        };
        if script_id.is_empty() || script_id.contains(':') {
            return Err(TopicError::InvalidName);
        }
        let tool = ToolCode::for_script(script_id).map_err(|_| TopicError::InvalidName)?;
        if principal.has_tool(&tool) {
            return Ok(Topic::Script {
                script_id: script_id.to_owned(),
            });
        }
        return Err(TopicError::Forbidden {
            tool: script_id.to_owned(),
        });
    }
    if !valid_platform_name(raw) {
        return Err(TopicError::InvalidName);
    }
    let Some((_, permission)) = registry.iter().find(|(name, _)| *name == raw) else {
        return Err(TopicError::Unknown {
            topic: raw.to_owned(),
        });
    };
    let permission = ToolCode::parse(*permission).map_err(|_| TopicError::Unknown {
        topic: raw.to_owned(),
    })?;
    if principal.has_tool(&permission) {
        Ok(Topic::Platform {
            name: raw.to_owned(),
            permission,
        })
    } else {
        Err(TopicError::Forbidden {
            tool: permission.as_str().to_owned(),
        })
    }
}

/// 校验主题名语法（不做授权判定）；用于取消订阅等无需授权的场景。
pub fn valid_topic_syntax(raw: &str) -> bool {
    if raw == SYS_USER_TOPIC {
        return true;
    }
    if let Some(rest) = raw.strip_prefix("script:") {
        let Some(script_id) = rest.strip_suffix(":*") else {
            return false;
        };
        return !script_id.is_empty()
            && !script_id.contains(':')
            && ToolCode::for_script(script_id).is_ok();
    }
    valid_platform_name(raw)
}

/// 校验平台主题名：小写字母开头，由小写字母、数字、`_`、`-` 与 `.` 组成，
/// 点分段不得为空；长度 `1..=128`。
pub fn valid_platform_name(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > MAX_TOPIC_LEN {
        return false;
    }
    let mut first = true;
    let mut segment_empty = true;
    for byte in raw.bytes() {
        if byte == b'.' {
            if segment_empty {
                return false;
            }
            segment_empty = true;
            first = false;
            continue;
        }
        let allowed = if first {
            byte.is_ascii_lowercase()
        } else {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        };
        if !allowed {
            return false;
        }
        first = false;
        segment_empty = false;
    }
    !segment_empty
}

#[cfg(test)]
mod tests {
    use lingsense_auth::{Subject, ToolCodeSet, UserVisibility};
    use lingsense_core::id::SnowflakeId;

    use super::*;

    fn principal(tools: &[&str]) -> Principal {
        let permissions = tools
            .iter()
            .map(|tool| ToolCode::parse(*tool).expect("合法权限码"))
            .collect::<ToolCodeSet>();
        Principal::new(
            Subject::User {
                id: SnowflakeId::from(7),
                username: "tester".to_owned(),
                nickname: "测试用户".to_owned(),
                email: None,
            },
            SnowflakeId::from(1),
            Vec::new(),
            Vec::new(),
            permissions,
            UserVisibility::all(),
            false,
            None,
            1,
            SnowflakeId::from(99),
            "token-hash".to_owned(),
            i64::MAX,
        )
    }

    #[test]
    fn personal_topic_is_always_allowed() {
        let user = principal(&[]);
        assert_eq!(resolve_topic("sys.user", &user), Ok(Topic::User));
    }

    #[test]
    fn rejects_invalid_topic_names() {
        let user = principal(&[]);
        let cases = [
            "",
            " ",
            "sys.user ",
            "SYS.USER",
            "sys..user",
            ".sys.user",
            "sys.user.",
            "sys.user/extra",
            "系统通知",
            "script:",
            "script::*",
            "script:demo_sched",
            "script:demo_sched:sub",
            "script:demo_sched:*:extra",
            "script:sys_user_update:*",
            "script:BadCase:*",
            "script:demo.*",
        ];
        for raw in cases {
            assert_eq!(
                resolve_topic(raw, &user),
                Err(TopicError::InvalidName),
                "用例：{raw:?}"
            );
        }
        let overlong = "a".repeat(MAX_TOPIC_LEN + 1);
        assert_eq!(
            resolve_topic(&overlong, &user),
            Err(TopicError::InvalidName)
        );
    }

    #[test]
    fn rejects_unregistered_platform_topics() {
        let user = principal(&["sys_notice_read"]);
        for raw in ["notify.created", "sys.unknown", "sys.user.extra"] {
            assert_eq!(
                resolve_topic(raw, &user),
                Err(TopicError::Unknown {
                    topic: raw.to_owned()
                }),
                "未注册主题应拒绝：{raw}"
            );
        }
    }

    #[test]
    fn platform_registry_checks_permission_code() {
        let registry = [("sys.notice", "sys_notice_read")];
        let allowed = principal(&["sys_notice_read"]);
        assert_eq!(
            resolve_with_registry("sys.notice", &allowed, &registry),
            Ok(Topic::Platform {
                name: "sys.notice".to_owned(),
                permission: ToolCode::parse("sys_notice_read").expect("合法权限码"),
            })
        );
        let denied = principal(&[]);
        assert_eq!(
            resolve_with_registry("sys.notice", &denied, &registry),
            Err(TopicError::Forbidden {
                tool: "sys_notice_read".to_owned()
            })
        );
    }

    #[test]
    fn script_namespace_requires_script_permission() {
        let allowed = principal(&["demo_sched"]);
        assert_eq!(
            resolve_topic("script:demo_sched:*", &allowed),
            Ok(Topic::Script {
                script_id: "demo_sched".to_owned()
            })
        );
        let denied = principal(&["other_script"]);
        assert_eq!(
            resolve_topic("script:demo_sched:*", &denied),
            Err(TopicError::Forbidden {
                tool: "demo_sched".to_owned()
            })
        );
        let super_admin = Principal::new(
            Subject::User {
                id: SnowflakeId::from(7),
                username: "root".to_owned(),
                nickname: "超管".to_owned(),
                email: None,
            },
            SnowflakeId::from(1),
            Vec::new(),
            Vec::new(),
            ToolCodeSet::empty(),
            UserVisibility::all(),
            true,
            None,
            1,
            SnowflakeId::from(99),
            "token-hash".to_owned(),
            i64::MAX,
        );
        assert_eq!(
            resolve_topic("script:demo_sched:*", &super_admin),
            Ok(Topic::Script {
                script_id: "demo_sched".to_owned()
            })
        );
    }
}
