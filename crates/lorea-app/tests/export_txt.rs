//! Export pipeline: whole-book TXT reflects chapter order, includes bodies,
//! excludes trashed chapters, never overwrites previous exports, refuses a
//! missing body document, and `run_export` aborts while any adapter is still
//! dirty or failed after the flush.
//!
//! / 导出管线：整书 TXT 遵循章节顺序、包含正文、排除回收站章节、绝不覆盖既有导出；
//! 缺失正文文档报错中止；任一适配器在 flush 后仍为脏/失败时 run_export 拒绝导出。

use std::path::{Path, PathBuf};

use chrono::Utc;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, ElementInputHandler, Entity, IntoElement,
    ParentElement as _, Point, Render, Styled as _, TestAppContext, Window, WindowBounds,
    WindowHandle, WindowOptions,
    base::Root,
    div, px, size,
    test::{TestInput, TestWindowExt as _},
};
use lorea_app::export::{ExportError, export_project_txt};
use lorea_app::project::create_project;
use lorea_app::workspace::Workbench;
use lorea_core::{AnchorPurpose, EditOrigin, TextEdit, UndoGroupId};
use lorea_store::{ExpectedRevision, PersistedDocument};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lorea-export-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("create temp parent");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn body(id: &str, revision: u64, text: &str) -> PersistedDocument {
    PersistedDocument {
        id: id.into(),
        revision,
        text: text.into(),
        anchors: vec![],
    }
}

#[test]
fn export_contains_active_chapters_in_order_and_skips_trash() {
    let parent = TempDir::new("parent");
    let mut project = create_project(&parent.0, "ExportNovel").expect("create project");

    project
        .store
        .create_chapter("c1", "第一章 起点", "d1")
        .unwrap();
    project
        .store
        .create_chapter("c2", "第二章 转折", "d2")
        .unwrap();
    project
        .store
        .create_chapter("c3", "第三章 终局", "d3")
        .unwrap();
    project
        .store
        .save(&body("d1", 1, "开头的内容。"), ExpectedRevision::Exact(0))
        .unwrap();
    project
        .store
        .save(&body("d2", 1, "中间的内容。"), ExpectedRevision::Exact(0))
        .unwrap();
    project
        .store
        .save(&body("d3", 1, "结尾的内容。"), ExpectedRevision::Exact(0))
        .unwrap();
    project.store.soft_delete_chapter("c2").unwrap();

    let out = export_project_txt(&project.paths.root, &mut project.store).expect("export");
    assert!(out.exists());
    let text = std::fs::read_to_string(&out).expect("read export");
    assert!(text.contains("第一章 起点"));
    assert!(text.contains("开头的内容。"));
    assert!(text.contains("第三章 终局"));
    assert!(text.contains("结尾的内容。"));
    assert!(
        !text.contains("第二章 转折"),
        "trashed chapters must not be exported"
    );
    let order_first = text.find("第一章 起点").expect("first title");
    let order_last = text.find("第三章 终局").expect("last title");
    assert!(order_first < order_last, "chapters export in sort order");
}

/// `create_new` export names never overwrite: a pre-seeded same-second file
/// stays byte-identical, and two back-to-back exports keep both results.
/// / create_new 命名绝不覆盖：预置的同秒文件保持原字节不变，连续两次导出两份都在。
#[test]
fn repeated_exports_never_overwrite_or_truncate() {
    let parent = TempDir::new("unique");
    let mut project = create_project(&parent.0, "UniqueNovel").expect("create project");
    project.store.create_chapter("c1", "第一章", "d1").unwrap();
    project
        .store
        .save(&body("d1", 1, "正文内容"), ExpectedRevision::Exact(0))
        .unwrap();

    // Seed a file the first export would otherwise pick; create_new must
    // step around it and never touch the existing bytes.
    // / 预置文件占住首个候选名；create_new 必须绕开且不改动已有字节。
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let seeded = project
        .paths
        .root
        .join("exports")
        .join(format!("export-{stamp}.txt"));
    std::fs::write(&seeded, "SENTINEL").unwrap();

    let first = export_project_txt(&project.paths.root, &mut project.store).expect("first export");
    let second =
        export_project_txt(&project.paths.root, &mut project.store).expect("second export");

    assert_ne!(first, seeded, "a taken name must not be reused");
    assert_ne!(first, second, "back-to-back exports keep both files");
    assert!(first.exists() && second.exists());
    assert_eq!(
        std::fs::read_to_string(&seeded).unwrap(),
        "SENTINEL",
        "existing exports are never truncated"
    );
    let text = std::fs::read_to_string(&first).unwrap();
    assert!(
        text.contains("正文内容"),
        "exported body intact, got {text:?}"
    );
}

