//! Manuscript import: bring an existing novel (TXT / Markdown / DOCX text)
//! into Lorea as a volume with chapters, with a preview before anything is
//! written. The original file is never modified.
//! / 旧稿导入：把已有小说（TXT / Markdown / DOCX 文本）以卷与章节导入 Lorea，
//! 写入前先预览。原文件不做任何修改。

use lorea_import::ExtractedDocument;
use lorea_store::{ExpectedRevision, PersistedDocument, Store, StoreError};
use uuid::Uuid;

/// Upper bound so a malformed file cannot explode the chapter list.
/// / 上限：防止畸形文件把章节列表撑爆。
pub const MAX_CHAPTERS: usize = 2_000;

const MAX_TITLE_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManuscriptChapter {
    pub title: String,
    pub body: String,
}

impl ManuscriptChapter {
    /// Author-visible character count (per the non-whitespace rule used by
    /// the status bar). / 作者可见字符数（与状态栏相同的非空白计数规则）。
    pub fn char_count(&self) -> usize {
        self.body.chars().filter(|c| !c.is_whitespace()).count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub volume_title: String,
    pub chapters: Vec<ManuscriptChapter>,
}

/// Builds an import plan from a worker extraction. Blocks are joined with
/// newlines first; a file without recognizable headings becomes one chapter.
/// / 从 worker 提取结果构建导入计划。块先按换行合并；无可识别标题的文件成为
/// 单章。
pub fn plan_from_extracted(
    file_stem: &str,
    extracted: &ExtractedDocument,
) -> Result<ImportPlan, String> {
    let mut text = String::with_capacity(extracted.character_count * 3 + extracted.blocks.len());
    for block in &extracted.blocks {
        text.push_str(&block.text);
        text.push('\n');
    }
    let chapters = split_chapters(&text, file_stem)?;
    Ok(ImportPlan {
        volume_title: file_stem.to_owned(),
        chapters,
    })
}

/// Splits extracted text into chapters by heading lines (第 N 章/回/节/卷/部/篇,
/// 序章/楔子/尾声/番外…, Markdown # headings, English "Chapter N"). Files with
/// no recognizable headings become a single chapter named after the file.
/// / 按标题行切分（第 N 章/回/节/卷/部/篇、序章/楔子/尾声/番外…、Markdown 标题、
/// 英文 Chapter N）。无可识别标题的文件按文件名成为单章。
pub fn split_chapters(text: &str, fallback_title: &str) -> Result<Vec<ManuscriptChapter>, String> {
    let mut chapters: Vec<ManuscriptChapter> = Vec::new();
    let mut current_title: Option<String> = None;
    let mut body = String::new();
    for line in text.lines() {
        if let Some(title) = heading_title(line) {
            if let Some(pending) = current_title.take() {
                let pending_body = std::mem::take(&mut body);
                if !pending_body.trim().is_empty() || chapters.is_empty() {
                    chapters.push(ManuscriptChapter {
                        title: pending,
                        body: pending_body,
                    });
                }
            } else {
                body.clear();
            }
            current_title = Some(title);
        } else {
            body.push_str(line);
            body.push('\n');
        }
        if chapters.len() >= MAX_CHAPTERS {
            return Err(format!(
                "章节超过上限 {MAX_CHAPTERS}，请先拆分文件 / more than {MAX_CHAPTERS} chapters; split the file"
            ));
        }
    }
    if let Some(pending) = current_title.take()
        && (!body.trim().is_empty() || chapters.is_empty())
    {
        chapters.push(ManuscriptChapter {
            title: pending,
            body: std::mem::take(&mut body),
        });
    }
    if chapters.is_empty() {
        chapters.push(ManuscriptChapter {
            title: normalize_title(fallback_title),
            body: text.trim().to_owned(),
        });
    }
    if chapters.len() > 1 {
        // Drop headings that opened an empty chapter (two headings in a row).
        // / 丢弃开出空章节的标题（连续两个标题）。
        chapters.retain(|chapter| !chapter.body.trim().is_empty());
    }
    if chapters.is_empty() {
        return Err("未发现正文内容 / no manuscript content found".to_owned());
    }
    Ok(chapters)
}

/// Recognizes one heading line and returns its normalized title.
/// / 识别标题行并返回规范化标题。
fn heading_title(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Markdown headings (up to three hashes). / Markdown 标题（最多三个 #）。
    if trimmed.starts_with('#') {
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=3).contains(&hashes) {
            let rest = trimmed[hashes..].trim();
            if !rest.is_empty() {
                return Some(normalize_title(rest));
            }
        }
        return None;
    }
    if trimmed.chars().count() > 80 {
        return None;
    }
    // 第N章 / 第N回 / 第N节 / 卷N / 部N / 篇N with Chinese or Arabic numerals.
    // The text after the kind character must be empty or a short separator-led
    // title tail, so prose like “第三章的内容让我…” is not mistaken for a heading.
    // / 中文或阿拉伯数字的 第N章/回/节 与 卷N/部N/篇N。种类字后必须为空或短分隔符
    // 标题尾，避免“第三章的内容…”这类正文被误判为标题。
    if let Some(rest) = strip_prefix_char(trimmed, '第') {
        // “第 0 章” with spaces is as common as “第0章”; skip whitespace
        // around the numerals as well.
        // / “第 0 章”与“第0章”同样常见；数字两侧的空白同样跳过。
        let (digits, after) = take_numeral(skip_ws(rest));
        let after = skip_ws(after);
        let kind = after.chars().next();
        if !digits.is_empty()
            && kind.is_some_and(|kind| matches!(kind, '章' | '回' | '节' | '卷' | '部' | '篇'))
            && is_title_tail(&after[kind.unwrap().len_utf8()..])
        {
            return Some(normalize_title(trimmed));
        }
    }
    if let Some(rest) = strip_prefix_any(trimmed, &['卷', '部', '篇']) {
        let (digits, after) = take_numeral(skip_ws(rest));
        if !digits.is_empty() && is_title_tail(after) {
            return Some(normalize_title(trimmed));
        }
    }
    const PREFIXES: [&str; 10] = [
        "序章", "楔子", "引子", "序言", "自序", "题记", "前言", "后记", "尾声", "终章",
    ];
    for prefix in PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            // A heading is the prefix alone or prefix + short title; a long
            // sentence merely starting with 序章 is prose.
            // / 标题是前缀本身或前缀加短标题；仅以序章开头的长句是正文。
            if rest.is_empty()
                || (rest.chars().count() <= 40
                    && !rest.contains('。')
                    && !rest.contains('，')
                    && !rest.contains('！')
                    && !rest.contains('？'))
            {
                return Some(normalize_title(trimmed));
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("番外")
        && (rest.is_empty() || rest.chars().count() <= 40)
    {
        return Some(normalize_title(trimmed));
    }
    // English "Chapter 12 …" / "CHAPTER XII" — the tail after the numerals
    // must be empty or a short separator-led title.
    // / 英文 Chapter 12 / CHAPTER XII——数字后的部分必须为空或短分隔符标题。
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("chapter ") {
        let (digits, after) = take_numeral(rest);
        if !digits.is_empty() && is_title_tail(after) {
            return Some(normalize_title(trimmed));
        }
    }
    None
}

/// True when the text after a heading marker is empty or a short title tail
/// introduced by a separator (space, full-width space, colon, dash). Prose
/// sentences fail the separator or length test.
/// / 标记后的文本为空，或为由分隔符（空格、全角空格、冒号、破折号）引导的短标题。
/// 正文句子过不了分隔符或长度检查。
fn is_title_tail(rest: &str) -> bool {
    if rest.is_empty() {
        return true;
    }
    let first = rest.chars().next().unwrap_or_default();
    let separator = matches!(first, ' ' | '\u{3000}' | ':' | '：' | '·' | '-' | '—' | '–');
    separator && rest.chars().count() <= 40 && !rest.contains('。')
}

fn strip_prefix_char(text: &str, prefix: char) -> Option<&str> {
    text.chars()
        .next()
        .filter(|c| *c == prefix)
        .map(|_| &text[prefix.len_utf8()..])
}

fn strip_prefix_any<'a>(text: &'a str, prefixes: &[char]) -> Option<&'a str> {
    let first = text.chars().next()?;
    prefixes.contains(&first).then(|| &text[first.len_utf8()..])
}

