//! Literal search across prose, annotations and lore (plan §9.1). The baseline
//! is a Rust substring scan: `%`, `_`, quotes and short Chinese names are plain
//! characters, never SQL or FTS operators. `/ 正文、批注与设定的字面搜索（计划
//! §9.1）：基线为 Rust 子串扫描，`%`、`_`、引号与短中文名都是普通字符，不解释
//! 为 SQL 或 FTS 运算符。

use std::ops::Range;

use crate::{Result, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    /// Only the caller-provided current document. / 仅调用方提供的当前文档。
    CurrentChapter,
    /// Every active chapter body. / 全部活动章节正文。
    AllProse,
    /// Entity names, aliases and introductions. / 词条名、别名与介绍。
    Lore,
    /// Sources and excerpt cards. / 来源与摘录卡。
    Materials,
    /// Prose, annotations, lore and materials. / 正文、批注、设定与素材。
    All,
}

impl SearchScope {
    pub fn includes_prose(self) -> bool {
        matches!(self, Self::CurrentChapter | Self::AllProse | Self::All)
    }

    pub fn includes_annotations(self) -> bool {
        matches!(self, Self::CurrentChapter | Self::AllProse | Self::All)
    }

    pub fn includes_lore(self) -> bool {
        matches!(self, Self::Lore | Self::All)
    }

    pub fn includes_materials(self) -> bool {
        matches!(self, Self::Materials | Self::All)
    }

    /// Expands one of the fixed presets into a customizable filter.
    /// / 把固定预设展开为可定制筛选。
    pub fn to_filter(self) -> SearchFilter {
        SearchFilter {
            prose: self.includes_prose(),
            annotations: self.includes_annotations(),
            lore: self.includes_lore(),
            materials: self.includes_materials(),
            current_chapter_only: matches!(self, Self::CurrentChapter),
        }
    }
}

/// Customizable search scope: which content kinds to include and whether to
/// stay inside the active chapter. Presets remain available through
/// [`SearchScope`]; this is what the search panel's chips edit.
/// / 可定制搜索范围：包含哪些内容类型、是否仅当前章节。预设仍由
/// [`SearchScope`] 提供，搜索面板的选项直接编辑此结构。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchFilter {
    pub prose: bool,
    pub annotations: bool,
    pub lore: bool,
    pub materials: bool,
    pub current_chapter_only: bool,
}

impl Default for SearchFilter {
    fn default() -> Self {
        Self {
            prose: true,
            annotations: true,
            lore: true,
            materials: true,
            current_chapter_only: false,
        }
    }
}

impl SearchFilter {
    pub fn all() -> Self {
        Self::default()
    }

    pub fn any_content(self) -> bool {
        self.prose || self.annotations || self.lore || self.materials
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// "Prose", "Annotation" or "Lore". / "Prose"、"Annotation" 或 "Lore"。
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub document_id: Option<String>,
    pub chapter_id: Option<String>,
    pub entity_id: Option<String>,
    pub excerpt_id: Option<String>,
    pub source_id: Option<String>,
    /// The matched UTF-8 range inside the source text, when the source is
    /// positional. / 命中在源文本中的 UTF-8 范围（源有位置时）。
    pub range_utf8: Option<Range<usize>>,
}

/// Per-chapter cap on prose hits: bounded so one noisy chapter cannot crowd
/// out other kinds. / 每章正文命中上限：避免单一高密度章节挤占其他类型。
const PROSE_HITS_PER_CHAPTER: usize = 20;

/// Per-kind total-match counting stops here to bound scan cost. A capped
/// total is a lower bound ("at least 10,000"); counts under the cap are
/// exact. / 每类总数统计到该上限为止以约束扫描成本；达到上限的总数是下界
/// （“至少 10,000”），上限内的计数为精确值。
const TOTAL_MATCH_CAP: u64 = 10_000;

/// Per-kind match totals for one literal search, so the UI can show
/// "共 N 处 · 显示前 M". Counting continues past the hit limit and is capped
/// per kind at [`TOTAL_MATCH_CAP`]. / 一次字面搜索的每类匹配总数，供 UI 显示
/// “共 N 处 · 显示前 M”。计数在命中上限之后继续，每类以 [`TOTAL_MATCH_CAP`]
/// 为上限。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchTotals {
    pub prose: u64,
    pub annotations: u64,
    pub lore: u64,
    pub materials: u64,
}

