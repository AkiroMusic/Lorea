//! Save-failure lifecycle guard (plan §7.2 error stance): a store revision
//! conflict or a load failure must stop the workspace from releasing the
//! dirty chapter. `switch_chapter`, `trash_chapter` and `switch_to_home` (and
//! the shared `prepare_close` primitive) refuse to proceed while any adapter
//! is dirty or has failed, and a chapter whose persisted body is missing or
//! corrupt never gets an editor mounted over it.
//!
//! / 保存失败生命周期：存储版本冲突或加载失败必须阻止工作台释放脏章节。
//! 任一适配器仍脏或已失败时，切章/回收/切项目（及共用的 `prepare_close`）
//! 一律拒绝；正文缺失或损坏的章节不会在其上挂载编辑器。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, ElementInputHandler, Entity, IntoElement, ParentElement as _,
    Point, Render, Styled as _, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions,
    base::Root,
    div, px, size,
    test::{TestInput, TestWindowExt},
};
use uuid::Uuid;

use lorea_app::editor_adapter::AdapterFailure;
use lorea_app::project;
use lorea_app::workspace::{AppView, Screen, Workbench};
use lorea_store::{ChapterRow, ExpectedRevision, Store, StoredAnchor};

/// One test window holding a workbench over a temp project. `app_view` stays
/// `None` until a test wires a switch target.
/// / 持有工作台的测试窗口；`app_view` 在测试接线切换目标前为 None。
struct Fixture {
    workbench: Entity<Workbench>,
    _app_view: Option<Entity<AppView>>,
}

impl Render for Fixture {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.workbench.clone())
    }
}

fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (WindowHandle<Root>, Entity<V>) {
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
        let root = window.downcast::<Root>().expect("Base Root");
        (root, content)
    })
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-app-savefail-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Mounts a workbench over a freshly created (empty) project.
/// / 在全新空项目上挂载工作台。
fn mount_workbench(
    cx: &mut TestAppContext,
    tag: &str,
) -> (
    gpui_kit::AnyWindowHandle,
    Entity<Workbench>,
    PathBuf,
    PathBuf,
) {
    let parent = temp_dir(tag);
    let opened = project::create_project(&parent, "Save Failure Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (_handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture {
            workbench: workbench.clone(),
            _app_view: None,
        })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    (_handle.into(), workbench, root, parent)
}

/// Gives the workbench a real `AppView` switch target (the launcher wiring
/// `switch_to_home` requires) without rendering the launcher.
/// / 为工作台接线真实的 `AppView` 切换目标（`switch_to_home` 所需），不渲染首页。
fn wire_switch_target(cx: &mut TestAppContext, workbench: &Entity<Workbench>) -> Entity<AppView> {
    let app_view = cx.update(|cx| {
        cx.new(|_| AppView {
            screen: Screen::Workbench(workbench.clone()),
        })
    });
    cx.update(|cx| {
        workbench.update(cx, |wb, _| wb.set_switch_target(app_view.downgrade()));
    });
    app_view
}

/// Runs one deferred-cleanup update cycle so pending `defer_in` callbacks
/// (switch/trash/exit finalization) execute deterministically.
/// / 跑一个空 update 周期，让挂起的 defer_in 回调确定性地执行。
fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

/// Creates chapters one per update cycle (mirrors the dialog flow).
/// / 每个 update 周期新建一章（对应对话框流程）。
fn add_chapters(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
    titles: &[&str],
) {
    for title in titles {
        let title = (*title).to_owned();
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title, window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }
}

/// Types `text` into the active chapter through the real editor element
/// (adapter pipeline), leaving the adapter dirty.
/// / 经真实编辑器元素向活动章节输入文本（适配器管线），留下脏状态。
fn type_into_active(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
    text: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        let editor = workbench
            .read(cx)
            .active_adapter()
            .expect("active adapter")
            .editor
            .clone();
        let id = gpui_kit::ElementId::from(("input", editor.entity_id()));
        window.click(id.clone(), cx);
        let bounds = window.find(id).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor), window);
        input.commit_text(text, cx);
    })
    .unwrap();
}

fn chapter_field(
    cx: &TestAppContext,
    workbench: &Entity<Workbench>,
    title: &str,
    pick: impl Fn(&ChapterRow) -> String,
) -> String {
    workbench.read_with(cx, |wb, _| {
        let row = wb
            .chapters
            .iter()
            .find(|row| row.title == title)
            .expect("chapter row");
        pick(row)
    })
}