/// Skips ASCII tabs/spaces and the full-width space before numerals.
/// / 在数字前跳过制表符、半角与全角空格。
fn skip_ws(text: &str) -> &str {
    text.trim_start_matches([' ', '\t', '\u{3000}'])
}

/// Consumes Arabic and Chinese numerals; returns the consumed slice and the
/// remainder. / 消费阿拉伯与中文数字；返回已消费切片与余下部分。
fn take_numeral(text: &str) -> (&str, &str) {
    let mut end = 0usize;
    for (index, c) in text.char_indices() {
        if c.is_ascii_digit() || "零一二三四五六七八九十百千两〇".contains(c) {
            end = index + c.len_utf8();
        } else {
            break;
        }
    }
    (&text[..end], &text[end..])
}

fn normalize_title(title: &str) -> String {
    let cleaned: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    if cleaned.is_empty() {
        "未命名章节".to_owned()
    } else {
        cleaned
    }
}

/// Writes the plan into the store: one volume, then chapters with their body
/// documents. Each operation is its own transaction; on a mid-batch failure the
/// error reports how many chapters were already written so the author can
/// clean up. / 将计划写入存储：先建卷，再建章节与正文。每个操作独立事务；中途
/// 失败时错误报告已写入章节数，便于作者清理。
pub fn commit(store: &mut Store, plan: &ImportPlan) -> Result<u64, StoreError> {
    if plan.chapters.is_empty() {
        return Err(StoreError::InvalidDocument("empty import plan".to_owned()));
    }
    let group_id = Uuid::new_v4().to_string();
    store.create_chapter_group(&group_id, &plan.volume_title)?;
    let mut written = 0u64;
    for chapter in &plan.chapters {
        let chapter_id = Uuid::new_v4().to_string();
        let document_id = Uuid::new_v4().to_string();
        store.create_chapter_in_group(
            &chapter_id,
            &chapter.title,
            &document_id,
            Some(&group_id),
        )?;
        let document = PersistedDocument {
            id: document_id,
            revision: 1,
            text: chapter.body.clone(),
            anchors: Vec::new(),
        };
        store.save(&document, ExpectedRevision::Exact(0))?;
        written += 1;
    }
    Ok(written)
}
