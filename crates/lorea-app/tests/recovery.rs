//! Crash-recovery snapshot lifecycle: write/read/verify, staleness against a
//! real store, and discard. / 崩溃恢复快照生命周期：写入/读取/校验、对照真实
//! 存储的新旧判定与丢弃。

use std::{fs, path::PathBuf};

use gpui_kit::{
    AppContext as _, Bounds, ElementInputHandler, Entity, Point, Window,
    prelude::*,
    px, size,
    test::{TestInput, TestWindowExt},
};
use lorea_app::recovery::{
    MAX_RECOVERY_BYTES, clear_snapshot, collect_stale, discard, read_snapshot, snapshot_path,
    write_snapshot,
};
use lorea_app::workspace::Workbench;
use lorea_store::{ExpectedRevision, PersistedDocument, Store};

struct TempProject(PathBuf);

impl TempProject {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("lorea-recovery-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp project");
        Self(path)
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn seeded_store(root: &TempProject, document_id: &str, revisions: u64) -> Store {
    let mut store = Store::open(root.0.join("data.sqlite3")).expect("open store");
    store
        .create_project("p", "Recovery")
        .expect("create project");
    store
        .create_chapter("ch-1", "第一章", document_id)
        .expect("create chapter");
    for (index, expected) in (0..revisions).enumerate() {
        let document = PersistedDocument {
            id: document_id.to_owned(),
            revision: expected + 1,
            text: format!("第 {index} 版正文。"),
            anchors: Vec::new(),
        };
        store
            .save(&document, ExpectedRevision::Exact(expected))
            .expect("save document");
    }
    store
}

#[test]
fn snapshot_round_trips_and_verifies() {
    let project = TempProject::new("roundtrip");
    let text = "未保存的正文，含中文与 emoji ✍。";
    write_snapshot(&project.0, "doc-1", 7, text).expect("write snapshot");
    let snapshot = read_snapshot(&snapshot_path(&project.0, "doc-1")).expect("read snapshot");
    assert_eq!(snapshot.document_id, "doc-1");
    assert_eq!(snapshot.base_revision, 7);
    assert_eq!(snapshot.text, text);
    assert_eq!(snapshot.format_version, 1);
    assert!(!snapshot.captured_at.is_empty());

    // Tampering breaks the checksum. / 篡改破坏校验。
    let path = snapshot_path(&project.0, "doc-1");
    let raw = fs::read_to_string(&path).expect("read raw");
    let tampered = raw.replace("未保存", "已篡改");
    fs::write(&path, tampered).expect("write tampered");
    assert!(read_snapshot(&path).is_err(), "checksum mismatch must fail");
}

#[test]
fn stale_snapshots_are_detected_against_the_store() {
    let project = TempProject::new("stale");
    let mut store = seeded_store(&project, "doc-live", 3);
    store
        .create_chapter("ch-2", "第二章", "doc-gone")
        .expect("create doomed chapter");
    // Permanently delete the chapter so its document row cascades away.
    // / 彻底删除章节，使文档行级联消失。
    store.soft_delete_chapter("ch-2").expect("trash chapter");
    store
        .delete_chapter_permanently("ch-2")
        .expect("purge chapter");
    store
        .create_chapter("ch-3", "第三章", "doc-old")
        .expect("create old chapter");
    for (index, expected) in (0..2).enumerate() {
        let document = PersistedDocument {
            id: "doc-old".to_owned(),
            revision: expected + 1,
            text: format!("旧 {index} 版。"),
            anchors: Vec::new(),
        };
        store
            .save(&document, ExpectedRevision::Exact(expected))
            .expect("save old document");
    }

    // Newer than the stored revision → stale. / 比已存版本新 → 过期待恢复。
    write_snapshot(&project.0, "doc-live", 5, "更新的未存内容").expect("write newer");
    // Older than the stored revision → ignored. / 比已存版本旧 → 忽略。
    write_snapshot(&project.0, "doc-old", 1, "旧内容").expect("write older");
    // Document row is gone → orphan. / 文档行已消失 → 孤儿。
    write_snapshot(&project.0, "doc-gone", 9, "孤儿内容").expect("write orphan");

    let stale = collect_stale(&project.0, &mut store).expect("collect stale");
    let ids: Vec<&str> = stale
        .iter()
        .map(|entry| entry.snapshot.document_id.as_str())
        .collect();
    assert!(ids.contains(&"doc-live"));
    assert!(ids.contains(&"doc-gone"));
    assert!(!ids.contains(&"doc-old"), "older snapshot must be ignored");
    let orphan = stale
        .iter()
        .find(|e| e.snapshot.document_id == "doc-gone")
        .expect("orphan");
    assert!(orphan.orphan);
    let live = stale
        .iter()
        .find(|e| e.snapshot.document_id == "doc-live")
        .expect("live");
    assert!(!live.orphan);
    assert_eq!(live.snapshot.text, "更新的未存内容");
}

#[test]
fn oversized_buffers_are_refused_and_clear_removes_files() {
    let project = TempProject::new("oversize");
    let oversized = "字".repeat((MAX_RECOVERY_BYTES + 1) as usize);
    write_snapshot(&project.0, "doc-big", 1, &oversized).expect("refusal is not an error");
    assert!(
        !snapshot_path(&project.0, "doc-big").exists(),
        "oversized buffer must not be mirrored"
    );

    write_snapshot(&project.0, "doc-1", 1, "待清除").expect("write");
    clear_snapshot(&project.0, "doc-1");
    assert!(
        !snapshot_path(&project.0, "doc-1").exists(),
        "clear must remove the file"
    );

    // discard() also works on an arbitrary stale path. / discard() 同样适用于任意路径。
    write_snapshot(&project.0, "doc-2", 1, "待丢弃").expect("write");
    discard(&snapshot_path(&project.0, "doc-2"));
    assert!(!snapshot_path(&project.0, "doc-2").exists());
}

/// One test window holding a workbench, mirroring the daily-backup fixture.
/// / 持有工作台的测试窗口；结构与每日备份挂具一致。
/// The autosave tick mirrors a dirty document into `recovery/` on its first
/// pass, and clears the file once the save commits. / 自动保存节拍首轮把脏文档
/// 镜像进 recovery/，提交落库后清除。
#[gpui_kit::test]
fn autosave_tick_mirrors_dirty_document_and_clears_after_commit(cx: &mut gpui_kit::TestAppContext) {
    let parent = std::env::temp_dir().join(format!("lorea-recovery-mount-{}", std::process::id()));
    let _ = fs::remove_dir_all(&parent);
    fs::create_dir_all(&parent).expect("temp parent");
    // CJK project name mirrors real projects. / 中文项目名对应真实项目。
    let mut opened =
        lorea_app::project::create_project(&parent, "验收测试").expect("create project");
    // A fresh GUI project ships with its first chapter; mirror that here.
    // / 全新 GUI 项目自带第一章；此处同样预置。
    opened
        .store
        .create_chapter("ch-1", "第一章", "doc-1")
        .expect("seed chapter");
    opened
        .store
        .save(
            &PersistedDocument {
                id: "doc-1".to_owned(),
                revision: 1,
                text: String::new(),
                anchors: Vec::new(),
            },
            ExpectedRevision::Exact(0),
        )
        .expect("seed document");
    let root = opened.paths.root.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        lorea_app::theme::apply_paper_theme(lorea_app::theme::PaperTheme::Light, cx);
    });
    struct Fixture {
        workbench: Entity<Workbench>,
    }
    impl gpui_kit::Render for Fixture {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            gpui_kit::div().size_full().child(self.workbench.clone())
        }
    }
    let (handle, fixture) = {
        cx.update(|cx| {
            let bounds = Bounds {
                origin: Point::default(),
                size: size(px(900.), px(700.)),
            };
            let (window, content) = gpui_kit::open_window(
                gpui_kit::WindowOptions {
                    window_bounds: Some(gpui_kit::WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let workbench = Workbench::start(window, cx, opened);
                    cx.new(|_| Fixture { workbench })
                },
            )
            .expect("open test window");
            let root = window
                .downcast::<gpui_kit::base::Root>()
                .expect("Base Root");
            (root.into(), content)
        })
    };
    let workbench: Entity<Workbench> =
        fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    // The first chapter activates via a deferred step; let it land.
    // / 第一章经延迟步骤激活；先等它落地。
    cx.run_until_parked();

    // Render a frame so the editor element has bounds, then commit text
    // through the real InputHandler protocol.
    // / 先渲染一帧让编辑器元素有布局，再经真实 InputHandler 协议提交文本。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let editor = workbench
            .read_with(cx, |wb, _| {
                wb.active_adapter().map(|adapter| adapter.editor.clone())
            })
            .unwrap_or_else(|| {
                panic!(
                    "active adapter must exist; state={:?}",
                    workbench.read_with(cx, |wb, _| (
                        wb.chapters.len(),
                        wb.active.clone(),
                        wb.adapters.len()
                    ))
                )
            });
        let id: gpui_kit::ElementId = ("input", editor.entity_id()).into();
        let bounds = window.find(id).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor.clone()), window);
        input.commit_text("未保存的段落，崩溃前写下的句子。", cx);
    })
    .unwrap();

    // One tick: the dirty document is mirrored.
    // / 一个节拍：脏文档被镜像。
    // One tick: the dirty document is mirrored.
    // / 一个节拍：脏文档被镜像。
    workbench.update(cx, |wb, cx| wb.autosave_tick(cx));
    cx.run_until_parked();

    let document_id = workbench.read_with(cx, |wb, _| {
        wb.active_adapter()
            .map(|adapter| adapter.document_id.clone())
            .unwrap_or_default()
    });
    let file = snapshot_path(&root, &document_id);
    assert!(file.exists(), "dirty document must be mirrored: {file:?}");
    let snapshot = read_snapshot(&file).expect("parse snapshot");
    let persisted = workbench.read_with(cx, |wb, cx_| {
        wb.active_adapter()
            .map(|adapter| (adapter.persisted_revision(), adapter.editor_text(cx_)))
            .unwrap()
    });
    assert_eq!(
        snapshot.base_revision, persisted.0,
        "snapshot rides on the persisted revision"
    );
    assert!(
        snapshot.text.contains("崩溃前写下的句子"),
        "snapshot text is the live editor buffer"
    );
    assert_eq!(snapshot.text, persisted.1, "snapshot equals editor text");

    // Flush the save, then the next tick clears the file: it is no longer
    // newer than the stored document. / 冲刷保存后，下一节拍清除文件：它不再比
    // 已存正文新。
    workbench.update(cx, |wb, cx| wb.flush_all(cx));
    cx.run_until_parked();
    workbench.update(cx, |wb, cx| wb.autosave_tick(cx));
    cx.run_until_parked();
    assert!(
        !file.exists(),
        "committed snapshot must be cleared after the save lands"
    );
    let _ = fs::remove_dir_all(parent);
}