/// Hits plus per-kind totals from one literal search. Hits stay grouped by
/// kind in the order prose, annotations, lore, materials.
/// / 一次字面搜索的命中与每类总数。命中按类型分组排列：正文、批注、设定、素材。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOutcome {
    pub hits: Vec<SearchHit>,
    pub totals: SearchTotals,
}

impl Store {
    /// Literal search. `current_document` is required for
    /// [`SearchScope::CurrentChapter`]. Results are capped at `limit`.
    /// / 字面搜索；`CurrentChapter` 需要 `current_document`；结果最多 `limit` 条。
    pub fn search_literal(
        &mut self,
        query: &str,
        scope: SearchScope,
        current_document: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        self.search_literal_filtered(query, scope.to_filter(), current_document, limit)
    }

    /// Literal search with independent content-kind switches; this backs the
    /// search panel's customizable scope. / 带独立内容开关的字面搜索，供搜索
    /// 面板的自定义范围使用。
    pub fn search_literal_filtered(
        &mut self,
        query: &str,
        filter: SearchFilter,
        current_document: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let mut hits = Vec::new();
        self.run_literal_search(query, filter, current_document, limit, false, &mut hits)?;
        Ok(hits)
    }

    /// Literal search returning hits grouped by kind plus per-kind totals;
    /// the totals keep counting past `limit` (see [`SearchTotals`]), and a
    /// total that reaches [`TOTAL_MATCH_CAP`] is reported at the cap as a
    /// lower bound. Filtering semantics match
    /// [`Self::search_literal_filtered`]. / 字面搜索，命中按类型分组并附带每类
    /// 总数；总数在 limit 之后继续统计（见 [`SearchTotals`]），达到
    /// [`TOTAL_MATCH_CAP`] 的总数按下界报告。筛选语义与
    /// [`Self::search_literal_filtered`] 相同。
    pub fn search_literal_outcome(
        &mut self,
        query: &str,
        filter: SearchFilter,
        current_document: Option<&str>,
        limit: usize,
    ) -> Result<SearchOutcome> {
        let mut hits = Vec::new();
        let totals =
            self.run_literal_search(query, filter, current_document, limit, true, &mut hits)?;
        Ok(SearchOutcome { hits, totals })
    }

    /// One ordered pass over the enabled kinds, shared by the hits-only and
    /// outcome searches: hits are appended up to `limit`; with `counting`,
    /// per-kind totals keep counting past the limit up to
    /// [`TOTAL_MATCH_CAP`]. / 仅命中搜索与 outcome 搜索共用的单次有序扫描：
    /// 命中至多追加 limit 条；counting 时每类总数在 limit 之后继续统计，
    /// 至多到 [`TOTAL_MATCH_CAP`]。
    fn run_literal_search(
        &mut self,
        query: &str,
        filter: SearchFilter,
        current_document: Option<&str>,
        limit: usize,
        counting: bool,
        hits: &mut Vec<SearchHit>,
    ) -> Result<SearchTotals> {
        let mut totals = SearchTotals::default();
        if query.is_empty() || limit == 0 || !filter.any_content() {
            return Ok(totals);
        }
        if filter.prose {
            totals.prose = self.search_prose(
                query,
                filter.current_chapter_only,
                current_document,
                limit,
                hits,
                counting,
            )?;
        }
        if filter.annotations {
            totals.annotations = self.search_annotations(
                query,
                filter.current_chapter_only,
                current_document,
                limit,
                hits,
                counting,
            )?;
        }
        if filter.lore {
            totals.lore = self.search_lore(query, limit, hits, counting)?;
        }
        if filter.materials {
            totals.materials = self.search_materials(query, limit, hits, counting)?;
        }
        hits.truncate(limit);
        Ok(totals)
    }

    /// Whether one kind's scan keeps looking: hits still have room, or
    /// counting continues under [`TOTAL_MATCH_CAP`]. / 单一类型扫描是否继续：
    /// 命中仍有余量，或计数在 [`TOTAL_MATCH_CAP`] 内继续。
    fn scan_continues(hits_len: usize, limit: usize, counted: u64, counting: bool) -> bool {
        hits_len < limit || (counting && counted < TOTAL_MATCH_CAP)
    }

