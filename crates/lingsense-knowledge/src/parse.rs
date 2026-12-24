//! 纯文本与本地可读表格解析：把 md / txt / csv / srt / vtt 转为可切片的纯文本。
//!
//! 识别类文件不在这里解析：入库流水线把复杂文档与表格（pdf / docx / pptx / xlsx / xls）交给外部
//! 文档解析模型，图片交给文档解析模型或视觉对话模型，音视频只经语音识别模型转写。
//! 解析函数均为同步阻塞实现，由调用方放入阻塞线程池并捕获 panic。

use crate::error::KnowledgeError;

/// 文档类别：决定入库时走本地纯文本解析、外部文档解析、视觉对话模型还是语音识别模型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    /// 文本文档（md / txt / pdf / docx / pptx / srt / vtt）。
    Document,
    /// 表格（csv / xlsx / xls）。
    Table,
    /// 图片（png / jpg / jpeg / webp / gif）。
    Image,
    /// 音视频（mp3 / wav / m4a / aac / flac / ogg / opus / mp4 / mov / mkv / webm）。
    Media,
}

/// 提取小写扩展名（不带点）；无扩展名或为空时返回 `None`。
pub fn file_extension(file_name: &str) -> Option<String> {
    let (_, extension) = file_name.rsplit_once('.')?;
    let extension = extension.trim().to_ascii_lowercase();
    (!extension.is_empty()).then_some(extension)
}

/// 按扩展名识别文档类别与推断的 MIME 类型；不在支持列表时返回 `None`。
pub fn classify_extension(file_name: &str) -> Option<(DocumentKind, &'static str)> {
    let extension = file_extension(file_name)?;
    match extension.as_str() {
        "md" | "markdown" => Some((DocumentKind::Document, "text/markdown")),
        "txt" => Some((DocumentKind::Document, "text/plain")),
        "pdf" => Some((DocumentKind::Document, "application/pdf")),
        "docx" => Some((
            DocumentKind::Document,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )),
        "pptx" => Some((
            DocumentKind::Document,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        )),
        "srt" => Some((DocumentKind::Document, "application/x-subrip")),
        "vtt" => Some((DocumentKind::Document, "text/vtt")),
        "csv" => Some((DocumentKind::Table, "text/csv")),
        "xlsx" => Some((
            DocumentKind::Table,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )),
        "xls" => Some((DocumentKind::Table, "application/vnd.ms-excel")),
        "png" => Some((DocumentKind::Image, "image/png")),
        "jpg" | "jpeg" => Some((DocumentKind::Image, "image/jpeg")),
        "webp" => Some((DocumentKind::Image, "image/webp")),
        "gif" => Some((DocumentKind::Image, "image/gif")),
        "mp3" | "mpga" | "mpeg" => Some((DocumentKind::Media, "audio/mpeg")),
        "wav" => Some((DocumentKind::Media, "audio/wav")),
        "m4a" => Some((DocumentKind::Media, "audio/mp4")),
        "aac" => Some((DocumentKind::Media, "audio/aac")),
        "flac" => Some((DocumentKind::Media, "audio/flac")),
        "ogg" => Some((DocumentKind::Media, "audio/ogg")),
        "opus" => Some((DocumentKind::Media, "audio/opus")),
        "mp4" => Some((DocumentKind::Media, "video/mp4")),
        "mov" => Some((DocumentKind::Media, "video/quicktime")),
        "mkv" => Some((DocumentKind::Media, "video/x-matroska")),
        "webm" => Some((DocumentKind::Media, "video/webm")),
        _ => None,
    }
}

/// 复杂文档与表格（pdf / docx / pptx / xlsx / xls）必须经外部文档解析模型识别，本地不做解析。
pub fn requires_external_parse(kind: DocumentKind, extension: &str) -> bool {
    let extension = extension.trim().to_ascii_lowercase();
    match kind {
        DocumentKind::Document => matches!(extension.as_str(), "pdf" | "docx" | "pptx"),
        DocumentKind::Table => matches!(extension.as_str(), "xlsx" | "xls"),
        DocumentKind::Image | DocumentKind::Media => false,
    }
}

