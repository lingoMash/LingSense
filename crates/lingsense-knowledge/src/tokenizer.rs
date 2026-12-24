//! 分词引擎：优先按受控词表最长匹配，未命中部分按 CJK 二元组与字母数字词切分。
//!
//! 受控词表中的标准词与别名在分词时被识别为完整词元；别名归一为标准词，
//! 使入库索引与检索查询在同一受控词表下使用一致的分词口径。

use std::collections::HashMap;

/// 受控词条：标准词与其别名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VocabularyEntry {
    /// 标准词（归一后的词元）。
    pub term: String,
    /// 非标准词 / 别名，分词时映射为标准词。
    pub aliases: Vec<String>,
}

/// 受控词表分词器。
#[derive(Debug, Clone, Default)]
pub struct Vocabulary {
    root: TrieNode,
}

/// 词表前缀树节点；`canonical` 为从根到该节点路径对应的标准词。
#[derive(Debug, Clone, Default)]
struct TrieNode {
    children: HashMap<char, TrieNode>,
    canonical: Option<String>,
}

impl Vocabulary {
    /// 由受控词条构建分词器；忽略空白表面形式，同一表面形式只保留先出现的标准词。
    pub fn new(entries: impl IntoIterator<Item = VocabularyEntry>) -> Self {
        let mut vocabulary = Self::default();
        for entry in entries {
            let term = entry.term.trim().to_owned();
            if term.is_empty() {
                continue;
            }
            let mut surfaces: Vec<&str> = Vec::with_capacity(entry.aliases.len() + 1);
            surfaces.push(term.as_str());
            surfaces.extend(entry.aliases.iter().map(String::as_str));
            for surface in surfaces {
                let surface = surface.trim();
                if surface.is_empty() {
                    continue;
                }
                let mut node = &mut vocabulary.root;
                for ch in surface.chars() {
                    node = node.children.entry(fold_char(ch)).or_default();
                }
                if node.canonical.is_none() {
                    node.canonical = Some(term.clone());
                }
            }
        }
        vocabulary
    }

    /// 是否为空词表。
    pub fn is_empty(&self) -> bool {
        self.root.canonical.is_none() && self.root.children.is_empty()
    }

    /// 分词：词表最长匹配优先；输出归一后的词元序列（保持出现顺序，重复保留）。
    pub fn tokenize(&self, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut tokens = Vec::new();
        let mut gap_start = 0usize;
        let mut index = 0usize;
        while index < chars.len() {
            if let Some((length, canonical)) = self.longest_match(&chars[index..]) {
                tokenize_fallback(&chars[gap_start..index], &mut tokens);
                tokens.push(canonical.to_owned());
                index += length;
                gap_start = index;
            } else {
                index += 1;
            }
        }
        tokenize_fallback(&chars[gap_start..], &mut tokens);
        tokens
    }

    /// 检索查询分词：词元以空格连接，供全文索引检索使用。
    pub fn tokenize_query(&self, query: &str) -> String {
        self.tokenize(query).join(" ")
    }

    /// 从给定位置寻找词表最长匹配，返回匹配字符数与标准词。
    fn longest_match(&self, rest: &[char]) -> Option<(usize, &str)> {
        let mut node = &self.root;
        let mut best: Option<(usize, &str)> = None;
        for (offset, ch) in rest.iter().enumerate() {
            let Some(next) = node.children.get(&fold_char(*ch)) else {
                break;
            };
            node = next;
            if let Some(canonical) = node.canonical.as_deref() {
                best = Some((offset + 1, canonical));
            }
        }
        best
    }
}

/// 对未命中词表的片段按默认规则分词：CJK 连续段输出二元组（单字输出单字），
/// 其他字母数字连续段折叠为小写单词，标点与空白作为分隔符丢弃。
fn tokenize_fallback(chars: &[char], tokens: &mut Vec<String>) {
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if is_cjk(ch) {
            let start = index;
            while index < chars.len() && is_cjk(chars[index]) {
                index += 1;
            }
            let run = &chars[start..index];
            if run.len() == 1 {
                tokens.push(run[0].to_string());
            } else {
                for window in run.windows(2) {
                    tokens.push(window.iter().collect());
                }
            }
        } else if is_word_char(ch) {
            let start = index;
            while index < chars.len() && is_word_char(chars[index]) {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            tokens.push(word.to_lowercase());
        } else {
            index += 1;
        }
    }
}

/// 字母数字词字符：非 CJK 的字母数字或下划线。
fn is_word_char(ch: char) -> bool {
    !is_cjk(ch) && (ch.is_alphanumeric() || ch == '_')
}

/// 是否 CJK 表意文字 / 假名 / 谚文（按二元组切分的连续段）。
fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

/// 单个字符的大小写折叠（ASCII 快速路径 + Unicode 小写首字符）。
fn fold_char(ch: char) -> char {
    if ch.is_ascii_uppercase() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary(entries: &[(&str, &[&str])]) -> Vocabulary {
        Vocabulary::new(entries.iter().map(|(term, aliases)| VocabularyEntry {
            term: (*term).to_owned(),
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        }))
    }

    #[test]
    fn tokenizes_cjk_bigrams_and_latin_words_without_vocabulary() {
        let vocab = Vocabulary::default();
        assert!(vocab.is_empty());
        assert_eq!(
            vocab.tokenize("知识图谱, Rust 2026!"),
            vec!["知识", "识图", "图谱", "rust", "2026"]
        );
        assert_eq!(vocab.tokenize("中"), vec!["中"]);
        assert!(vocab.tokenize(" ,.!? ").is_empty());
    }

    #[test]
    fn longest_vocabulary_match_wins_and_aliases_normalize_to_term() {
        let vocab = vocabulary(&[
            ("受控词表", &["词表", "controlled vocabulary"]),
            ("知识", &[]),
            ("知识库", &[]),
        ]);
        assert_eq!(
            vocab.tokenize("这是受控词表与词表"),
            vec!["这是", "受控词表", "与", "受控词表"]
        );
        // 最长匹配优先：同时命中「知识」与「知识库」时取更长的「知识库」。
        assert_eq!(vocab.tokenize("知识库"), vec!["知识库"]);
        assert_eq!(vocab.tokenize("知识管理"), vec!["知识", "管理"]);
        // 英文别名不区分大小写，仍归一为标准词。
        assert_eq!(
            vocab.tokenize("Controlled Vocabulary is useful"),
            vec!["受控词表", "is", "useful"]
        );
    }

    #[test]
    fn tokenize_query_joins_canonical_tokens_with_spaces() {
        let vocab = vocabulary(&[("受控词表", &["词表"])]);
        assert_eq!(vocab.tokenize_query("词表 Rust"), "受控词表 rust");
        assert_eq!(vocab.tokenize_query("  "), "");
    }

    #[test]
    fn vocabulary_terms_are_not_broken_into_bigrams() {
        let vocab = vocabulary(&[("知识图谱", &["KG"])]);
        let tokens = vocab.tokenize("知识图谱与kg");
        assert_eq!(tokens, vec!["知识图谱", "与", "知识图谱"]);
        assert!(!tokens.iter().any(|token| token == "识图"));
    }
}
