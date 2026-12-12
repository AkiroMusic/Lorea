//! Offline material extraction for TXT, DOCX, EPUB, text-layer PDF and HTML
//! (plan §8). No network access, no script execution, no OCR. Every extractor
//! returns immutable blocks with source locators and explicit warnings; an
//! empty result is a failure, never a silent "success with zero characters".
//! DOCX is deliberately reduced to its body text: style, images and table
//! layout are not interpreted, matching TXT-level use.
//! / 离线素材提取：TXT、DOCX、无 DRM EPUB、文本层 PDF 与 HTML（计划 §8）。不联网、
//! 不执行脚本、不做 OCR。每个提取器返回带来源定位与明确警告的不可变块；
//! 空结果视为失败，绝不静默“成功但零字符”。DOCX 只取正文文字，不解释样式、
//! 图片与表格布局，按 TXT 级别使用。

use std::io::Read as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Extraction limits (plan §8.1 defaults plus output/text budgets).
/// / 提取限额（计划 §8.1 默认值加输出/文本预算）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportLimits {
    pub max_bytes: u64,
    pub max_decompressed_bytes: u64,
    pub max_entry_bytes: u64,
    pub max_archive_entries: usize,
    pub max_chars: usize,
    pub max_blocks: usize,
    pub max_pages: usize,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            max_bytes: 100 * 1024 * 1024,
            max_decompressed_bytes: 500 * 1024 * 1024,
            max_entry_bytes: 100 * 1024 * 1024,
            max_archive_entries: 5_000,
            max_chars: 20_000_000,
            max_blocks: 100_000,
            max_pages: 2_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportFormat {
    Txt,
    Docx,
    Epub,
    Pdf,
    Html,
}

