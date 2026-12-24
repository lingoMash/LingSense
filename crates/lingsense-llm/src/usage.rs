//! Token 用量结构、合计与上游未回传时的文本估算。
//!
//! 上游返回的用量为准确值（`estimated = false`）；未回传时由调用方以估算值兜底
//! （`estimated = true`），避免把 0 当作真实用量。

/// 一次模型调用的 Token 用量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenUsage {
    /// 输入 Token 数。
    pub input_tokens: u64,
    /// 输出 Token 数。
    pub output_tokens: u64,
    /// 是否为估算值；上游未回传用量时为 `true`。
    pub estimated: bool,
}

impl TokenUsage {
    /// 输入与输出之和；饱和加法避免溢出回绕。
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    /// 由输入与输出文本估算用量，标记为估算值。
    pub fn estimated_from_text(prompt: &str, output: &str) -> Self {
        Self {
            input_tokens: estimate_tokens(prompt),
            output_tokens: estimate_tokens(output),
            estimated: true,
        }
    }
}

/// 估算文本 Token 数：CJK 字符按 1 Token，其他非空白字符按 4 字符 1 Token，向上取整。
pub fn estimate_tokens(text: &str) -> u64 {
    let mut units = 0u64;
    for ch in text.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if is_cjk(ch) {
            units += 4;
        } else {
            units += 1;
        }
    }
    units.div_ceil(4)
}

/// 是否为按单字计入 Token 的 CJK 字符（汉字、假名、韩文音节）。
fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_cjk_and_latin_text() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("   "), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("你好"), 2);
        assert_eq!(estimate_tokens("你好 abcd"), 3);
    }

    #[test]
    fn sums_usage_with_saturation() {
        let usage = TokenUsage {
            input_tokens: 7,
            output_tokens: 2,
            estimated: false,
        };
        assert_eq!(usage.total_tokens(), 9);

        let estimated = TokenUsage::estimated_from_text("你好", "hello world");
        assert_eq!(estimated.input_tokens, 2);
        assert_eq!(estimated.output_tokens, 3);
        assert!(estimated.estimated);
        assert_eq!(estimated.total_tokens(), 5);

        let saturated = TokenUsage {
            input_tokens: u64::MAX,
            output_tokens: 1,
            estimated: false,
        };
        assert_eq!(saturated.total_tokens(), u64::MAX);
    }
}