/// Data-integrity refusal: an active chapter whose body document row is gone
/// aborts the export with a Store error and writes no file. The corruption is
/// injected below the Store API (rusqlite, FK off) to simulate a damaged
/// database. / 完整性拒绝：活动章节缺失正文文档时报 Store 错误且不写文件；损坏通过
/// rusqlite（关闭外键）注入，模拟受损数据库。
#[test]
fn export_refuses_missing_chapter_document() {
    let parent = TempDir::new("missingdoc");
    let mut project = create_project(&parent.0, "BrokenNovel").expect("create project");
    let root = project.paths.root.clone();
    project.store.create_chapter("c1", "第一章", "d1").unwrap();
    project
        .store
        .save(&body("d1", 1, "内容。"), ExpectedRevision::Exact(0))
        .unwrap();
    drop(project); // Close the WAL connection before the external edit.

    {
        let connection = rusqlite::Connection::open(root.join("data.sqlite3")).unwrap();
        connection
            .execute_batch("PRAGMA foreign_keys = OFF; DELETE FROM documents WHERE id = 'd1';")
            .unwrap();
    }

    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    match export_project_txt(&root, &mut store) {
        Err(ExportError::Store(error)) => {
            assert!(
                error.to_string().contains("missing document"),
                "got {error}"
            );
        }
        other => panic!("expected Store data-integrity error, got {other:?}"),
    }
    assert_eq!(
        export_file_count(&root.join("exports")),
        0,
        "a refused export leaves no file behind"
    );
}

fn export_file_count(exports_dir: &Path) -> usize {
    std::fs::read_dir(exports_dir)
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// run_export lifecycle guard (needs a mounted workbench)
// ---------------------------------------------------------------------------

/// One test window holding a workbench over a temp project (chapter_crud
/// fixture shape). / 测试窗口挂载工作台于临时项目，与 chapter_crud 挂具一致。
struct ExportFixture {
    workbench: Entity<Workbench>,
}

impl Render for ExportFixture {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.workbench.clone())
    }
}

fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (gpui_kit::AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(900.), px(700.)),
        };
        let (window, content) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            build,
        )
        .expect("open test window");
        let root: WindowHandle<Root> = window.downcast::<Root>().expect("Base Root");
        (root.into(), content)
    })
}

/// Runs one deferred-cleanup cycle so `defer_in` switch finalization lands.
/// / 跑一个延迟清理周期，使 defer_in 切章收尾执行。
fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