impl ImportFormat {
    pub fn from_extension(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "txt" | "text" => Some(Self::Txt),
            "docx" => Some(Self::Docx),
            "epub" => Some(Self::Epub),
            "pdf" => Some(Self::Pdf),
            "html" | "htm" => Some(Self::Html),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Txt => "TXT",
            Self::Docx => "DOCX",
            Self::Epub => "EPUB",
            Self::Pdf => "PDF",
            Self::Html => "HTML",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedBlock {
    pub text: String,
    /// Stable-enough locator such as `char:120`, `epub:3:chapter2.xhtml` or
    /// `pdf:page:4`. / 稳定的来源定位。
    pub locator: String,
    pub ordinal: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractedDocument {
    pub title: String,
    pub blocks: Vec<ExtractedBlock>,
    pub warnings: Vec<String>,
    pub parser_version: String,
    pub character_count: usize,
    pub encoding: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError {
    pub message: String,
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ImportError {}

fn fail(message: impl Into<String>) -> ImportError {
    ImportError {
        message: message.into(),
    }
}

/// The block limit can bind before the character limit when paragraphs are
/// short (100,000 blocks × average paragraph length < max_chars), so the
/// error states both numbers and the workaround.
/// / 段落较短时块数上限会先于字符上限触发（100,000 块 × 平均段长 < max_chars），
/// 报错同时给出两个限额与绕行方式。
fn too_many_blocks(limits: &ImportLimits) -> ImportError {
    fail(format!(
        "too many source blocks (limit {} blocks; short paragraphs make this bind before the {} character limit; split the file) / 分块数量超限（上限 {} 块；平均段落较短时先于 {} 字符上限触发；请拆分文件）",
        limits.max_blocks, limits.max_chars, limits.max_blocks, limits.max_chars
    ))
}

pub const PARSER_VERSION: &str = "lorea-import/1";

/// Extracts one file. The caller has already checked the extension; this
/// performs header, size, encoding and structure validation.
/// / 提取单个文件；调用方已检查扩展名，此处再做文件头、大小、编码与结构校验。
pub fn extract_file(
    path: &Path,
    format: ImportFormat,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    let metadata = std::fs::metadata(path).map_err(|error| fail(error.to_string()))?;
    if metadata.len() > limits.max_bytes {
        return Err(fail(format!(
            "file is {} bytes (limit {})",
            metadata.len(),
            limits.max_bytes
        )));
    }
    let bytes = std::fs::read(path).map_err(|error| fail(error.to_string()))?;
    let title_hint = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("导入素材")
        .to_owned();
    extract_bytes(&bytes, format, &title_hint, limits)
}

/// Extracts from an in-memory byte buffer. / 从内存字节提取。
pub fn extract_bytes(
    bytes: &[u8],
    format: ImportFormat,
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    if bytes.len() as u64 > limits.max_bytes {
        return Err(fail(format!(
            "input is {} bytes (limit {})",
            bytes.len(),
            limits.max_bytes
        )));
    }
    match format {
        ImportFormat::Txt => extract_txt(bytes, title_hint, limits),
        ImportFormat::Docx => extract_docx(bytes, title_hint, limits),
        ImportFormat::Html => extract_html(bytes, title_hint, limits),
        ImportFormat::Epub => extract_epub(bytes, title_hint, limits),
        ImportFormat::Pdf => extract_pdf(bytes, title_hint, limits),
    }
}

/// Extracts pasted/plain HTML text. / 提取粘贴或纯文本 HTML。
pub fn extract_html_str(
    html: &str,
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    extract_html(html.as_bytes(), title_hint, limits)
}

// ---------------------------------------------------------------------------
// TXT
// ---------------------------------------------------------------------------

fn decode_text(bytes: &[u8]) -> (String, Option<String>, Vec<String>) {
    let mut warnings = Vec::new();
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        && let Ok(text) = std::str::from_utf8(&bytes[3..])
    {
        return (text.to_owned(), Some("UTF-8 BOM".to_owned()), warnings);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let text = decode_utf16(&bytes[2..], true);
        warnings.push("按 UTF-16LE BOM 解码 / decoded as UTF-16LE".to_owned());
        return (text, Some("UTF-16LE".to_owned()), warnings);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let text = decode_utf16(&bytes[2..], false);
        warnings.push("按 UTF-16BE BOM 解码 / decoded as UTF-16BE".to_owned());
        return (text, Some("UTF-16BE".to_owned()), warnings);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_owned(), Some("UTF-8".to_owned()), warnings);
    }
    for encoding in [encoding_rs::GB18030, encoding_rs::GBK] {
        let (text, _, had_errors) = encoding.decode(bytes);
        // GBK is only accepted when it decodes cleanly; otherwise the bytes
        // fall through to the lossy "uncertain encoding" branch below, so an
        // arbitrary binary file is never mislabeled as GBK.
        // / GBK 仅在无错解码时采用；否则落到下方“编码无法可靠识别”兜底，
        // 任意的二进制文件不再被误标为 GBK。
        if !had_errors {
            warnings.push(format!(
                "不是合法 UTF-8，按 {} 解码；请预览确认 / decoded as {}; verify the preview",
                encoding.name(),
                encoding.name()
            ));
            return (
                text.into_owned(),
                Some(encoding.name().to_owned()),
                warnings,
            );
        }
    }
    warnings.push("编码无法可靠识别，保留了替换字符 / encoding is uncertain".to_owned());
    (String::from_utf8_lossy(bytes).into_owned(), None, warnings)
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect::<Vec<_>>();
    String::from_utf16_lossy(&units)
}

fn extract_txt(
    bytes: &[u8],
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    let (mut text, encoding, mut warnings) = decode_text(bytes);
    if text.contains('\r') {
        text = text.replace("\r\n", "\n").replace('\r', "\n");
        warnings.push("换行已统一为 LF / line endings normalized to LF".to_owned());
    }
    let character_count = text.chars().count();
    if text.trim().is_empty() {
        return Err(fail("TXT 没有可用文本 / TXT contains no text"));
    }
    if character_count > limits.max_chars {
        return Err(fail(format!(
            "text has {character_count} characters (limit {})",
            limits.max_chars
        )));
    }
    let blocks = paragraph_blocks(&text, "char", limits, true)?;
    Ok(ExtractedDocument {
        title: title_hint.to_owned(),
        blocks,
        warnings,
        parser_version: PARSER_VERSION.to_owned(),
        character_count,
        encoding,
    })
}

/// Trims edge whitespace while keeping U+3000, so Chinese first-line indents
/// survive extraction; a run made only of full-width spaces still counts as
/// blank. / 去除边缘空白但保留 U+3000，段首全角缩进不丢失；仅含全角空格的文本仍视为空白。
fn trim_edges(text: &str) -> &str {
    let trimmed =
        text.trim_matches(|character: char| character.is_whitespace() && character != '\u{3000}');
    if trimmed.chars().all(|character| character == '\u{3000}') {
        ""
    } else {
        trimmed
    }
}

/// Splits on blank lines, or on every newline for TXT, then chunks oversized
/// paragraphs. Locators keep the character offset of each paragraph start.
/// / 按空行分段（TXT 模式下每个换行均为段界），过长段落再切分；定位保留段首字符偏移。
fn paragraph_blocks(
    text: &str,
    locator_prefix: &str,
    limits: &ImportLimits,
    newline_ends_paragraph: bool,
) -> Result<Vec<ExtractedBlock>, ImportError> {
    let mut blocks = Vec::new();
    let mut cursor = 0;
    let mut ordinal = 0;
    let mut paragraph_start = 0;
    // Running character offset of `paragraph_start`, so locators never recount
    // the full prefix. / paragraph_start 的字符偏移运行值，定位无需反复重数前缀。
    let mut paragraph_offset = 0;
    let mut chars_seen = 0;
    let mut has_content = false;
    let mut blank_run = false;
    for (index, character) in text.char_indices() {
        cursor = index + character.len_utf8();
        chars_seen += 1;
        if character == '\n' {
            if newline_ends_paragraph || blank_run {
                let segment = trim_edges(&text[paragraph_start..index]);
                if !segment.is_empty() {
                    push_blocks(
                        &mut blocks,
                        segment,
                        paragraph_offset,
                        locator_prefix,
                        &mut ordinal,
                        limits,
                    )?;
                    has_content = true;
                }
                paragraph_start = cursor;
                paragraph_offset = chars_seen;
                blank_run = false;
            } else {
                blank_run = true;
            }
        } else if !character.is_whitespace() {
            blank_run = false;
        }
        if blocks.len() >= limits.max_blocks {
            return Err(too_many_blocks(limits));
        }
    }
    let segment = trim_edges(&text[paragraph_start..cursor]);
    if !segment.is_empty() {
        push_blocks(
            &mut blocks,
            segment,
            paragraph_offset,
            locator_prefix,
            &mut ordinal,
            limits,
        )?;
        has_content = true;
    }
    if !has_content || blocks.is_empty() {
        return Err(fail("no usable paragraphs / 没有可用段落"));
    }
    Ok(blocks)
}

/// Chunks a paragraph into blocks of at most 4,000 characters. Character
/// counts and prefix offsets are tracked incrementally, so one oversized
/// paragraph cannot degrade into quadratic recounting.
/// / 将段落切成至多 4000 字符的块；字符数与前缀偏移均为增量维护，超长单段不会退化成平方级重数。
fn push_blocks(
    blocks: &mut Vec<ExtractedBlock>,
    segment: &str,
    segment_offset: usize,
    locator_prefix: &str,
    ordinal: &mut usize,
    limits: &ImportLimits,
) -> Result<(), ImportError> {
    const CHUNK_CHARS: usize = 4_000;
    if segment.chars().count() <= CHUNK_CHARS {
        blocks.push(ExtractedBlock {
            text: segment.to_owned(),
            locator: format!("{locator_prefix}:{segment_offset}"),
            ordinal: *ordinal,
        });
        *ordinal += 1;
        return Ok(());
    }
    let mut chunk = String::new();
    let mut chunk_chars = 0;
    let mut chunk_offset = segment_offset;
    for character in segment.chars() {
        chunk.push(character);
        chunk_chars += 1;
        if chunk_chars >= CHUNK_CHARS {
            blocks.push(ExtractedBlock {
                text: chunk.clone(),
                locator: format!("{locator_prefix}:{chunk_offset}"),
                ordinal: *ordinal,
            });
            *ordinal += 1;
            chunk.clear();
            chunk_chars = 0;
            chunk_offset += CHUNK_CHARS;
            if blocks.len() >= limits.max_blocks {
                return Err(too_many_blocks(limits));
            }
        }
    }
    if !chunk.is_empty() {
        blocks.push(ExtractedBlock {
            text: chunk,
            locator: format!("{locator_prefix}:{chunk_offset}"),
            ordinal: *ordinal,
        });
        *ordinal += 1;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------

/// Detects the HTML encoding before parsing: a BOM wins, then valid UTF-8,
/// then a `<meta charset>` declaration, and finally the same GBK chain TXT
/// uses; the honest label replaces html5ever's lossy UTF-8 read and the
/// hardcoded "UTF-8".
/// / 解析前探测 HTML 编码：BOM 优先，其次合法 UTF-8，再次 `<meta charset>` 声明，
/// 最后退回与 TXT 相同的 GBK 链路；返回真实编码标签，替代 html5ever 的有损
/// UTF-8 读取与硬编码的 "UTF-8"。
fn decode_html(bytes: &[u8]) -> (String, Option<String>, Vec<String>) {
    // A BOM outranks every sniffing (HTML spec); decode_text owns those
    // branches. / BOM 优先于一切探测（HTML 规范）；BOM 分支由 decode_text 处理。
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        || bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF])
    {
        return decode_text(bytes);
    }
    // Valid UTF-8 stays UTF-8 even when a stale <meta charset> disagrees:
    // transcoded pages often keep the old declaration, and pasted HTML is
    // already UTF-8. / 合法 UTF-8 保持 UTF-8，即使陈旧的 <meta charset> 与之矛盾：
    // 转码后的页面常保留旧声明，且粘贴 HTML 本就是 UTF-8。
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_owned(), Some("UTF-8".to_owned()), Vec::new());
    }
    // Not valid UTF-8: trust a declared charset (GBK archives usually carry
    // `<meta charset="gbk">`) over blind GBK guessing.
    // / 非合法 UTF-8 时优先采用声明的编码（GBK 存档通常带 `<meta charset="gbk">`），而非盲猜。
    if let Some(label) = html_meta_charset(bytes)
        && let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes())
    {
        let (text, _, had_errors) = encoding.decode(bytes);
        let mut warnings = Vec::new();
        if had_errors {
            warnings.push(format!(
                "按 {} 解码，存在替换字符；请预览确认 / decoded as {} with replacement characters; verify the preview",
                encoding.name(),
                encoding.name()
            ));
        }
        return (
            text.into_owned(),
            Some(encoding.name().to_owned()),
            warnings,
        );
    }
    decode_text(bytes)
}

/// Prescans the first 1024 bytes for `<meta charset>` or an http-equiv
/// Content-Type declaration, ASCII-only like the HTML encoding prescan.
/// / 按 HTML 编码预扫描规则，仅在前 1024 字节内做 ASCII 匹配 `<meta charset>`
/// 或 http-equiv Content-Type 的 charset。
fn html_meta_charset(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(1024)];
    // The lossy UTF-8 conversion never swallows ASCII bytes (they cannot be
    // continuation bytes), so the tag scan stays reliable on GBK input.
    // / 有损 UTF-8 转换不会吞掉 ASCII 字节（ASCII 不可能是续字节），GBK 输入下的标签扫描依然可靠。
    let lower = String::from_utf8_lossy(head).to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(start) = rest.find("<meta") {
        let tag = &rest[start..];
        let tag = tag.split_once('>').map_or(tag, |(tag_body, _)| tag_body);
        if let Some(label) = meta_charset_value(tag) {
            return Some(label);
        }
        rest = &rest[start + "<meta".len()..];
    }
    None
}

