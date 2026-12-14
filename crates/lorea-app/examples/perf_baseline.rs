//! Offline performance baseline for the store and core layers. / 离线性能基线。
//!
//! Builds a synthetic project (N chapters × M characters), then measures
//! store-level open/list/load/save/search latencies plus core-level edit and
//! undo cost on a long chapter. Results print as a table; copy them into
//! `docs/PERFORMANCE.md` together with the machine context (CPU, RAM, disk,
//! OS, resolution, release profile). / 构建合成项目（N 章 × M 字），测量存储层
//! 打开/列表/逐章载入/保存提交/全书搜索与 core 层长章编辑/撤销成本；结果以表格
//! 输出，连同机器上下文（CPU、内存、磁盘、系统、分辨率、release 配置）抄录进
//! `docs/PERFORMANCE.md`。
//!
//! Run / 运行:
//! `cargo run -p lorea-app --release --example perf_baseline -- \
//!    --chapters 100 --chars-per-chapter 10000 --search-runs 40 --save-runs 60 --edit-runs 300`

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use lorea_core::{
    AnchorId, AnchorPurpose, Document, DocumentId, EditOrigin, TextEdit, UndoGroupId,
};
use lorea_store::{ExpectedRevision, PersistedDocument, SearchScope, Store};

fn main() {
    let mut chapters = 100usize;
    let mut chars_per_chapter = 10_000usize;
    let mut search_runs = 40usize;
    let mut save_runs = 60usize;
    let mut edit_runs = 300usize;
    let mut keep = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--chapters" => chapters = args.next().and_then(|v| v.parse().ok()).unwrap_or(chapters),
            "--chars-per-chapter" => {
                chars_per_chapter = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(chars_per_chapter)
            }
            "--search-runs" => {
                search_runs = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(search_runs)
            }
            "--save-runs" => {
                save_runs = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(save_runs)
            }
            "--edit-runs" => {
                edit_runs = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(edit_runs)
            }
            "--keep" => keep = true,
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }

    let temp = TempProject::new(keep);
    println!(
        "seeding {} chapters × {} chars (offline, temp project)…",
        chapters, chars_per_chapter
    );
    let seed_start = Instant::now();
    let document_ids = seed(&temp.database(), chapters, chars_per_chapter);
    println!("seed done in {:.2?}\n", seed_start.elapsed());

    let mut store = Store::open(temp.database()).expect("open store");

    // 1. Warm reopen. / 热重开。
    drop(store);
    let mut open_times = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        store = Store::open(temp.database()).expect("reopen store");
        open_times.push(start.elapsed());
        drop(store);
    }
    store = Store::open(temp.database()).expect("reopen store");
    report("store open (warm)", &open_times);

    // 2. Chapter list. / 章节列表。
    let mut list_times = Vec::new();
    for _ in 0..20 {
        let start = Instant::now();
        let listed = store.chapters().expect("list chapters");
        assert_eq!(listed.len(), chapters);
        list_times.push(start.elapsed());
    }
    report("chapters list", &list_times);

    // 3. Chapter load across the whole book (store-level switch cost).
    // / 逐章载入全书（存储层"切章"成本）。
    let mut load_times = Vec::new();
    for id in &document_ids {
        let start = Instant::now();
        let loaded = store.load(id).expect("load document");
        assert!(loaded.is_some());
        load_times.push(start.elapsed());
    }
    report("chapter load", &load_times);

    // 4. Save commit on one chapter. / 单章保存提交。
    let target = &document_ids[0];
    let start_revision = store
        .load(target)
        .expect("loaded")
        .map(|d| d.revision)
        .unwrap_or(0);
    let mut save_times = Vec::new();
    for (i, expected) in (start_revision..start_revision + save_runs as u64).enumerate() {
        let text = format!(
            "第 {i} 次保存的正文。{}",
            "样例段落。".repeat(chars_per_chapter / 5)
        );
        let document = PersistedDocument {
            id: target.clone(),
            revision: expected + 1,
            text,
            anchors: Vec::new(),
        };
        let start = Instant::now();
        store
            .save(&document, ExpectedRevision::Exact(expected))
            .expect("save document");
        save_times.push(start.elapsed());
    }
    report("save commit", &save_times);

    // 5. Full-book literal search. / 全书字面搜索。
    let sample = store
        .load(&document_ids[1])
        .expect("loaded")
        .map(|d| d.text)
        .unwrap_or_default();
    let queries = sample
        .chars()
        .collect::<Vec<_>>()
        .chunks(7)
        .map(|chunk| chunk.iter().collect::<String>())
        .take(search_runs)
        .collect::<Vec<_>>();
    let mut search_times = Vec::new();
    for query in &queries {
        let start = Instant::now();
        let hits = store
            .search_literal_filtered(query, SearchScope::All.to_filter(), None, 60)
            .expect("search");
        assert!(!hits.is_empty(), "seeded query must hit");
        search_times.push(start.elapsed());
    }
    report("full-book search", &search_times);

    // 6. Core edit + undo on a 100k-character chapter with 200 anchors.
    // / core 层 10 万字长章、200 锚点下的编辑与撤销。
    let long_text = generate_text(100_000);
    let mut document = Document::new(DocumentId::from("bench-core"), long_text.clone());
    // Anchors and edits sit on char boundaries: the mixed text is multi-byte.
    // / 锚点与编辑都落在字符边界上：混合文本是多字节的。
    let boundaries = std::iter::once(0usize)
        .chain(long_text.char_indices().map(|(index, _)| index))
        .chain(std::iter::once(long_text.len()))
        .collect::<Vec<_>>();
    let anchor_span = boundaries.len() / 201;
    for i in 0..200 {
        let start = boundaries[(i + 1) * anchor_span];
        let end = boundaries[(i + 1) * anchor_span + 2];
        let context_start = boundaries[(i + 1) * anchor_span - 3];
        let context_end = boundaries[(i + 1) * anchor_span + 5];
        document
            .add_anchor(
                AnchorId::from(format!("anchor-{i}").as_str()),
                document.revision(),
                AnchorPurpose::Annotation,
                start..end,
                context_start..context_end,
            )
            .expect("add anchor");
    }
    let mut edit_times = Vec::new();
    let mut undo_times = Vec::new();
    for i in 0..edit_runs {
        // Insert at the document start every time: this is the worst case for
        // a String-backed document (the whole body shifts) and a valid
        // char boundary regardless of earlier inserts.
        // / 每次都在文档开头插入：这是 String 存储的最坏情况（整篇搬移），
        // 且与此前插入无关、始终是合法字符边界。
        let edit = TextEdit {
            document_id: DocumentId::from("bench-core"),
            base_revision: document.revision(),
            range_utf8: 0..0,
            inserted: "中".to_owned(),
            origin: EditOrigin::Input,
            undo_group: UndoGroupId::from(format!("group-{i}").as_str()),
        };
        let start = Instant::now();
        document.apply_edit(edit).expect("apply edit");
        edit_times.push(start.elapsed());
    }
    for _ in 0..edit_runs {
        let start = Instant::now();
        document.undo(document.revision()).expect("undo");
        undo_times.push(start.elapsed());
    }
    report("core apply_edit (100k chars, 200 anchors)", &edit_times);
    report("core undo", &undo_times);

    println!(
        "\ncontext: os={} profile=release (record CPU/RAM/disk/resolution alongside when copying into docs/PERFORMANCE.md)",
        std::env::consts::OS
    );
}