    fn search_prose(
        &mut self,
        query: &str,
        current_chapter_only: bool,
        current_document: Option<&str>,
        limit: usize,
        hits: &mut Vec<SearchHit>,
        counting: bool,
    ) -> Result<u64> {
        let mut counted: u64 = 0;
        for chapter in self.chapters()? {
            if !Self::scan_continues(hits.len(), limit, counted, counting) {
                break;
            }
            if chapter.deleted_at.is_some() {
                continue;
            }
            if current_chapter_only && current_document != Some(chapter.document_id.as_str()) {
                continue;
            }
            let Some(document) = self.load(&chapter.document_id)? else {
                continue;
            };
            // Per-chapter cap: one noisy chapter cannot crowd out other kinds;
            // totals below keep counting its full occurrences.
            // / 每章上限：避免高密度章节挤占其他类型；下方总数继续统计该章的
            // 全部出现。
            if hits.len() < limit {
                for range in find_all(&document.text, query, PROSE_HITS_PER_CHAPTER) {
                    hits.push(SearchHit {
                        kind: "Prose".to_owned(),
                        title: chapter.title.clone(),
                        subtitle: snippet(&document.text, &range),
                        document_id: Some(chapter.document_id.clone()),
                        chapter_id: Some(chapter.id.clone()),
                        entity_id: None,
                        excerpt_id: None,
                        source_id: None,
                        range_utf8: Some(range),
                    });
                    if hits.len() >= limit {
                        break;
                    }
                }
            }
            if counting && counted < TOTAL_MATCH_CAP {
                counted += count_all(&document.text, query, TOTAL_MATCH_CAP - counted);
            }
        }
        Ok(counted)
    }