/// 解析本地可读格式（md / txt / srt / vtt / csv）为纯文本；其余格式由模型路径处理。
pub fn parse_document(extension: &str, bytes: &[u8]) -> Result<String, KnowledgeError> {
    match extension.to_ascii_lowercase().as_str() {
        "md" | "markdown" | "txt" => {
            let raw = String::from_utf8_lossy(bytes);
            Ok(clean_text(raw.trim_start_matches('\u{feff}')))
        }
        "srt" | "vtt" => parse_subtitle(bytes),
        "csv" => parse_csv(bytes),
        other => Err(KnowledgeError::Parse(format!(
            "unsupported local document extension: {other}"
        ))),
    }
}

/// 清理文本首尾空白。
fn clean_text(value: &str) -> String {
    value.trim().to_owned()
}

/// 解析 SRT / VTT 字幕：去掉序号、时间轴、样式标签与块标记，保留正文行并折叠连续重复行。
fn parse_subtitle(bytes: &[u8]) -> Result<String, KnowledgeError> {
    let raw = String::from_utf8_lossy(bytes);
    let raw = raw.trim_start_matches('\u{feff}');
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.contains("-->") {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper == "WEBVTT"
            || upper.starts_with("WEBVTT ")
            || upper == "NOTE"
            || upper.starts_with("NOTE ")
            || upper == "STYLE"
            || upper == "REGION"
        {
            continue;
        }
        if line.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let cleaned = strip_subtitle_markup(line);
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            continue;
        }
        if lines.last().map(String::as_str) == Some(cleaned) {
            continue;
        }
        lines.push(cleaned.to_owned());
    }
    if lines.is_empty() {
        return Err(KnowledgeError::Parse(
            "subtitle contains no extractable text".to_owned(),
        ));
    }
    Ok(lines.join("\n"))
}

/// 去掉字幕行内的 `<...>` 标记（如 `<i>`、`<v Speaker>`、`<c.color>`）。
fn strip_subtitle_markup(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut in_tag = false;
    for ch in line.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    output
}

/// 解析 CSV：输出 Markdown 表格（首行作为表头）。
fn parse_csv(bytes: &[u8]) -> Result<String, KnowledgeError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes);
    let mut rows: Vec<Vec<String>> = Vec::new();
    for record in reader.records() {
        let record =
            record.map_err(|error| KnowledgeError::Parse(format!("csv is invalid: {error}")))?;
        let row: Vec<String> = record.iter().map(|cell| cell.trim().to_owned()).collect();
        if row.iter().any(|cell| !cell.is_empty()) {
            rows.push(row);
        }
    }
    if rows.is_empty() {
        return Err(KnowledgeError::Parse(
            "csv contains no extractable content".to_owned(),
        ));
    }
    Ok(markdown_table(&rows))
}