/// The toolbar export must refuse while the active adapter holds a failed
/// save: after a desync (the pipeline's own stop condition) `run_export`
/// aborts with a status message and writes no file, so a stale database copy
/// is never presented as the latest text.
/// / 活动适配器保存失败时工具栏导出必须拒绝：desync（管线自身的停机条件）后
/// `run_export` 以状态栏消息中止且不写文件，绝不把过期的库内文本当作最新内容。
#[gpui_kit::test]
fn run_export_refuses_after_failed_persistence(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = std::env::temp_dir().join(format!("lorea-export-stale-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&parent).unwrap();
    let opened = create_project(&parent, "StaleExport").expect("create project");
    let root = opened.paths.root.clone();

    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| ExportFixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());

    // Two chapters; the newest ("Two") stays active. One edit per update
    // cycle mirrors the dialog flow (chapter_crud pattern).
    for title in ["One", "Two"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }

    let editor = workbench.read_with(cx, |wb, _| {
        wb.active_adapter().expect("active adapter").editor.clone()
    });
    let element_id = gpui_kit::ElementId::from(("input", editor.entity_id()));

    // Real pipeline typing: folds into core, dirty, not yet flushed.
    cx.update_window(handle, |_, window, cx| {
        window.click(element_id.clone(), cx);
        let bounds = window.find(element_id.clone()).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor.clone()), window);
        input.commit_text("hello world", cx);
    })
    .unwrap();

    // Mutate the core document behind the adapter: attach an anchor, then a
    // full-cover replacement whose new bytes no longer match the anchor's
    // quote. Any later flush will be refused by the store.
    // / 绕过适配器修改 core：附加锚点后做全覆盖替换，quote 与新正文不符，
    // // 后续任何 flush 都会被存储层拒绝。
    workbench.update(cx, |wb, _| {
        let active_id = wb.active.clone().expect("active chapter");
        let document = wb
            .adapters
            .get_mut(&active_id)
            .expect("adapter")
            .core_document_mut();
        let revision = document.revision();
        let len = document.text().len();
        document
            .add_anchor(
                "tampered-anchor".into(),
                revision,
                AnchorPurpose::Annotation,
                0..5,
                0..len,
            )
            .unwrap();
        let revision = document.revision();
        document
            .apply_edit(TextEdit {
                document_id: document.id().clone(),
                base_revision: revision,
                range_utf8: 0..5,
                inserted: "HELLO".to_owned(),
                origin: EditOrigin::Replace,
                undo_group: UndoGroupId("export-test-tamper".into()),
            })
            .unwrap();
    });

    // The next editor batch trips the desync check (core text no longer
    // matches the editor rope): the adapter stops and refuses persistence.
    // / 下一次编辑批次触发 desync 检查：适配器停机并拒绝持久化。
    cx.update_window(handle, |_, window, cx| {
        let bounds = window.find(element_id.clone()).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor.clone()), window);
        input.commit_text("!", cx);
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().expect("adapter");
        assert!(
            matches!(
                adapter.failure,
                Some(lorea_app::editor_adapter::AdapterFailure::Desync(_))
            ),
            "the desync failure is stamped on the adapter"
        );
    });

    // run_export now opens the options dialog (nothing is written by it);
    // the refusal lives in `perform_export`: it aborts with a message and
    // the store keeps the pre-typing (empty) text.
    // / run_export 现在打开选项对话框（本身不写文件）；拒绝逻辑在
    // `perform_export`：以消息中止，存储层仍保持输入前的空正文。
    assert_eq!(export_file_count(&root.join("exports")), 0);
    let request = lorea_app::export::ExportRequest {
        format: lorea_app::export::ExportFormat::Txt,
        scope: lorea_app::export::ExportScope::AllChapters,
        target_dir: root.join("exports"),
        active_document_id: None,
        include_chapter_titles: true,
        chapter_separator: "

"
        .to_owned(),
    };
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.perform_export(&request, window, cx));
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert!(
            wb.status_message.contains("export aborted"),
            "status surfaces the refusal: {}",
            wb.status_message
        );
        assert!(
            !wb.status_message.contains("Exported"),
            "no false success message"
        );
    });
    assert_eq!(
        export_file_count(&root.join("exports")),
        0,
        "a refused export writes nothing"
    );
    {
        let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
        let rows = store.chapters().unwrap();
        let typed = rows.iter().find(|row| row.title == "Two").expect("row");
        let text = store.load(&typed.document_id).unwrap().unwrap().text;
        // The tampered editor state must never reach the store; only the
        // pre-tamper text may, depending on autosave timing.
        // / 被篡改的编辑器状态绝不可入库；库内至多是篡改前的正文（取决于自动保存时序）。
        assert!(
            !text.contains("HELLO"),
            "the failed edits stayed out of the store, got {text:?}"
        );
    }

    drop(workbench);
    drop(fixture);
    let _ = std::fs::remove_dir_all(&parent);
}