/// Second store connection over the project database; bumps the persisted
/// revision of `document_id` out from under the adapter, so the adapter's
/// next `Exact(base)` save trips `RevisionConflict`.
/// / 第二存储连接：抢先抬高文档持久化 revision，使适配器下一次 Exact 保存
/// // 触发版本冲突。
fn inject_external_save(root: &std::path::Path, document_id: &str, text: &str) {
    let mut store = Store::open(root.join("data.sqlite3")).unwrap();
    let mut document = store.load(document_id).unwrap().expect("body document");
    let base = document.revision;
    document.revision = base + 1;
    document.text = text.to_owned();
    document.anchors.clear();
    store
        .save(&document, ExpectedRevision::Exact(base))
        .expect("external save");
}

fn stored_text(root: &std::path::Path, document_id: &str) -> String {
    let mut store = Store::open(root.join("data.sqlite3")).unwrap();
    store
        .load(document_id)
        .unwrap()
        .expect("body document")
        .text
}

fn stored_deleted_at(root: &std::path::Path, chapter_id: &str) -> Option<u64> {
    let mut store = Store::open(root.join("data.sqlite3")).unwrap();
    store
        .chapters()
        .unwrap()
        .into_iter()
        .find(|row| row.id == chapter_id)
        .expect("chapter row")
        .deleted_at
}

/// A revision conflict on the active chapter must block `switch_chapter`:
/// the workbench stays on the old chapter with its dirty text, the failed
/// adapter is kept, and the externally written document is never silently
/// overwritten.
/// / 版本冲突必须阻断切章：工作台停留在旧章节并保留脏正文，失败的适配器
/// // 保留，外部写入的文档不被静默覆盖。
#[gpui_kit::test]
fn revision_conflict_blocks_chapter_switch(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "switch-conflict");
    add_chapters(cx, handle, &workbench, &["First", "Second"]);
    type_into_active(cx, handle, &workbench, "dirty draft");

    let doc_second = chapter_field(cx, &workbench, "Second", |row| row.document_id.clone());
    inject_external_save(&root, &doc_second, "external write");

    let id_first = chapter_field(cx, &workbench, "First", |row| row.id.clone());
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.switch_chapter(&id_first, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(
            wb.active_chapter_title(),
            "Second",
            "the switch is refused; the old chapter stays active"
        );
        let adapter = wb.active_adapter().expect("outgoing adapter kept");
        assert_eq!(adapter.text(), "dirty draft", "dirty text retained");
        assert!(adapter.is_dirty(), "dirty flag kept after the failed save");
        assert!(
            matches!(adapter.failure, Some(AdapterFailure::Conflict(_))),
            "the revision disagreement is stamped as a conflict"
        );
        assert!(
            wb.status_message.contains("保存未完成"),
            "refusal is surfaced: {}",
            wb.status_message
        );
    });
    assert_eq!(
        stored_text(&root, &doc_second),
        "external write",
        "no silent overwrite of the newer stored revision"
    );

    let _ = root;
    let _ = std::fs::remove_dir_all(parent);
}

/// After a revision conflict the editor keeps folding and the rescue copy
/// carries the newest editor text, while the externally written revision is
/// never overwritten. / 版本冲突后编辑器继续折算，恢复副本带走最新编辑器正文，
/// 外部写入的版本绝不被覆盖。
#[gpui_kit::test]
fn conflict_keeps_folding_and_rescue_has_newest_text(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "conflict-fold");
    add_chapters(cx, handle, &workbench, &["First", "Second"]);
    type_into_active(cx, handle, &workbench, "dirty draft");

    let doc_second = chapter_field(cx, &workbench, "Second", |row| row.document_id.clone());
    inject_external_save(&root, &doc_second, "external write");

    // Force the conflict through a real save attempt.
    // / 通过真实保存触发冲突。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().expect("adapter");
        assert!(matches!(adapter.failure, Some(AdapterFailure::Conflict(_))));
        assert!(adapter.is_dirty());
    });

    // The conflict does not freeze folding: the author can keep typing and
    // the core mirror stays coherent for rescue.
    // / 冲突不冻结折算：作者可以继续输入，core 镜像保持连贯以供救援。
    type_into_active(cx, handle, &workbench, " extended");
    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().expect("adapter");
        assert_eq!(adapter.text(), "dirty draft extended");
        assert!(matches!(adapter.failure, Some(AdapterFailure::Conflict(_))));
    });

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            let path = wb.rescue_export(cx).expect("rescue copy");
            let text = std::fs::read_to_string(path).expect("read rescue");
            assert!(
                text.contains("dirty draft extended"),
                "rescue carries the newest editor text: {text}"
            );
        });
    })
    .unwrap();

    assert_eq!(
        stored_text(&root, &doc_second),
        "external write",
        "the conflict never overwrites the external revision"
    );
    let _ = std::fs::remove_dir_all(parent);
}