/// Reads the charset from one `<meta>` tag: either `charset="…"`, or a
/// `content="text/html; charset=…"` declaration.
/// / 读取单个 `<meta>` 标签的 charset：支持 `charset="…"` 与
/// `content="text/html; charset=…"` 两种写法。
fn meta_charset_value(tag: &str) -> Option<String> {
    let position = tag.find("charset")?;
    let rest = tag[position + "charset".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let value = match rest.chars().next()? {
        quote @ ('"' | '\'') => {
            let end = rest[1..].find(quote)? + 1;
            &rest[1..end]
        }
        // Unquoted values end at whitespace, the tag close, or a quote (the
        // http-equiv `content="… charset=gbk"` form reaches the closing `"`).
        // / 未加引号的值在空白、标签结束或引号处截止（http-equiv 的
        // `content="… charset=gbk"` 形式会碰到收尾的引号）。
        _ => rest
            .split(|character: char| {
                character.is_whitespace() || matches!(character, '>' | '"' | '\'')
            })
            .next()?,
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn extract_html(
    bytes: &[u8],
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    use html5ever::parse_document;
    use html5ever::tendril::TendrilSink as _;
    use markup5ever_rcdom::RcDom;

    // Decode with the detected encoding first; feeding raw bytes to
    // `from_utf8` would silently turn GBK text into U+FFFD garbage.
    // / 先按探测到的编码解码；把原始字节直接交给 `from_utf8` 会把 GBK 文本
    // 静默变成 U+FFFD 乱码。
    let (html, encoding, encoding_warnings) = decode_html(bytes);
    let dom = parse_document(RcDom::default(), Default::default()).one(html.as_str());
    let mut text = ExtractedText::default();
    let mut title = None;
    walk_html(&dom.document, &mut text, &mut title, false);
    let mut warnings = encoding_warnings;
    if !dom.errors.is_empty() {
        let count = dom.errors.len();
        warnings.push(format!(
            "HTML 有 {count} 处结构警告，已尽量提取 / {count} HTML structure warning(s)"
        ));
    }
    let blocks = text.finish("html", limits)?;
    if blocks.is_empty() {
        return Err(fail("HTML 没有可用正文 / HTML contains no usable text"));
    }
    let character_count: usize = blocks.iter().map(|block| block.text.chars().count()).sum();
    Ok(ExtractedDocument {
        title: title
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| title_hint.to_owned()),
        blocks,
        warnings,
        parser_version: PARSER_VERSION.to_owned(),
        character_count,
        encoding,
    })
}

#[derive(Default)]
struct ExtractedText {
    value: String,
}

impl ExtractedText {
    fn newline(&mut self) {
        let trailing = self
            .value
            .chars()
            .rev()
            .take_while(|character| *character == '\n')
            .count();
        if trailing < 2 {
            self.value.push('\n');
            if trailing == 0 {
                self.value.push('\n');
            }
        }
    }

    /// Soft break (`<br>`, like DOCX `w:br`): a single newline that stays
    /// inside the paragraph. / 软换行（`<br>`，与 DOCX `w:br` 一致）：单个换行，保留在段内。
    fn line_break(&mut self) {
        self.value.push('\n');
    }

    fn push_text(&mut self, text: &str) {
        let mut space = self.value.ends_with([' ', '\n']);
        for character in text.chars() {
            if character == '\u{3000}' {
                // Full-width spaces carry Chinese first-line indents, so they
                // are kept verbatim instead of being folded.
                // / 全角空格承载段首缩进，按原样保留，不参与折叠。
                self.value.push(character);
                space = false;
            } else if character.is_whitespace() {
                if !space {
                    self.value.push(if character == '\n' { '\n' } else { ' ' });
                    space = true;
                }
            } else {
                self.value.push(character);
                space = false;
            }
        }
    }

    fn finish(
        mut self,
        locator_prefix: &str,
        limits: &ImportLimits,
    ) -> Result<Vec<ExtractedBlock>, ImportError> {
        self.value = trim_edges(&self.value).to_owned();
        paragraph_blocks(&self.value, locator_prefix, limits, false)
    }
}

fn walk_html(
    node: &markup5ever_rcdom::Handle,
    text: &mut ExtractedText,
    title: &mut Option<String>,
    in_title: bool,
) {
    use markup5ever_rcdom::NodeData;
    match &node.data {
        NodeData::Document => {
            for child in node.children.borrow().iter() {
                walk_html(child, text, title, in_title);
            }
        }
        NodeData::Text { contents } => {
            let value = contents.borrow().to_string();
            if in_title {
                title.get_or_insert_with(String::new).push_str(&value);
            } else {
                text.push_text(&value);
            }
        }
        NodeData::Element { name, .. } => {
            let tag = name.local.as_ref();
            if matches!(tag, "script" | "style" | "noscript") {
                return;
            }
            let is_title = tag == "title";
            if tag == "br" {
                // Soft break like DOCX w:br: one newline, still inside the
                // paragraph. / 与 DOCX w:br 一致的软换行：单个换行，保留在段内。
                text.line_break();
                return;
            }
            let block = matches!(
                tag,
                "p" | "div"
                    | "li"
                    | "tr"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "blockquote"
                    | "pre"
                    | "section"
                    | "article"
            );
            if block {
                text.newline();
            }
            for child in node.children.borrow().iter() {
                walk_html(child, text, title, is_title);
            }
            if block {
                text.newline();
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// DOCX (plain body text only)
// ---------------------------------------------------------------------------

/// Extracts `word/document.xml` body text. WordprocessingML stores one `w:p`
/// per paragraph and one `w:t` per text run; tabs and line breaks are explicit
/// empty elements. Styles, images, headers/footers, comments and table layout
/// are ignored, so the result behaves like a TXT import.
/// / 提取 `word/document.xml` 的正文文字。WordprocessingML 以 `w:p` 表示段落、
/// `w:t` 表示文本段，制表与换行为显式空元素；样式、图片、页眉页脚、批注与
/// 表格布局一律忽略，结果按 TXT 级别使用。
fn extract_docx(
    bytes: &[u8],
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    use std::io::Cursor;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| fail(format!("DOCX ZIP: {error}")))?;
    if archive.len() > limits.max_archive_entries {
        return Err(fail("DOCX 条目过多 / too many DOCX entries"));
    }
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| fail(format!("DOCX entry: {error}")))?;
        total = total.saturating_add(entry.size());
        if entry.size() > limits.max_entry_bytes || total > limits.max_decompressed_bytes {
            return Err(fail("DOCX 解压体积超限 / DOCX expands past the limit"));
        }
        let name = entry.name().to_owned();
        if name.starts_with('/') || name.contains("..") {
            return Err(fail(format!("unsafe DOCX path: {name}")));
        }
    }
    let document_xml = read_zip_entry(&mut archive, "word/document.xml", limits.max_entry_bytes)
        .map_err(|_| fail("DOCX 缺少 word/document.xml / missing document.xml"))?;
    let document_xml =
        String::from_utf8(document_xml).map_err(|_| fail("word/document.xml is not UTF-8"))?;
    let xml = roxmltree::Document::parse(&document_xml)
        .map_err(|error| fail(format!("DOCX XML: {error}")))?;

    let title = read_zip_entry(&mut archive, "docProps/core.xml", limits.max_entry_bytes)
        .ok()
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|raw| {
            let core = roxmltree::Document::parse(&raw).ok()?;
            core.descendants()
                .find(|node| node.tag_name().name() == "title")
                .and_then(|node| node.text())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| title_hint.to_owned());

    let mut paragraphs = Vec::new();
    if let Some(body) = xml
        .descendants()
        .find(|node| node.has_tag_name("body") || node.tag_name().name() == "body")
    {
        collect_docx_paragraphs(body, &mut paragraphs);
    } else {
        collect_docx_paragraphs(xml.root(), &mut paragraphs);
    }

    let mut blocks = Vec::new();
    let mut ordinal = 0;
    let mut character_count = 0;
    for (index, paragraph) in paragraphs.iter().enumerate() {
        let text = trim_edges(paragraph);
        if text.is_empty() {
            continue;
        }
        for (part, chunk) in split_docx_paragraph(text).into_iter().enumerate() {
            character_count += chunk.chars().count();
            if character_count > limits.max_chars {
                return Err(fail("DOCX 文本超过限额 / DOCX text exceeds the limit"));
            }
            if blocks.len() >= limits.max_blocks {
                return Err(too_many_blocks(limits));
            }
            blocks.push(ExtractedBlock {
                text: chunk,
                locator: if part == 0 {
                    format!("docx:p:{}", index + 1)
                } else {
                    format!("docx:p:{}:{}", index + 1, part + 1)
                },
                ordinal,
            });
            ordinal += 1;
        }
    }
    if blocks.is_empty() {
        return Err(fail("DOCX 没有可用文本 / DOCX contains no text"));
    }
    Ok(ExtractedDocument {
        title,
        blocks,
        warnings: vec![
            "DOCX 仅提取正文文字，忽略字体、样式、图片与表格布局 / DOCX text only; \
             fonts, styles, images and table layout are ignored"
                .to_owned(),
        ],
        parser_version: PARSER_VERSION.to_owned(),
        character_count,
        encoding: Some("UTF-8".to_owned()),
    })
}

/// Recursively collects one string per `w:p`, stopping at a paragraph so a
/// text box nested inside another cannot duplicate its text.
/// / 递归收集每个 `w:p` 的字符串；遇到段落即停止，避免嵌套文本框重复采集。
fn collect_docx_paragraphs(node: roxmltree::Node<'_, '_>, paragraphs: &mut Vec<String>) {
    if node.is_element() && node.tag_name().name() == "p" {
        paragraphs.push(docx_paragraph_text(node));
        return;
    }
    for child in node.children() {
        if child.is_element() {
            collect_docx_paragraphs(child, paragraphs);
        }
    }
}

fn docx_paragraph_text(paragraph: roxmltree::Node<'_, '_>) -> String {
    let mut text = String::new();
    for node in paragraph.descendants() {
        if !node.is_element() {
            continue;
        }
        match node.tag_name().name() {
            "t" => {
                if let Some(value) = node.text() {
                    text.push_str(value);
                }
            }
            "tab" => text.push('\t'),
            "br" | "cr" => text.push('\n'),
            _ => {}
        }
    }
    text
}

/// Keeps one DOCX paragraph under the same 4,000-character chunk ceiling the
/// other extractors use. / 与其他提取器一致，单个 DOCX 段落不超过 4000 字符。
fn split_docx_paragraph(text: &str) -> Vec<String> {
    const CHUNK_CHARS: usize = 4_000;
    if text.chars().count() <= CHUNK_CHARS {
        return vec![text.to_owned()];
    }
    let chars: Vec<char> = text.chars().collect();
    chars
        .chunks(CHUNK_CHARS)
        .map(|chunk| chunk.iter().collect())
        .collect()
}

// ---------------------------------------------------------------------------
// EPUB
// ---------------------------------------------------------------------------

fn extract_epub(
    bytes: &[u8],
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    use std::io::Cursor;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| fail(format!("EPUB ZIP: {error}")))?;
    if archive.len() > limits.max_archive_entries {
        return Err(fail("EPUB 条目过多 / too many EPUB entries"));
    }
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| fail(format!("EPUB entry: {error}")))?;
        total = total.saturating_add(entry.size());
        if entry.size() > limits.max_entry_bytes || total > limits.max_decompressed_bytes {
            return Err(fail("EPUB 解压体积超限 / EPUB expands past the limit"));
        }
        let name = entry.name().to_owned();
        if name.starts_with('/') || name.contains("..") {
            return Err(fail(format!("unsafe EPUB path: {name}")));
        }
    }
    let container = read_zip_entry(
        &mut archive,
        "META-INF/container.xml",
        limits.max_entry_bytes,
    )
    .map_err(|_| fail("EPUB 缺少 container.xml / missing container.xml"))?;
    let container_text =
        String::from_utf8(container).map_err(|_| fail("container.xml is not UTF-8"))?;
    let container_doc = roxmltree::Document::parse(&container_text)
        .map_err(|error| fail(format!("container.xml: {error}")))?;
    let opf_path = container_doc
        .descendants()
        .find(|node| node.has_tag_name("rootfile") || node.tag_name().name() == "rootfile")
        .and_then(|node| node.attribute("full-path"))
        .ok_or_else(|| fail("container.xml 缺少 rootfile / missing rootfile"))?
        .to_owned();
    let opf_bytes = read_zip_entry(&mut archive, &opf_path, limits.max_entry_bytes)
        .map_err(|_| fail(format!("EPUB 缺少 {opf_path} / missing OPF")))?;
    let opf_text = String::from_utf8(opf_bytes).map_err(|_| fail("OPF is not UTF-8"))?;
    let opf =
        roxmltree::Document::parse(&opf_text).map_err(|error| fail(format!("OPF: {error}")))?;
    let title = opf
        .descendants()
        .find(|node| node.tag_name().name() == "title")
        .and_then(|node| node.text())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(title_hint)
        .to_owned();
    let mut manifest = std::collections::HashMap::new();
    for item in opf
        .descendants()
        .filter(|node| node.tag_name().name() == "item")
    {
        let Some(id) = item.attribute("id") else {
            continue;
        };
        let Some(href) = item.attribute("href") else {
            continue;
        };
        let media = item.attribute("media-type").unwrap_or("");
        if media.contains("xhtml") || media.contains("html") {
            manifest.insert(id.to_owned(), href.to_owned());
        }
    }
    let mut spine = Vec::new();
    for itemref in opf
        .descendants()
        .filter(|node| node.tag_name().name() == "itemref")
    {
        if let Some(idref) = itemref.attribute("idref")
            && let Some(href) = manifest.get(idref)
        {
            spine.push(href.clone());
        }
    }
    if spine.is_empty() {
        return Err(fail("EPUB spine 为空 / empty EPUB spine"));
    }
    let base = opf_path
        .rsplit_once('/')
        .map(|(dir, _)| format!("{dir}/"))
        .unwrap_or_default();
    let mut blocks = Vec::new();
    let mut warnings = Vec::new();
    let mut ordinal = 0;
    let mut total_chars = 0;
    let mut title_seen = false;
    for (index, href) in spine.iter().enumerate() {
        let path = resolve_epub_path(&base, href)
            .ok_or_else(|| fail(format!("unsafe EPUB spine path: {href}")))?;
        let Some((path, entry)) =
            read_spine_entry(&mut archive, &base, href, &path, limits.max_entry_bytes)
        else {
            warnings.push(format!("缺少 spine 文件 / missing spine item: {path}"));
            continue;
        };
        let html = String::from_utf8_lossy(&entry);
        let mut text = ExtractedText::default();
        let mut chapter_title = None;
        let dom = {
            use html5ever::tendril::TendrilSink as _;
            let mut input = html.as_bytes();
            html5ever::parse_document(markup5ever_rcdom::RcDom::default(), Default::default())
                .from_utf8()
                .read_from(&mut input)
                .map_err(|error| fail(format!("EPUB XHTML: {error}")))?
        };
        walk_html(&dom.document, &mut text, &mut chapter_title, false);
        // Structure warnings are surfaced per chapter, matching extract_html.
        // / 与 extract_html 一致，逐章上报结构警告。
        if !dom.errors.is_empty() {
            let count = dom.errors.len();
            warnings.push(format!(
                "EPUB {path} 有 {count} 处结构警告，已尽量提取 / {count} structure warning(s) in {path}"
            ));
        }
        let locator = format!("epub:{}:{path}", index + 1);
        let chapter_blocks = text.finish(&locator, limits)?;
        for mut block in chapter_blocks {
            block.ordinal = ordinal;
            ordinal += 1;
            total_chars += block.text.chars().count();
            if total_chars > limits.max_chars {
                return Err(fail("EPUB 文本超过限额 / EPUB text exceeds the limit"));
            }
            if !title_seen
                && let Some(chapter_title) = chapter_title.as_deref().map(str::trim)
                && !chapter_title.is_empty()
            {
                warnings.push(format!("第一章标题 / first chapter: {chapter_title}"));
                title_seen = true;
            }
            blocks.push(block);
        }
        if blocks.len() > limits.max_blocks {
            return Err(fail("EPUB 分块过多 / too many EPUB blocks"));
        }
    }
    if blocks.is_empty() {
        return Err(fail("EPUB 没有可用正文 / EPUB contains no usable text"));
    }
    Ok(ExtractedDocument {
        title,
        blocks,
        warnings,
        parser_version: PARSER_VERSION.to_owned(),
        character_count: total_chars,
        encoding: Some("UTF-8".to_owned()),
    })
}