/// The rescue copy exports the chapter's in-memory text while persistence is
/// failed (A07): a desynced adapter still yields its latest body through
/// `rescue_export`, the regular toolbar export stays blocked, and the rescue
/// file never overwrites anything.
/// / 持久化失败时恢复副本导出内存正文（A07）：desync 的适配器仍能经
/// `rescue_export` 输出最新正文；常规工具栏导出保持拒绝；恢复副本绝不覆盖。
#[gpui_kit::test]
fn rescue_export_writes_memory_text_when_persistence_failed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = TempDir::new("rescue");
    let opened = create_project(&parent.0, "Rescue Novel").expect("create project");

    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| ExportFixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("Only".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);

    let editor = workbench.read_with(cx, |wb, _| {
        wb.active_adapter().expect("active adapter").editor.clone()
    });
    let element_id = gpui_kit::ElementId::from(("input", editor.entity_id()));
    cx.update_window(handle, |_, window, cx| {
        window.click(element_id.clone(), cx);
        let bounds = window.find(element_id.clone()).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor.clone()), window);
        input.commit_text("hello world", cx);
    })
    .unwrap();

    // Desync injection identical to the toolbar-export test above.
    // / desync 注入与上方工具栏导出测试相同。
    workbench.update(cx, |wb, _| {
        let active_id = wb.active.clone().expect("active chapter");
        let document = wb
            .adapters
            .get_mut(&active_id)
            .expect("adapter")
            .core_document_mut();
        let revision = document.revision();
        let len = document.text().len();
        document
            .add_anchor(
                "tampered-anchor".into(),
                revision,
                AnchorPurpose::Annotation,
                0..5,
                0..len,
            )
            .unwrap();
        let revision = document.revision();
        document
            .apply_edit(TextEdit {
                document_id: document.id().clone(),
                base_revision: revision,
                range_utf8: 0..5,
                inserted: "HELLO".to_owned(),
                origin: EditOrigin::Replace,
                undo_group: UndoGroupId("rescue-test-tamper".into()),
            })
            .unwrap();
    });
    cx.update_window(handle, |_, window, cx| {
        let bounds = window.find(element_id.clone()).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor.clone()), window);
        input.commit_text("!", cx);
    })
    .unwrap();

    // The regular export refuses; the rescue copy carries the live editor
    // text (not the tampered core): after a failure the editor is the only
    // trustworthy source. / 常规导出拒绝；恢复副本输出实时编辑器正文而非被
    // 篡改的 core——失败后编辑器才是可信来源。
    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().expect("adapter");
        assert!(adapter.failure.is_some(), "persistence is failed");
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            let rescue = wb.rescue_export(cx).expect("rescue export succeeds");
            let text = std::fs::read_to_string(&rescue).expect("read rescue file");
            assert!(
                text.contains("hello world!"),
                "rescue carries the live editor text: {text}"
            );
            assert!(
                !text.contains("HELLO"),
                "rescue never exports the divergent core copy: {text}"
            );
            assert!(text.contains("Only"), "rescue names the chapter: {text}");
            // The header identifies the document for recovery.
            // / 头部携带文档身份，便于恢复。
            assert!(
                text.contains("Document ID: "),
                "rescue names the document ID: {text}"
            );
            // A second rescue must never overwrite the first.
            // / 第二次恢复副本绝不覆盖第一份。
            let again = wb.rescue_export(cx).expect("second rescue");
            assert_ne!(rescue, again, "unique file names");
        });
    })
    .unwrap();
    let rescue_files = std::fs::read_dir(parent.0.join("Rescue Novel.lorea").join("exports"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("rescue-"))
        .count();
    assert_eq!(rescue_files, 2, "both rescue copies exist");
}

/// When even the rescue export cannot write (the exports directory is blocked
/// by a regular file), the failure is explicit and nothing is silently lost.
/// / 恢复导出也无法写入时（exports 目录被同名普通文件占据），失败显式上报，
/// 绝不静默丢失。
#[gpui_kit::test]
fn rescue_export_reports_disk_failure(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = TempDir::new("rescue-disk");
    let opened = create_project(&parent.0, "Rescue Disk").expect("create project");
    // Block the exports directory with a plain file: create_dir_all fails.
    // / 用普通文件堵住 exports 目录：create_dir_all 失败。
    std::fs::remove_dir(&opened.paths.exports).expect("remove exports dir");
    std::fs::write(&opened.paths.exports, "not a directory").expect("block exports dir");

    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| ExportFixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("Draft".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            let error = wb.rescue_export(cx).expect_err("blocked exports dir");
            assert!(!error.to_string().is_empty(), "explicit failure message");
        });
    })
    .unwrap();
}