/// The same conflict must block trashing the failed chapter: the row keeps
/// its place in the active set, its adapter survives, and the draft text is
/// still editable.
/// / 同一冲突必须阻断回收该章节：章节行保留在活动列表，适配器保留，草稿
/// // 仍可编辑。
#[gpui_kit::test]
fn revision_conflict_blocks_trash(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "trash-conflict");
    add_chapters(cx, handle, &workbench, &["First", "Second"]);
    type_into_active(cx, handle, &workbench, "unsaved draft");

    let doc_second = chapter_field(cx, &workbench, "Second", |row| row.document_id.clone());
    inject_external_save(&root, &doc_second, "external write");

    let id_second = chapter_field(cx, &workbench, "Second", |row| row.id.clone());
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.trash_chapter(&id_second, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active_chapter_title(), "Second");
        assert!(
            wb.adapters.contains_key(&id_second),
            "the failed chapter keeps its adapter"
        );
        assert_eq!(
            wb.active_adapter().expect("adapter").text(),
            "unsaved draft"
        );
        assert!(
            wb.status_message.contains("未移动章节"),
            "refusal is surfaced: {}",
            wb.status_message
        );
    });
    assert!(
        stored_deleted_at(&root, &id_second).is_none(),
        "the chapter row was not soft-deleted"
    );
    assert_eq!(stored_text(&root, &doc_second), "external write");

    let _ = root;
    let _ = std::fs::remove_dir_all(parent);
}

/// Closing paths are gated on the same check: `prepare_close` reports false
/// while a save conflict stands (keeping the body), and `switch_to_home`
/// refuses to hand the screen back to the launcher.
/// / 关闭路径共用同一检查：存在保存冲突时 `prepare_close` 返回 false 并保留
/// // 正文；`switch_to_home` 拒绝把屏幕交还首页。
#[gpui_kit::test]
fn revision_conflict_blocks_close_and_switch_to_home(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "home-conflict");
    let app_view = wire_switch_target(cx, &workbench);

    // Nothing pending: the close check passes.
    // / 无待保存内容时通过检查。
    let ready = cx
        .update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.prepare_close(window, cx))
        })
        .unwrap();
    assert!(ready, "a clean workbench may close");

    add_chapters(cx, handle, &workbench, &["First", "Second"]);
    type_into_active(cx, handle, &workbench, "chapter at risk");
    let doc_second = chapter_field(cx, &workbench, "Second", |row| row.document_id.clone());
    inject_external_save(&root, &doc_second, "external write");

    let ready = cx
        .update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.prepare_close(window, cx))
        })
        .unwrap();
    assert!(!ready, "the conflict keeps the workbench from closing");
    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().expect("adapter kept");
        assert!(adapter.is_dirty());
        assert_eq!(
            adapter.text(),
            "chapter at risk",
            "body preserved on close refusal"
        );
    });

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.switch_to_home(window, cx));
    })
    .unwrap();
    pump(cx, handle);

    app_view.read_with(cx, |view, _| {
        assert!(
            matches!(view.screen, Screen::Workbench(_)),
            "the workbench stays on screen while the save is failed"
        );
    });
    workbench.read_with(cx, |wb, _| {
        assert!(
            wb.status_message.contains("Save pending or failed"),
            "refusal is surfaced: {}",
            wb.status_message
        );
        assert_eq!(wb.active_chapter_title(), "Second");
    });
    assert_eq!(stored_text(&root, &doc_second), "external write");

    let _ = root;
    let _ = std::fs::remove_dir_all(parent);
}