/// 把二维表转为 Markdown 表格；单元格中的 `|` 转义、换行折叠为空格。
fn markdown_table(rows: &[Vec<String>]) -> String {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let mut lines = Vec::with_capacity(rows.len() + 1);
    for (index, row) in rows.iter().enumerate() {
        let cells: Vec<String> = (0..width)
            .map(|column| {
                let value = row.get(column).map(String::as_str).unwrap_or("");
                let escaped = value.replace('|', "\\|").replace(['\n', '\r'], " ");
                if escaped.trim().is_empty() {
                    " ".to_owned()
                } else {
                    escaped
                }
            })
            .collect();
        lines.push(format!("| {} |", cells.join(" | ")));
        if index == 0 {
            lines.push(format!(
                "|{}|",
                (0..width).map(|_| " --- ").collect::<Vec<_>>().join("|")
            ));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_supported_extensions() {
        let cases = [
            ("a.md", Some(DocumentKind::Document)),
            ("a.PDF", Some(DocumentKind::Document)),
            ("a.docx", Some(DocumentKind::Document)),
            ("a.pptx", Some(DocumentKind::Document)),
            ("a.srt", Some(DocumentKind::Document)),
            ("a.vtt", Some(DocumentKind::Document)),
            ("a.csv", Some(DocumentKind::Table)),
            ("a.xlsx", Some(DocumentKind::Table)),
            ("a.png", Some(DocumentKind::Image)),
            ("a.JPEG", Some(DocumentKind::Image)),
            ("a.mp3", Some(DocumentKind::Media)),
            ("a.WAV", Some(DocumentKind::Media)),
            ("a.m4a", Some(DocumentKind::Media)),
            ("a.mp4", Some(DocumentKind::Media)),
            ("a.webm", Some(DocumentKind::Media)),
            ("README", None),
            ("a.exe", None),
        ];
        for (name, expected) in cases {
            assert_eq!(
                classify_extension(name).map(|(kind, _)| kind),
                expected,
                "用例：{name}"
            );
        }
        assert_eq!(
            classify_extension("a.png").map(|(_, mime)| mime),
            Some("image/png")
        );
        assert_eq!(
            classify_extension("a.mp4").map(|(_, mime)| mime),
            Some("video/mp4")
        );
    }

    #[test]
    fn requires_external_parse_only_for_complex_formats() {
        for (extension, kind, expected) in [
            ("pdf", DocumentKind::Document, true),
            ("docx", DocumentKind::Document, true),
            ("pptx", DocumentKind::Document, true),
            ("md", DocumentKind::Document, false),
            ("txt", DocumentKind::Document, false),
            ("srt", DocumentKind::Document, false),
            ("vtt", DocumentKind::Document, false),
            ("xlsx", DocumentKind::Table, true),
            ("xls", DocumentKind::Table, true),
            ("csv", DocumentKind::Table, false),
            ("png", DocumentKind::Image, false),
            ("mp3", DocumentKind::Media, false),
        ] {
            assert_eq!(
                requires_external_parse(kind, extension),
                expected,
                "用例：{extension}"
            );
        }
    }

    #[test]
    fn parses_srt_and_vtt_subtitles() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n第一句\n\n2\n00:00:02,500 --> 00:00:04,000\n<i>第二句</i>\n第二行\n\n3\n00:00:05,000 --> 00:00:06,000\n第二行\n";
        let text = parse_document("srt", srt.as_bytes()).expect("应成功");
        assert_eq!(text, "第一句\n第二句\n第二行");

        let vtt = "\u{feff}WEBVTT\n\nNOTE 备注\n\n00:00:01.000 --> 00:00:02.000\n<v 说话人>你好</v>\n\n00:00:02.500 --> 00:00:03.000\n你好\n";
        let text = parse_document("vtt", vtt.as_bytes()).expect("应成功");
        assert_eq!(text, "你好");

        assert!(matches!(
            parse_document("srt", b"\n\n1\n\n00:00:01,000 --> 00:00:02,000\n\n"),
            Err(KnowledgeError::Parse(_))
        ));
    }

    #[test]
    fn parses_markdown_and_txt() {
        assert_eq!(
            parse_document("md", "\u{feff}# 标题\n\n正文".as_bytes()).expect("应成功"),
            "# 标题\n\n正文"
        );
        assert!(parse_document("txt", b"   ").expect("应成功").is_empty());
    }

    #[test]
    fn parses_csv_into_markdown_table() {
        let text = parse_document("csv", b"name,value\nalpha,1\nbeta|gamma,2\n").expect("应成功");
        assert!(text.contains("| name | value |"));
        assert!(text.contains("| alpha | 1 |"));
        assert!(text.contains("beta\\|gamma"));
    }

    #[test]
    fn rejects_local_parsing_for_model_recognized_and_unsupported_formats() {
        for extension in ["exe", "pdf", "docx", "pptx", "xlsx", "xls"] {
            assert!(
                matches!(
                    parse_document(extension, b"data"),
                    Err(KnowledgeError::Parse(_))
                ),
                "用例：{extension}"
            );
        }
        assert!(matches!(
            parse_document("csv", b"\n\n"),
            Err(KnowledgeError::Parse(_))
        ));
    }

    #[test]
    fn pads_ragged_rows_when_building_markdown_table() {
        let table = markdown_table(&[vec!["a".to_owned(), "b".to_owned()], vec!["c".to_owned()]]);
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "| --- | --- |");
        assert_eq!(lines[2], "| c |   |");
    }
}