    fn search_annotations(
        &mut self,
        query: &str,
        current_chapter_only: bool,
        current_document: Option<&str>,
        limit: usize,
        hits: &mut Vec<SearchHit>,
        counting: bool,
    ) -> Result<u64> {
        let mut statement = self.connection.prepare(
            "SELECT a.id, a.document_id, COALESCE(c.id, ''), COALESCE(c.title, ''),
                    a.body, COALESCE(an.quote, ''), COALESCE(an.start_byte, 0),
                    COALESCE(an.end_byte, 0)
             FROM annotations a
             LEFT JOIN chapters c ON c.document_id = a.document_id
             LEFT JOIN anchors an ON an.document_id = a.document_id AND an.id = a.anchor_id
             WHERE (c.deleted_at IS NULL OR c.id IS NULL)
             ORDER BY COALESCE(c.sort_order, 0), a.created_at, a.id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    crate::read_u64(row, 6, "annotation hit start")? as usize,
                    crate::read_u64(row, 7, "annotation hit end")? as usize,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut counted: u64 = 0;
        for (_, document_id, chapter_id, chapter_title, body, quote, start, end) in rows {
            if !Self::scan_continues(hits.len(), limit, counted, counting) {
                break;
            }
            if current_chapter_only && current_document != Some(document_id.as_str()) {
                continue;
            }
            let (source, range) = if let Some(found) = find_first(&body, query) {
                (body.as_str(), found)
            } else if let Some(found) = find_first(&quote, query) {
                (quote.as_str(), found)
            } else {
                continue;
            };
            if hits.len() < limit {
                hits.push(SearchHit {
                    kind: "Annotation".to_owned(),
                    title: if chapter_title.is_empty() {
                        "批注".to_owned()
                    } else {
                        chapter_title
                    },
                    subtitle: snippet(source, &range),
                    document_id: Some(document_id.clone()),
                    chapter_id: if chapter_id.is_empty() {
                        None
                    } else {
                        Some(chapter_id)
                    },
                    entity_id: None,
                    excerpt_id: None,
                    source_id: None,
                    range_utf8: Some(start..end.max(start)),
                });
            }
            counted += 1;
        }
        Ok(counted)
    }

    fn search_lore(
        &mut self,
        query: &str,
        limit: usize,
        hits: &mut Vec<SearchHit>,
        counting: bool,
    ) -> Result<u64> {
        let mut counted: u64 = 0;
        for entity in self.entities(None)? {
            if !Self::scan_continues(hits.len(), limit, counted, counting) {
                break;
            }
            let mut subtitle: Option<String> = None;
            let mut matched_range: Option<Range<usize>> = None;
            if let Some(range) = find_first(&entity.name, query) {
                subtitle = Some(format!("名称：{}", snippet(&entity.name, &range)));
            }
            if subtitle.is_none()
                && let Some(alias) = self
                    .entity_aliases(&entity.id)?
                    .into_iter()
                    .find(|alias| alias.contains(query))
            {
                let range = find_first(&alias, query).unwrap_or(0..alias.len());
                subtitle = Some(format!("别名：{}", snippet(&alias, &range)));
            }
            if subtitle.is_none()
                && let Some(document) = self.load(&entity.intro_document_id)?
                && let Some(range) = find_first(&document.text, query)
            {
                subtitle = Some(format!("介绍：{}", snippet(&document.text, &range)));
                matched_range = Some(range);
            }
            if let Some(subtitle) = subtitle {
                if hits.len() < limit {
                    hits.push(SearchHit {
                        kind: "Lore".to_owned(),
                        title: entity.name.clone(),
                        subtitle,
                        document_id: matched_range
                            .as_ref()
                            .map(|_| entity.intro_document_id.clone()),
                        chapter_id: None,
                        entity_id: Some(entity.id.clone()),
                        excerpt_id: None,
                        source_id: None,
                        range_utf8: matched_range,
                    });
                }
                counted += 1;
            }
        }
        Ok(counted)
    }

    fn search_materials(
        &mut self,
        query: &str,
        limit: usize,
        hits: &mut Vec<SearchHit>,
        counting: bool,
    ) -> Result<u64> {
        let mut counted: u64 = 0;
        for source in self.sources()? {
            if !Self::scan_continues(hits.len(), limit, counted, counting) {
                break;
            }
            if let Some(range) = find_first(&source.title, query) {
                if hits.len() < limit {
                    hits.push(SearchHit {
                        kind: "Source".to_owned(),
                        title: source.title.clone(),
                        subtitle: format!("来源：{}", snippet(&source.title, &range)),
                        document_id: None,
                        chapter_id: None,
                        entity_id: None,
                        excerpt_id: None,
                        source_id: Some(source.id.clone()),
                        range_utf8: None,
                    });
                }
                counted += 1;
                continue;
            }
            if let Some(chunk) = self
                .source_chunks(&source.id)?
                .into_iter()
                .find(|chunk| chunk.text.contains(query))
            {
                let range = find_first(&chunk.text, query).unwrap_or(0..0);
                if hits.len() < limit {
                    hits.push(SearchHit {
                        kind: "Source".to_owned(),
                        title: source.title.clone(),
                        subtitle: format!("来源块：{}", snippet(&chunk.text, &range)),
                        document_id: None,
                        chapter_id: None,
                        entity_id: None,
                        excerpt_id: None,
                        source_id: Some(source.id.clone()),
                        range_utf8: None,
                    });
                }
                counted += 1;
            }
        }
        for excerpt in self.excerpts()? {
            if !Self::scan_continues(hits.len(), limit, counted, counting) {
                break;
            }
            let source = if let Some(range) = find_first(&excerpt.text, query) {
                Some(snippet(&excerpt.text, &range))
            } else if let Some(range) = find_first(&excerpt.title, query) {
                Some(format!("标题：{}", snippet(&excerpt.title, &range)))
            } else if let Some(range) = find_first(&excerpt.note, query) {
                Some(format!("备注：{}", snippet(&excerpt.note, &range)))
            } else {
                None
            };
            if let Some(subtitle) = source {
                if hits.len() < limit {
                    hits.push(SearchHit {
                        kind: "Excerpt".to_owned(),
                        title: if excerpt.title.is_empty() {
                            "摘录".to_owned()
                        } else {
                            excerpt.title.clone()
                        },
                        subtitle,
                        document_id: None,
                        chapter_id: None,
                        entity_id: None,
                        excerpt_id: Some(excerpt.id.clone()),
                        source_id: excerpt.source_id.clone(),
                        range_utf8: None,
                    });
                }
                counted += 1;
            }
        }
        Ok(counted)
    }
}

/// All non-overlapping literal occurrences, capped per source. / 全部互不重叠的
/// 字面出现位置，每个来源有上限。
fn find_all(text: &str, query: &str, max: usize) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut offset = 0;
    while ranges.len() < max {
        let Some(found) = text[offset..].find(query) else {
            break;
        };
        let start = offset + found;
        ranges.push(start..start + query.len());
        offset = start + query.len();
    }
    ranges
}

/// Count of non-overlapping literal occurrences, up to `max`. / 互不重叠的
/// 字面出现次数，至多统计 `max` 处。
fn count_all(text: &str, query: &str, max: u64) -> u64 {
    if query.is_empty() || max == 0 {
        return 0;
    }
    let mut count: u64 = 0;
    let mut offset = 0;
    while count < max {
        let Some(found) = text[offset..].find(query) else {
            break;
        };
        count += 1;
        offset += found + query.len();
    }
    count
}

fn find_first(text: &str, query: &str) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    text.find(query).map(|start| start..start + query.len())
}