/// Markdown export: document heading + `##` chapter sections, body verbatim.
/// / Markdown 导出：文档标题 + `##` 章节节，正文原样。
#[test]
fn markdown_export_renders_headings_and_verbatim_body() {
    let parent = TempDir::new("md");
    let mut opened = create_project(&parent.0, "Md Novel").expect("create project");
    let root = opened.paths.root.clone();
    let title = opened.store.project().unwrap().expect("project row").title;
    drop(opened);

    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    store.create_chapter("ch-1", "第一章", "doc-1").unwrap();
    let body = PersistedDocument {
        id: "doc-1".into(),
        revision: 1,
        text: "　　正文第一段。\n\n　　第二段。".into(),
        anchors: vec![],
    };
    store.save(&body, ExpectedRevision::Exact(0)).unwrap();

    let target = parent.0.join("custom-out");
    let request = lorea_app::export::ExportRequest {
        format: lorea_app::export::ExportFormat::Markdown,
        scope: lorea_app::export::ExportScope::AllChapters,
        target_dir: target.clone(),
        active_document_id: None,
        include_chapter_titles: true,
        chapter_separator: "

"
        .to_owned(),
    };
    let path = lorea_app::export::export_to_dir(&request, &title, &mut store).expect("md export");
    assert!(path.extension().and_then(|e| e.to_str()) == Some("md"));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# Md Novel"), "document title: {text}");
    assert!(text.contains("## 第一章"), "chapter heading: {text}");
    assert!(text.contains("正文第一段。"), "verbatim body: {text}");
}

/// Scope and target-directory options: exporting only the active chapter
/// into a custom folder writes exactly that chapter, identified by its
/// document id so duplicate titles never leak another chapter's body.
/// / 范围与目标目录选项：仅导出活动章节到自定义文件夹，按文档 ID 识别，
/// 重名章节不会泄漏彼此正文。
#[test]
fn export_to_custom_dir_with_active_chapter_scope() {
    let parent = TempDir::new("scoped");
    let mut opened = create_project(&parent.0, "Scoped Novel").expect("create project");
    let root = opened.paths.root.clone();
    let title = opened.store.project().unwrap().expect("project row").title;
    drop(opened);

    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    store.create_chapter("ch-1", "同名章节", "doc-1").unwrap();
    store.create_chapter("ch-2", "同名章节", "doc-2").unwrap();
    for (doc, text) in [("doc-1", "第一章的内容"), ("doc-2", "第二章的内容")] {
        let payload = PersistedDocument {
            id: doc.into(),
            revision: 1,
            text: text.into(),
            anchors: vec![],
        };
        store.save(&payload, ExpectedRevision::Exact(0)).unwrap();
    }

    let target = parent.0.join("elsewhere");
    let request = lorea_app::export::ExportRequest {
        format: lorea_app::export::ExportFormat::Txt,
        scope: lorea_app::export::ExportScope::ActiveChapter,
        target_dir: target.clone(),
        active_document_id: Some("doc-2".into()),
        include_chapter_titles: true,
        chapter_separator: "

"
        .to_owned(),
    };
    let path =
        lorea_app::export::export_to_dir(&request, &title, &mut store).expect("scoped export");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        text, "同名章节\n\n第二章的内容\n",
        "exactly the active chapter, identified by document id"
    );
    assert!(target.is_dir(), "custom target directory was created");
}