fn read_zip_entry(
    archive: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, ImportError> {
    let entry = archive
        .by_name(name)
        .map_err(|error| fail(format!("EPUB entry {name}: {error}")))?;
    // The central-directory size is a declared value that can be forged, so
    // the actual read is bounded with io::Take (limit + 1 detects overshoot);
    // an oversized entry fails cleanly instead of ballooning the worker.
    // / 中央目录声明值可伪造，实际读取用 io::Take 限定（limit + 1 用于检测超限）；
    // 超限条目干净报错，不再在 worker 内膨胀。
    let mut buffer = Vec::with_capacity(entry.size().min(limit) as usize);
    entry
        .take(limit.saturating_add(1))
        .read_to_end(&mut buffer)
        .map_err(|error| fail(error.to_string()))?;
    if buffer.len() as u64 > limit {
        return Err(fail(format!(
            "EPUB entry {name} 解压后超过限额 / expands past the limit"
        )));
    }
    Ok(buffer)
}

fn resolve_epub_path(base: &str, href: &str) -> Option<String> {
    let mut components: Vec<&str> = base
        .split('/')
        .filter(|component| !component.is_empty())
        .collect();
    for component in href.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop()?;
            }
            value if value.contains('\\') || value.contains(':') => return None,
            value => components.push(value),
        }
    }
    if components.is_empty() {
        None
    } else {
        Some(components.join("/"))
    }
}