/// Context around a match with newlines flattened. / 命中周边上下文，换行扁平化。
fn snippet(text: &str, range: &Range<usize>) -> String {
    let mut start = range.start;
    for (index, _) in text[..range.start].char_indices().rev().take(24) {
        start = index;
    }
    let mut end = range.end;
    for (offset, character) in text[range.end..].char_indices().take(40) {
        end = range.end + offset + character.len_utf8();
    }
    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(
        &text[start..end]
            .replace(['\n', '\r'], " ")
            .replace('\t', " "),
    );
    if end < text.len() {
        snippet.push('…');
    }
    snippet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lore::EntityKind;
    use crate::{ExpectedRevision, PersistedDocument};

    fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "lorea-search-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("data.sqlite3")).unwrap();
        (dir, store)
    }

    #[test]
    fn literal_search_handles_symbols_short_names_and_scopes() {
        let (dir, mut store) = temp_store("literal");
        store.create_project("p1", "Search").unwrap();
        store.create_chapter("c1", "第一章", "d1").unwrap();
        store.create_chapter("c2", "第二章", "d2").unwrap();
        store
            .save(
                &PersistedDocument {
                    id: "d1".into(),
                    revision: 1,
                    text: "林舟走过云城，进度 100%_x。".into(),
                    anchors: vec![],
                },
                ExpectedRevision::Exact(0),
            )
            .unwrap();
        store
            .save(
                &PersistedDocument {
                    id: "d2".into(),
                    revision: 1,
                    text: "王在第二章出现。".into(),
                    anchors: vec![],
                },
                ExpectedRevision::Exact(0),
            )
            .unwrap();
        store
            .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
            .unwrap();
        store.set_entity_aliases("e1", &["阿舟".into()]).unwrap();
        let mut intro = store.load("intro-1").unwrap().unwrap();
        intro.revision = 1;
        intro.text = "他是船工，完成度 100%。".into();
        store.save(&intro, ExpectedRevision::Exact(0)).unwrap();

        let all = store
            .search_literal("林舟", SearchScope::All, Some("d1"), 50)
            .unwrap();
        assert!(
            all.iter()
                .any(|hit| hit.kind == "Prose" && hit.title == "第一章"),
            "prose hit: {all:?}"
        );
        assert!(
            all.iter()
                .any(|hit| hit.kind == "Lore" && hit.entity_id.as_deref() == Some("e1")),
            "lore name hit: {all:?}"
        );

        let percent = store
            .search_literal("%", SearchScope::All, Some("d1"), 50)
            .unwrap();
        assert!(
            percent.iter().filter(|hit| hit.kind == "Prose").count() >= 1,
            "literal % is not an SQL wildcard: {percent:?}"
        );
        assert!(
            percent.iter().any(|hit| hit.kind == "Lore"),
            "intro % hit: {percent:?}"
        );
        let underscore = store
            .search_literal("_", SearchScope::AllProse, None, 50)
            .unwrap();
        assert_eq!(underscore.len(), 1, "literal _ finds only the prose source");

        // One-character names work without FTS token limits.
        // / 单字名称无需 FTS 分词即可命中。
        let wang = store
            .search_literal("王", SearchScope::AllProse, None, 50)
            .unwrap();
        assert_eq!(wang.len(), 1);
        assert_eq!(wang[0].title, "第二章");

        // Current-chapter scope restricts to the supplied document.
        // / 当前章范围只返回指定文档。
        let current = store
            .search_literal("林舟", SearchScope::CurrentChapter, Some("d2"), 50)
            .unwrap();
        assert!(
            current.is_empty(),
            "no hit in the second chapter: {current:?}"
        );

        // Custom scope: only lore, then no content kinds at all.
        // / 自定义范围：仅设定，以及一个内容类型都不选。
        let lore_only = store
            .search_literal_filtered(
                "林舟",
                SearchFilter {
                    prose: false,
                    annotations: false,
                    lore: true,
                    materials: false,
                    current_chapter_only: false,
                },
                Some("d1"),
                50,
            )
            .unwrap();
        assert!(
            !lore_only.is_empty() && lore_only.iter().all(|hit| hit.kind == "Lore"),
            "lore-only filter: {lore_only:?}"
        );
        let nothing = store
            .search_literal_filtered(
                "林舟",
                SearchFilter {
                    prose: false,
                    annotations: false,
                    lore: false,
                    materials: false,
                    current_chapter_only: false,
                },
                Some("d1"),
                50,
            )
            .unwrap();
        assert!(nothing.is_empty());

        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }
}