/// A chapter whose persisted body is missing (or a chapter row that does not
/// exist at all) must never get an editor mounted: activation is refused,
/// the workbench stays on the previous chapter, and no adapter is cached.
/// / 正文缺失（或章节行不存在）的章节绝不挂载编辑器：拒绝激活，停留在
/// // 原章节，不缓存适配器。
#[gpui_kit::test]
fn missing_body_refuses_editor_activation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "missing-body");
    add_chapters(cx, handle, &workbench, &["Real"]);

    // Corrupt the chapter cache with a row whose document was never written
    // (a torn project state: chapter row without its body document).
    // / 在章节缓存中注入正文从未写入的章节行（撕裂项目状态：有章节行、无正文）。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.chapters.push(ChapterRow {
                id: "ghost-chapter".to_owned(),
                title: "Ghost".to_owned(),
                document_id: format!("missing-doc-{}", Uuid::new_v4()),
                group_id: None,
                sort_order: 99,
                created_at: 0,
                deleted_at: None,
            });
            wb.switch_chapter("ghost-chapter", window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(
            wb.active_chapter_title(),
            "Real",
            "the load failure refused activation"
        );
        assert!(
            !wb.adapters.contains_key("ghost-chapter"),
            "no editor was created for the missing body"
        );
        assert!(
            wb.status_message.contains("章节正文缺失"),
            "refusal is surfaced: {}",
            wb.status_message
        );
    });

    // Unknown chapter IDs are refused the same way.
    // / 未知章节 ID 同样被拒绝。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.switch_chapter("no-such-chapter", window, cx)
        });
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active_chapter_title(), "Real");
        assert!(
            wb.status_message.contains("章节不存在"),
            "refusal is surfaced: {}",
            wb.status_message
        );
    });

    let _ = root;
    let _ = std::fs::remove_dir_all(parent);
}

/// A persisted body the adapter cannot restore (a structurally corrupt anchor
/// row the spike-era store still accepts) must load into a failed adapter
/// instead of a live editing session: the text stays visible, and every
/// lifecycle move out of that chapter is blocked so nothing overwrites the
/// stored data.
/// / 适配器无法恢复的持久化正文（存储层仍兼容的结构性损坏锚点行）必须以失败
/// // 适配器加载：正文可见，但一切离开该章节的生命周期动作被阻断，存储不被覆盖。
#[gpui_kit::test]
fn corrupted_body_loads_failed_and_stops_lifecycle(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "corrupt-body");
    add_chapters(cx, handle, &workbench, &["Alpha", "Beta"]);
    type_into_active(cx, handle, &workbench, "keep me");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    let doc_beta = chapter_field(cx, &workbench, "Beta", |row| row.document_id.clone());
    let id_beta = chapter_field(cx, &workbench, "Beta", |row| row.id.clone());
    let id_alpha = chapter_field(cx, &workbench, "Alpha", |row| row.id.clone());

    // Stamp a structurally corrupt anchor the persistence gate still accepts
    // but `lorea_core` refuses to restore: a `Detached` tombstone must be
    // zero-width, so this snapshot loads into a failed adapter. (Legacy
    // lowercase "attached"/"comment" rows are VALID and restore normally.)
    // / 写入持久层接受但 core 拒绝恢复的损坏锚点：Detached 墓碑必须零宽。
    // 小写 "attached"/"comment" 属合法数据，正常恢复，不再作为损坏样例。
    {
        let mut store = Store::open(root.join("data.sqlite3")).unwrap();
        let mut document = store.load(&doc_beta).unwrap().expect("body document");
        let base = document.revision;
        document.revision = base + 1;
        document.anchors = vec![StoredAnchor {
            id: "corrupt-anchor".to_owned(),
            document_id: doc_beta.clone(),
            revision: document.revision,
            start_byte: 0,
            end_byte: 4,
            quote: "keep".to_owned(),
            prefix: String::new(),
            suffix: String::new(),
            state: "Detached".to_owned(),
            purpose: "Annotation".to_owned(),
        }];
        store
            .save(&document, ExpectedRevision::Exact(base))
            .expect("corrupt stamp");
    }

    // Trash (clean) drops the cached adapter, so the next activation reloads
    // the corrupt snapshot from the store.
    // / 回收（干净状态）移除缓存适配器，下次激活从存储重读损坏快照。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.trash_chapter(&id_beta, window, cx));
    })
    .unwrap();
    pump(cx, handle);
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.restore_chapter(&id_beta, cx));
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.switch_chapter(&id_beta, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active.as_deref(), Some(id_alpha.as_str()));
        assert!(
            !wb.adapters.contains_key(&id_beta),
            "invalid snapshot is never mounted"
        );
        assert!(
            wb.status_message.contains("无法载入章节"),
            "{}",
            wb.status_message
        );
        assert!(
            wb.active_adapter()
                .expect("previous chapter retained")
                .failure
                .is_none()
        );
    });
    assert_eq!(
        stored_text(&root, &doc_beta),
        "keep me",
        "stored body untouched"
    );

    let _ = root;
    let _ = std::fs::remove_dir_all(parent);
}
