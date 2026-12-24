//! 文本切片：按段落聚合到目标字符数，超长段落滑动切分并保留重叠。

/// 切片目标字符数（软上限）。
pub const CHUNK_TARGET_CHARS: usize = 800;
/// 超长段落滑动窗口的重叠字符数。
pub const CHUNK_OVERLAP_CHARS: usize = 100;
/// 段落间连接符。
const PARAGRAPH_SEPARATOR: &str = "\n\n";

/// 把文档文本切分为若干切片；空白文本返回空列表。
pub fn chunk_text(text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut segments: Vec<String> = Vec::new();
    let mut paragraph_lines: Vec<&str> = Vec::new();
    for line in trimmed.split('\n') {
        if line.trim().is_empty() {
            flush_paragraph(&mut paragraph_lines, &mut segments);
        } else {
            paragraph_lines.push(line);
        }
    }
    flush_paragraph(&mut paragraph_lines, &mut segments);

    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;
    for segment in segments {
        let segment_chars = segment.chars().count();
        let separator_chars = if current.is_empty() {
            0
        } else {
            PARAGRAPH_SEPARATOR.chars().count()
        };
        if !current.is_empty()
            && current_chars + separator_chars + segment_chars > CHUNK_TARGET_CHARS
        {
            chunks.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        if !current.is_empty() {
            current.push_str(PARAGRAPH_SEPARATOR);
            current_chars += separator_chars;
        }
        current.push_str(&segment);
        current_chars += segment_chars;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// 汇总当前段落为片段；超过目标长度的段落按重叠窗口切分。
fn flush_paragraph(lines: &mut Vec<&str>, segments: &mut Vec<String>) {
    if lines.is_empty() {
        return;
    }
    let paragraph = lines.join("\n");
    lines.clear();
    let paragraph = paragraph.trim();
    if paragraph.is_empty() {
        return;
    }
    let chars: Vec<char> = paragraph.chars().collect();
    if chars.len() <= CHUNK_TARGET_CHARS {
        segments.push(paragraph.to_owned());
        return;
    }
    let step = CHUNK_TARGET_CHARS
        .saturating_sub(CHUNK_OVERLAP_CHARS)
        .max(1);
    let mut start = 0usize;
    loop {
        let end = (start + CHUNK_TARGET_CHARS).min(chars.len());
        segments.push(chars[start..end].iter().collect());
        if end >= chars.len() {
            break;
        }
        start += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_short_paragraphs_within_target() {
        let text = format!("{}\n\n{}", "甲".repeat(300), "乙".repeat(300));
        let chunks = chunk_text(&text);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].contains("\n\n"));
    }

    #[test]
    fn splits_long_paragraph_with_overlap() {
        let text: String = (0..1000)
            .map(|index| char::from_u32(0x4e00 + index % 200).unwrap())
            .collect();
        let chunks = chunk_text(&text);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].chars().count(), CHUNK_TARGET_CHARS);
        assert_eq!(chunks[1].chars().count(), 300);
        let tail: String = chunks[0]
            .chars()
            .rev()
            .take(CHUNK_OVERLAP_CHARS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let head: String = chunks[1].chars().take(CHUNK_OVERLAP_CHARS).collect();
        assert_eq!(tail, head);
    }

    #[test]
    fn drops_blank_text_and_separates_oversized_paragraphs() {
        assert!(chunk_text(" \n\n\t ").is_empty());
        let text = format!(
            "{}\n\n{}\n\n{}",
            "a".repeat(400),
            "b".repeat(400),
            "c".repeat(400)
        );
        let chunks = chunk_text(&text);
        assert_eq!(chunks.len(), 3);
    }

    #[test]
    fn normalizes_windows_line_endings() {
        let chunks = chunk_text("第一行\r\n第二行\r\n\r\n第三段");
        assert_eq!(chunks, vec!["第一行\n第二行\n\n第三段".to_owned()]);
    }
}
