//! Annotation and finite-history end-to-end tests over the real editor
//! pipeline and SQLite project: create/edit/resolve/delete/overlap, rebind a
//! detached anchor, and restore a checkpoint while preserving later notes.
//! / 批注与有限历史的端到端测试：真实编辑器与 SQLite 项目上的增删改查、
//! 重叠、失联重绑，以及恢复检查点时保留后建批注。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, ElementInputHandler, Entity, IntoElement, ParentElement as _,
    Point, Render, Styled as _, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions,
    base::Root,
    div, px, size,
    test::{TestInput, TestWindowExt},
};
use uuid::Uuid;

use lorea_app::project;
use lorea_app::workspace::Workbench;
use lorea_core::AnchorStatus;

struct Fixture {
    workbench: Entity<Workbench>,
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
            size: size(px(1100.), px(760.)),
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
        (window.downcast::<Root>().expect("Base Root"), content)
    })
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-annotations-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn mount(
    cx: &mut TestAppContext,
    tag: &str,
) -> (
    gpui_kit::AnyWindowHandle,
    Entity<Workbench>,
    PathBuf,
    PathBuf,
) {
    let parent = temp_dir(tag);
    let opened = project::create_project(&parent, "Annotation Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    (handle.into(), workbench, root, parent)
}

fn add_chapter(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
) {
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("One".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);
}

fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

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
        editor.update(cx, |state, cx| state.focus(window, cx));
        let bounds = window.find(id).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor), window);
        input.commit_text(text, cx);
    })
    .unwrap();
}

fn select(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
    range: std::ops::Range<usize>,
) {
    cx.update_window(handle, |_, window, cx| {
        let editor = workbench
            .read(cx)
            .active_adapter()
            .expect("active adapter")
            .editor
            .clone();
        editor.update(cx, |state, cx| {
            state.focus(window, cx);
            state.set_selected_range(range, cx);
        });
    })
    .unwrap();
}

fn add_annotation(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
    body: &str,
    range: std::ops::Range<usize>,
) {
    select(cx, handle, workbench, range);
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.annotation_input.update(cx, |input, cx| {
                input.set_value(body, window, cx);
            });
            wb.add_annotation(window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);
}

fn anchors(workbench: &Entity<Workbench>, cx: &TestAppContext) -> Vec<lorea_core::Anchor> {
    workbench.read_with(cx, |wb, _| {
        wb.active_adapter()
            .expect("adapter")
            .anchors()
            .cloned()
            .collect()
    })
}

/// Overlapping note ranges coexist, and edit/resolve/delete keep body,
/// anchors and store rows consistent.
/// / 重叠批注共存；编辑、解决、删除保持正文、锚点与存储行一致。
#[gpui_kit::test]
fn annotation_crud_overlap_and_anchor_bundle(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "crud");
    add_chapter(cx, handle, &workbench);
    type_into_active(cx, handle, &workbench, "hello world");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    add_annotation(cx, handle, &workbench, "first note", 0..5);
    add_annotation(cx, handle, &workbench, "second note", 3..8);
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.annotations.len(), 2, "both overlapping notes exist");
    });
    let live = anchors(&workbench, cx);
    assert_eq!(live.len(), 2);
    assert!(
        live.iter()
            .all(|anchor| anchor.state.status == AnchorStatus::Attached),
        "both anchors are attached"
    );

    // (The document ID is a UUID; read it from the adapter.)
    let document_id =
        workbench.read_with(cx, |wb, _| wb.active_adapter().unwrap().document_id.clone());
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let store_rows = store.annotations(&document_id).unwrap();
    assert_eq!(store_rows.len(), 2);
    assert!(store_rows.iter().all(|row| row.body.contains("note")));
    let _ = store_rows;
    drop(store);

    // Edit one note's body; resolution flips; delete removes the row + anchor.
    // / 编辑一条批注正文；解决状态切换；删除同时移除行与锚点。
    let first_id = workbench.read_with(cx, |wb, _| wb.annotations[0].id.clone());
    let second_id = workbench.read_with(cx, |wb, _| wb.annotations[1].id.clone());
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.update_annotation_body(&first_id, "revised note".to_owned(), cx);
            wb.toggle_annotation_resolved(&first_id, cx);
            wb.delete_annotation(&second_id, cx);
        });
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.annotations.len(), 1);
        assert_eq!(wb.annotations[0].body, "revised note");
        assert!(wb.annotations[0].resolved_at.is_some());
    });
    assert_eq!(anchors(&workbench, cx).len(), 1, "deleted anchor removed");

    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let rows = store.annotations(&document_id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].body, "revised note");
    assert!(rows[0].resolved_at.is_some());
    assert_eq!(store.count_anchors(&document_id).unwrap(), 1);
    drop(store);
    let _ = std::fs::remove_dir_all(parent);
}