/// Decodes percent-encoded UTF-8 bytes in an EPUB href (`chapter%201.xhtml` →
/// `chapter 1.xhtml`); invalid escapes stay literal.
/// / 解码 EPUB href 中的百分号编码（chapter%201.xhtml → chapter 1.xhtml）；
/// 非法转义保持原样。
fn percent_decode(href: &str) -> String {
    let bytes = href.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (
                bytes
                    .get(index + 1)
                    .and_then(|byte| (*byte as char).to_digit(16)),
                bytes
                    .get(index + 2)
                    .and_then(|byte| (*byte as char).to_digit(16)),
            )
        {
            decoded.push((high * 16 + low) as u8);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Reads one spine item: OPF hrefs are URIs, so encoded names (`chapter%20one`)
/// must be decoded before the zip lookup; the raw resolved name stays as a
/// fallback. Returns the entry name actually matched, for the locator.
/// / 读取一个 spine 条目：OPF href 是 URI，编码名（chapter%20one）须先解码再查
/// zip 条目，原始名作后备；返回实际命中的条目名用于定位。
fn read_spine_entry(
    archive: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    base: &str,
    href: &str,
    raw_path: &str,
    limit: u64,
) -> Option<(String, Vec<u8>)> {
    let decoded = resolve_epub_path(base, &percent_decode(href))
        .filter(|decoded| decoded.as_str() != raw_path);
    if let Some(decoded) = decoded
        && let Ok(entry) = read_zip_entry(archive, &decoded, limit)
    {
        return Some((decoded, entry));
    }
    let entry = read_zip_entry(archive, raw_path, limit).ok()?;
    Some((raw_path.to_owned(), entry))
}

// ---------------------------------------------------------------------------
// PDF
// ---------------------------------------------------------------------------

fn extract_pdf(
    bytes: &[u8],
    title_hint: &str,
    limits: &ImportLimits,
) -> Result<ExtractedDocument, ImportError> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes)
        .map_err(|error| fail(format!("PDF 无法读取：{error}")))?;
    if pages.len() > limits.max_pages {
        return Err(fail(format!(
            "PDF 页数 {} 超过限额 {} / too many pages",
            pages.len(),
            limits.max_pages
        )));
    }
    let mut blocks = Vec::new();
    let mut warnings = Vec::new();
    let mut character_count = 0;
    let mut ordinal = 0;
    for (index, page) in pages.iter().enumerate() {
        let page = trim_edges(page);
        if page.is_empty() {
            continue;
        }
        let locator = format!("pdf:page:{}", index + 1);
        let page_blocks = paragraph_blocks(page, &locator, limits, false)?;
        for mut block in page_blocks {
            block.ordinal = ordinal;
            ordinal += 1;
            character_count += block.text.chars().count();
            if character_count > limits.max_chars {
                return Err(fail("PDF 文本超过限额 / PDF text exceeds the limit"));
            }
            blocks.push(block);
        }
        if blocks.len() > limits.max_blocks {
            return Err(fail("PDF 分块过多 / too many PDF blocks"));
        }
    }
    if blocks.is_empty() {
        return Err(fail(
            "未检测到可用文本层；v1 不做 OCR / no usable text layer; OCR is not supported",
        ));
    }
    warnings.push(
        "PDF 按文本层提取，不保证印刷阅读顺序；页码为来源定位 / text layer extracted; reading order is not guaranteed"
            .to_owned(),
    );
    Ok(ExtractedDocument {
        title: title_hint.to_owned(),
        blocks,
        warnings,
        parser_version: PARSER_VERSION.to_owned(),
        character_count,
        encoding: Some("PDF text".to_owned()),
    })
}

#[cfg(test)]
mod tests;