/// Annotation export formats carry chapter, quote, anchor state, resolution
/// and body; JSON is machine-readable and Markdown is human-readable.
/// / 批注导出携带章节、引文、锚点状态、解决状态与正文；JSON 可机读，
/// Markdown 可阅读。
#[test]
fn annotation_exports_include_quotes_states_and_bodies() {
    use lorea_app::export::{ExportFormat, ExportRequest, ExportScope, export_to_dir};
    use lorea_store::{AnnotationRow, StoredAnchor};

    let parent = TempDir::new("notes");
    let opened = create_project(&parent.0, "Notes Novel").expect("create project");
    let root = opened.paths.root.clone();
    drop(opened);
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    store.create_chapter("ch-1", "第一章", "doc-1").unwrap();
    let anchor = StoredAnchor {
        id: "a1".into(),
        document_id: "doc-1".into(),
        revision: 1,
        start_byte: 0,
        end_byte: 6,
        quote: "正文".into(),
        prefix: String::new(),
        suffix: String::new(),
        state: "Attached".into(),
        purpose: "Annotation".into(),
    };
    store
        .save(
            &PersistedDocument {
                id: "doc-1".into(),
                revision: 1,
                text: "正文".into(),
                anchors: vec![anchor.clone()],
            },
            ExpectedRevision::Exact(0),
        )
        .unwrap();
    store
        .save_annotation_bundle(
            "doc-1",
            1,
            &[anchor],
            &[AnnotationRow {
                id: "ann-1".into(),
                document_id: "doc-1".into(),
                anchor_id: "a1".into(),
                body: "重要批注".into(),
                color: "yellow".into(),
                resolved_at: None,
                created_at: 5,
                updated_at: 5,
            }],
            &[],
        )
        .unwrap();

    let destination = parent.0.join("notes-out");
    let json_path = export_to_dir(
        &ExportRequest {
            format: ExportFormat::AnnotationsJson,
            scope: ExportScope::AllChapters,
            target_dir: destination.clone(),
            active_document_id: None,
            include_chapter_titles: true,
            chapter_separator: "\n\n".into(),
        },
        "Notes Novel",
        &mut store,
    )
    .expect("json export");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    let note = &json["annotations"][0];
    assert_eq!(note["chapter"], "第一章");
    assert_eq!(note["quote"], "正文");
    assert_eq!(note["state"], "Attached");
    assert_eq!(note["body"], "重要批注");
    assert_eq!(note["resolved"], false);

    let md_path = export_to_dir(
        &ExportRequest {
            format: ExportFormat::AnnotationsMarkdown,
            scope: ExportScope::AllChapters,
            target_dir: destination,
            active_document_id: None,
            include_chapter_titles: true,
            chapter_separator: "\n\n".into(),
        },
        "Notes Novel",
        &mut store,
    )
    .expect("markdown export");
    let md = std::fs::read_to_string(&md_path).unwrap();
    assert!(md.contains("## 第一章"), "{md}");
    assert!(md.contains("> 正文"), "{md}");
    assert!(md.contains("重要批注"), "{md}");
    assert!(md.contains("未解决"), "{md}");
}

/// Chapter titles can be omitted and a custom separator inserted between
/// chapters without touching the prose itself. / 可省略章节标题并在章间插入
/// 自定义分隔符，正文本身不被改写。
#[test]
fn text_export_honours_title_and_separator_options() {
    use lorea_app::export::{ExportFormat, ExportRequest, ExportScope, export_to_dir};

    let parent = TempDir::new("options");
    let opened = create_project(&parent.0, "Options Novel").expect("create project");
    let root = opened.paths.root.clone();
    drop(opened);
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    store.create_chapter("c1", "第一章", "d1").unwrap();
    store.create_chapter("c2", "第二章", "d2").unwrap();
    store
        .save(&body("d1", 1, "第一段。"), ExpectedRevision::Exact(0))
        .unwrap();
    store
        .save(&body("d2", 1, "第二段。"), ExpectedRevision::Exact(0))
        .unwrap();
    let path = export_to_dir(
        &ExportRequest {
            format: ExportFormat::Txt,
            scope: ExportScope::AllChapters,
            target_dir: parent.0.join("options-out"),
            active_document_id: None,
            include_chapter_titles: false,
            chapter_separator: "\n---\n".into(),
        },
        "Options Novel",
        &mut store,
    )
    .expect("export");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "第一段。\n\n---\n第二段。\n");
    assert!(!text.contains("第一章"), "titles omitted: {text}");
}