/// A fully deleted annotation anchor detaches but keeps its note; selecting new
/// text and rebinding reattaches it with fresh evidence and persists the state.
/// / 原文全删后锚点失联但批注保留；选中新文字重绑后重新附着并持久化。
#[gpui_kit::test]
fn detached_annotation_rebinds_to_a_new_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "rebind");
    add_chapter(cx, handle, &workbench);
    type_into_active(cx, handle, &workbench, "keep this phrase");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();
    add_annotation(cx, handle, &workbench, "explain", 5..9);

    // Select "this" and delete it. / 选中 "this" 删除。
    select(cx, handle, &workbench, 5..9);
    cx.update_window(handle, |_, window, cx| {
        window.press("backspace", cx);
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active_adapter().unwrap().text(), "keep  phrase");
        let anchor = wb.active_adapter().unwrap().anchors().next().unwrap();
        assert_eq!(anchor.state.status, AnchorStatus::Detached);
        assert_eq!(wb.annotations.len(), 1, "note content survives detachment");
    });

    // Type replacement text, select it, rebind. / 输入替代文字，选中并重绑。
    select(cx, handle, &workbench, 5..5);
    type_into_active(cx, handle, &workbench, "that");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();
    select(cx, handle, &workbench, 5..9);
    let annotation_id = workbench.read_with(cx, |wb, _| wb.annotations[0].id.clone());
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.rebind_annotation(&annotation_id, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        let anchor = wb.active_adapter().unwrap().anchors().next().unwrap();
        assert_eq!(anchor.state.status, AnchorStatus::Attached);
        assert_eq!(anchor.state.range_utf8, 5..9);
        assert_eq!(anchor.quote, "that");
    });
    let document_id =
        workbench.read_with(cx, |wb, _| wb.active_adapter().unwrap().document_id.clone());
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let stored = store.load(&document_id).unwrap().unwrap();
    let anchor = stored
        .anchors
        .iter()
        .find(|anchor| anchor.quote == "that")
        .expect("rebound anchor persisted");
    assert_eq!(anchor.state, "Attached");
    let _ = std::fs::remove_dir_all(parent);
}