fn seed(database: &Path, chapters: usize, chars_per_chapter: usize) -> Vec<String> {
    let mut store = Store::open(database).expect("open store for seeding");
    store
        .create_project("bench", "Performance baseline")
        .expect("create project");
    let mut ids = Vec::with_capacity(chapters);
    for index in 0..chapters {
        let chapter_id = format!("ch-{index:04}");
        let document_id = format!("doc-{index:04}");
        store
            .create_chapter(&chapter_id, &format!("第 {index} 章"), &document_id)
            .expect("create chapter");
        let text = generate_text(chars_per_chapter);
        let existing = store.load(&document_id).expect("probe document");
        let (expected, revision) = match existing {
            Some(persisted) => (
                ExpectedRevision::Exact(persisted.revision),
                persisted.revision + 1,
            ),
            None => (ExpectedRevision::Missing, 1),
        };
        store
            .save(
                &PersistedDocument {
                    id: document_id.clone(),
                    revision,
                    text,
                    anchors: Vec::new(),
                },
                expected,
            )
            .expect("seed document");
        ids.push(document_id);
    }
    ids
}

/// Deterministic pseudo-random CJK/ASCII mixed text with paragraph breaks.
/// 确定性伪随机中英混合文本，含段落分隔。
fn generate_text(chars: usize) -> String {
    let pool: Vec<char> = "山川岁月长河灯火故人归途风雨同舟天涯明月共此时springriver山高水远执笔为文静水深流0123456789"
        .chars()
        .collect();
    let mut state = 0x243F6A8885A308D3u64;
    let mut text = String::with_capacity(chars * 3);
    for index in 0..chars {
        if index > 0 && index % 96 == 0 {
            text.push('\n');
        }
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        text.push(pool[(state >> 33) as usize % pool.len()]);
    }
    text
}

fn report(label: &str, samples: &[Duration]) {
    if samples.is_empty() {
        return;
    }
    let mut sorted = samples.to_vec();
    sorted.sort();
    let pick = |ratio: f64| -> f64 {
        let index = ((ratio * sorted.len() as f64).ceil() as usize).saturating_sub(1);
        sorted[index.min(sorted.len() - 1)].as_secs_f64() * 1000.0
    };
    println!(
        "{:<44} p50 {:>8.2}ms  p95 {:>8.2}ms  max {:>8.2}ms  n={}",
        label,
        pick(0.50),
        pick(0.95),
        sorted[sorted.len() - 1].as_secs_f64() * 1000.0,
        samples.len()
    );
}

struct TempProject {
    root: PathBuf,
    keep: bool,
}

impl TempProject {
    fn new(keep: bool) -> Self {
        let root = std::env::temp_dir().join(format!("lorea-perf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp project");
        Self { root, keep }
    }
    fn database(&self) -> PathBuf {
        self.root.join("data.sqlite3")
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}
