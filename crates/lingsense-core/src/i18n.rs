//! 后端文案国际化：语言协商与面向调用方的固定文案。
//!
//! 只有 HTTP 错误信封的 `message` 按请求语言渲染；日志、启动错误、就绪细节与
//! 指标 HELP 面向运维与日志系统，统一英文，不做运行时本地化。

use crate::error::ErrorCode;

/// 支持的语言；默认 zh-CN（AGENTS 10-i18n-time）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Locale {
    /// 简体中文。
    #[default]
    ZhCn,
    /// 美式英语。
    EnUs,
}

impl Locale {
    /// 按 `Accept-Language` 协商语言。
    ///
    /// 取 q 值最高的受支持语言，同权重时保持请求头顺序；缺失、全不支持或 q=0
    /// 时回退默认语言。
    pub fn from_accept_language(header: Option<&str>) -> Self {
        let Some(header) = header else {
            return Self::default();
        };

        let mut candidates = Vec::new();
        for (index, item) in header.split(',').enumerate() {
            let mut parts = item.split(';');
            let tag = parts.next().unwrap_or_default().trim();
            let quality = parts
                .find_map(|param| {
                    param
                        .trim()
                        .strip_prefix("q=")
                        .and_then(|value| value.parse::<f32>().ok())
                })
                .unwrap_or(1.0);
            if quality <= 0.0 {
                continue;
            }
            if let Some(locale) = Self::from_tag(tag) {
                candidates.push((quality, index, locale));
            }
        }

        candidates.sort_by(|left, right| right.0.total_cmp(&left.0).then(left.1.cmp(&right.1)));
        candidates
            .first()
            .map(|(_, _, locale)| *locale)
            .unwrap_or_default()
    }

    /// 由语言标签解析主语言；只接受 zh 与 en。
    fn from_tag(tag: &str) -> Option<Self> {
        match tag.split('-').next()?.to_ascii_lowercase().as_str() {
            "zh" => Some(Self::ZhCn),
            "en" => Some(Self::EnUs),
            _ => None,
        }
    }

    /// 错误码对应的对外文案。
    pub fn error_message(self, code: ErrorCode) -> &'static str {
        match code {
            ErrorCode::InvalidArguments => self.pick("请求参数不合法", "Invalid request arguments"),
            ErrorCode::PayloadTooLarge => self.pick(
                "请求内容超过大小上限",
                "Request payload exceeds the size limit",
            ),
            ErrorCode::Unauthorized => self.pick("未认证", "Authentication required"),
            ErrorCode::InvalidCredentials => {
                self.pick("用户名或密码错误", "Invalid username or password")
            }
            ErrorCode::Forbidden => self.pick("无权限执行该操作", "Permission denied"),
            ErrorCode::AccountDisabled => self.pick("账号已停用", "Account disabled"),
            ErrorCode::NotFound => self.pick("资源不存在", "Resource not found"),
            ErrorCode::MethodNotAllowed => self.pick("请求方法不受支持", "Method not allowed"),
            ErrorCode::Conflict => self.pick("状态冲突", "Conflict"),
            ErrorCode::RateLimited => self.pick("请求过于频繁", "Too many requests"),
            ErrorCode::QuotaExceeded => self.pick("配额已耗尽", "Quota exceeded"),
            ErrorCode::BudgetExceeded => self.pick("预算已耗尽", "Budget exceeded"),
            ErrorCode::ApprovalRequired => self.pick("需要人工审批", "Approval required"),
            ErrorCode::ApprovalExpired => self.pick("审批已过期", "Approval expired"),
            ErrorCode::RunCanceled => self.pick("run 已取消", "Run canceled"),
            ErrorCode::UpstreamError => self.pick("上游服务错误", "Upstream service error"),
            ErrorCode::ToolError => self.pick("工具执行失败", "Tool execution failed"),
            ErrorCode::Internal => self.pick("服务内部错误", "Internal server error"),
        }
    }

    /// 按语言二选一。
    fn pick(self, zh_cn: &'static str, en_us: &'static str) -> &'static str {
        match self {
            Self::ZhCn => zh_cn,
            Self::EnUs => en_us,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiates_supported_locales_by_quality() {
        let cases = [
            (None, Locale::ZhCn),
            (Some(""), Locale::ZhCn),
            (Some("en-US"), Locale::EnUs),
            (Some("zh-CN"), Locale::ZhCn),
            (Some("en-US,en;q=0.9,zh-CN;q=0.8"), Locale::EnUs),
            (Some("zh-CN,zh;q=0.9,en;q=0.8"), Locale::ZhCn),
            (Some("en;q=0.5, zh;q=0.9"), Locale::ZhCn),
            (Some("zh-Hans-CN"), Locale::ZhCn),
            (Some("EN-us"), Locale::EnUs),
            (Some("fr-FR,de;q=0.8"), Locale::ZhCn),
            (Some("en-US;q=0"), Locale::ZhCn),
            (Some("*"), Locale::ZhCn),
        ];

        for (header, expected) in cases {
            assert_eq!(
                Locale::from_accept_language(header),
                expected,
                "用例：{header:?}"
            );
        }
    }

    #[test]
    fn every_error_code_has_bilingual_text() {
        let codes = [
            ErrorCode::InvalidArguments,
            ErrorCode::PayloadTooLarge,
            ErrorCode::Unauthorized,
            ErrorCode::InvalidCredentials,
            ErrorCode::Forbidden,
            ErrorCode::AccountDisabled,
            ErrorCode::NotFound,
            ErrorCode::MethodNotAllowed,
            ErrorCode::Conflict,
            ErrorCode::RateLimited,
            ErrorCode::QuotaExceeded,
            ErrorCode::BudgetExceeded,
            ErrorCode::ApprovalRequired,
            ErrorCode::ApprovalExpired,
            ErrorCode::RunCanceled,
            ErrorCode::UpstreamError,
            ErrorCode::ToolError,
            ErrorCode::Internal,
        ];

        for code in codes {
            let zh = Locale::ZhCn.error_message(code);
            let en = Locale::EnUs.error_message(code);
            assert!(!zh.is_empty(), "缺少中文文案：{code:?}");
            assert!(!en.is_empty(), "缺少英文文案：{code:?}");
            assert_ne!(zh, en, "中英文案不应相同：{code:?}");
        }
    }
}