/// Restoring a checkpoint rewrites the prose, restores anchors that existed at
/// that checkpoint, and keeps annotations created later (detached for rebind).
/// / 恢复检查点写回正文、恢复当时存在的锚点，并保留后建批注（转为待重绑）。
#[gpui_kit::test]
fn history_restore_keeps_later_annotations(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, _root, parent) = mount(cx, "history");
    add_chapter(cx, handle, &workbench);
    type_into_active(cx, handle, &workbench, "alpha beta");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    // Note before the first checkpoint (present in its snapshot).
    // / 第一份检查点之前创建的批注（存在于快照中）。
    add_annotation(cx, handle, &workbench, "kept", 0..5);
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.checkpoint_active_history("manual", cx));
    })
    .unwrap();

    // A later note is not in the checkpoint. / 后建批注不在检查点内。
    add_annotation(cx, handle, &workbench, "later", 6..10);
    // Put the caret after the text; the annotation left "beta" selected.
    // / 把光标移到文末；创建批注时 "beta" 仍处于选中状态。
    select(cx, handle, &workbench, 10..10);
    type_into_active(cx, handle, &workbench, " gamma");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.flush_active(cx);
            wb.checkpoint_active_history("manual", cx);
        });
    })
    .unwrap();

    let version = workbench.read_with(cx, |wb, _| {
        wb.history
            .iter()
            .find(|version| version.text == "alpha beta")
            .cloned()
            .expect("pre-append checkpoint")
    });
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.restore_history_version(&version.id, window, cx)
        });
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().unwrap();
        assert_eq!(adapter.text(), "alpha beta", "prose restored");
        assert_eq!(wb.annotations.len(), 2, "both notes survive the restore");
        let mut states: Vec<(String, AnchorStatus)> = adapter
            .anchors()
            .map(|anchor| (anchor.quote.clone(), anchor.state.status))
            .collect();
        states.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(
            states.contains(&("alpha".to_owned(), AnchorStatus::Attached)),
            "checkpoint-time anchor restored: {states:?}"
        );
        assert!(
            states.contains(&("beta".to_owned(), AnchorStatus::Detached)),
            "later anchor kept but detached: {states:?}"
        );
        assert!(
            wb.history
                .iter()
                .any(|version| version.text == "alpha beta gamma"),
            "the pre-restore state remains recoverable: {:?}",
            wb.history
                .iter()
                .map(|version| (
                    version.text.clone(),
                    version.reason.clone(),
                    version.revision
                ))
                .collect::<Vec<_>>()
        );
    });
    let _ = std::fs::remove_dir_all(parent);
}

/// Restoring a checkpoint re-attaches the explicit entity-link anchors the
/// snapshot preserved, so a link keeps its binding instead of becoming a
/// detached tombstone. / 恢复检查点会重新附着快照中保存的显式实体链接锚点：
/// 链接保持绑定，而不是变成失联墓碑。
#[gpui_kit::test]
fn history_restore_reattaches_entity_link_anchors(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "link-restore");
    add_chapter(cx, handle, &workbench);
    type_into_active(cx, handle, &workbench, "alpha beta");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    // Link "beta" to an entity, then checkpoint the bound state.
    // / 把 "beta" 显式链接到词条，再为该绑定状态建立检查点。
    select(cx, handle, &workbench, 6..10);
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("e1", lorea_store::EntityKind::Person, "Beta", "intro-1", 1)
                .unwrap();
            wb.link_selection_to_entity("e1", cx);
        });
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.entity_links.len(), 1, "link created and loaded");
        assert_eq!(wb.entity_links[0].anchor_state, "Attached");
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.checkpoint_active_history("manual", cx));
    })
    .unwrap();

    // Extend the prose after the checkpoint. / 检查点之后继续写正文。
    select(cx, handle, &workbench, 10..10);
    type_into_active(cx, handle, &workbench, " gamma");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    let version = workbench.read_with(cx, |wb, _| {
        wb.history
            .iter()
            .find(|version| version.text == "alpha beta")
            .cloned()
            .expect("pre-append checkpoint")
    });
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.restore_history_version(&version.id, window, cx)
        });
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().unwrap();
        assert_eq!(adapter.text(), "alpha beta", "prose restored");
        let anchor = adapter
            .anchors()
            .find(|anchor| anchor.purpose == lorea_core::AnchorPurpose::EntityName)
            .expect("entity-link anchor survives the restore");
        assert_eq!(
            anchor.state.status,
            AnchorStatus::Attached,
            "link stays bound"
        );
        assert_eq!(anchor.state.range_utf8, 6..10);
        assert_eq!(anchor.quote, "beta");
        assert_eq!(
            wb.entity_links[0].anchor_state, "Attached",
            "reloaded link frames the restored anchor"
        );
    });
    // Persisted state: the link's anchor row is Attached, not a tombstone.
    // / 持久层：链接锚点行为 Attached，而非失联墓碑。
    let document_id =
        workbench.read_with(cx, |wb, _| wb.active_adapter().unwrap().document_id.clone());
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let links = store.entity_links_for_document(&document_id).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].anchor_state, "Attached");
    assert_eq!(links[0].quote, "beta");
    drop(store);
    let _ = std::fs::remove_dir_all(parent);
}
