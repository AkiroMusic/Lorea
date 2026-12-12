//! Chapter CRUD through the workbench + store (task item 8): create, rename,
//! reorder (up/down fallback), soft delete and restore are reflected in the
//! store rows. The drag UX itself is GUI-interactive and stays out of the
//! automated tests (kit has no drag-reorder list; up/down buttons are the v1
//! fallback).
//!
//! / 经工作台与存储层的章节增删改查：新建/重命名/排序（上下移回退）/软删/恢复
//! 都反映到存储行。拖拽 UX 不进自动化测试。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement as _, Point, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions, base::Root,
    div, px, size,
};
use uuid::Uuid;

use lorea_app::project;
use lorea_app::workspace::Workbench;

/// One test window holding a workbench over a temp project.
/// / 持有工作台的测试窗口，项目位于临时目录。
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
    let dir = std::env::temp_dir().join(format!("lorea-app-crud-{tag}-{}", Uuid::new_v4()));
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
    let opened = project::create_project(&parent, "Crud Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    (handle.into(), workbench, root, parent)
}

/// Store-side active chapter titles in sort order.
/// / 存储侧按 sort_order 的活动章节标题。
fn stored_active_titles(root: &std::path::Path) -> Vec<String> {
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    store
        .chapters()
        .unwrap()
        .into_iter()
        .filter(|row| row.deleted_at.is_none())
        .map(|row| row.title)
        .collect()
}

/// Store-side trashed chapter titles.
/// / 存储侧回收站章节标题。
fn stored_trashed_titles(root: &std::path::Path) -> Vec<String> {
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    store
        .chapters()
        .unwrap()
        .into_iter()
        .filter_map(|row| row.deleted_at.is_some().then_some(row.title))
        .collect()
}

/// Runs one deferred-cleanup update cycle so pending `defer_in` callbacks
/// (chapter switch finalization) execute deterministically.
/// / 跑一个空 update 周期，让挂起的 defer_in 回调确定性地执行。
fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

/// Create chapters via the workbench action; each lands in the store in
/// creation order and the active chapter follows the newest one.
/// / 经工作台新建章节；存储按创建顺序落行，活动章节跟随最新章节。
#[gpui_kit::test]
fn create_chapters_reflect_in_store_rows(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "create");

    // One add per update cycle mirrors the dialog flow; switch_chapter
    // debounces while a switch is already pending.
    for title in ["One", "Two", "Three"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }

    assert_eq!(
        stored_active_titles(&root),
        vec!["One", "Two", "Three"],
        "store rows follow creation order"
    );
    workbench.read_with(cx, |wb, _| {
        let active_title = wb.active_chapter_title();
        assert_eq!(active_title, "Three", "the newest chapter is active");
        assert_eq!(wb.active_adapter().unwrap().title, "Three");
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Rename updates the store row and the adapter title mirror; duplicate
/// titles stay legal.
/// / 重命名更新存储行与适配器标题镜像；允许重名。
#[gpui_kit::test]
fn rename_chapter_updates_store_and_adapter(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "rename");

    for title in ["One", "Two"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }

    let first_id = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "One")
            .unwrap()
            .id
            .clone()
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.rename_chapter(&first_id, "Renamed".to_owned(), cx)
        });
    })
    .unwrap();

    assert_eq!(stored_active_titles(&root), vec!["Renamed", "Two"]);
    workbench.read_with(cx, |wb, _| {
        // The adapter mirror updates when the renamed chapter is loaded.
        if let Some(adapter) = wb.adapters.get(&first_id) {
            assert_eq!(adapter.title, "Renamed");
        }
    });

    // Duplicate titles are legal (IDs are independent).
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.add_chapter("Renamed".to_owned(), window, cx)
        });
    })
    .unwrap();
    pump(cx, handle);
    pump(cx, handle);
    assert_eq!(
        stored_active_titles(&root),
        vec!["Renamed", "Two", "Renamed"]
    );

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Reorder via up/down moves rewrites the full permutation in one store
/// transaction.
/// / 上移/下移经单事务重写完整排列。
#[gpui_kit::test]
fn reorder_chapters_rewrites_sort_order(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "reorder");

    for title in ["A", "B", "C"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }

    let id_b = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "B")
            .unwrap()
            .id
            .clone()
    });

    // Move B up: A, B, C -> B, A, C.
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.move_chapter(&id_b, -1, cx));
    })
    .unwrap();
    assert_eq!(stored_active_titles(&root), vec!["B", "A", "C"]);

    // Moving the first chapter up is a no-op.
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.move_chapter(&id_b, -1, cx));
    })
    .unwrap();
    assert_eq!(stored_active_titles(&root), vec!["B", "A", "C"]);

    // Move B down twice: B, A, C -> A, C, B.
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.move_chapter(&id_b, 1, cx));
        workbench.update(cx, |wb, cx| wb.move_chapter(&id_b, 1, cx));
    })
    .unwrap();
    assert_eq!(stored_active_titles(&root), vec!["A", "C", "B"]);

    // Drag-drop semantics: dropping B onto A (upward) inserts before A.
    // / 拖放语义：B 拖到 A（向上）插到 A 之前。
    let id_a = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "A")
            .unwrap()
            .id
            .clone()
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.reorder_chapter_onto(&id_b, &id_a, cx));
    })
    .unwrap();
    assert_eq!(stored_active_titles(&root), vec!["B", "A", "C"]);

    // Dropping B onto C (downward) inserts after C, reaching the end.
    // / B 拖到 C（向下）插到 C 之后，可到达列表末尾。
    let id_c = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "C")
            .unwrap()
            .id
            .clone()
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.reorder_chapter_onto(&id_b, &id_c, cx));
    })
    .unwrap();
    assert_eq!(stored_active_titles(&root), vec!["A", "C", "B"]);

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Soft delete moves the chapter into the trash section (annotations kept by
/// the schema), activation moves to the next chapter, and restore appends it
/// at the end of the active ordering.
/// / 软删除进入回收站（批注由 schema 保留），激活切到下一章，恢复排到末尾。
#[gpui_kit::test]
fn trash_and_restore_chapters(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "trash");

    for title in ["A", "B", "C"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }

    // The newest chapter (C) is active; trashing it flushes its (empty) body
    // and activates B.
    let id_c = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "C")
            .unwrap()
            .id
            .clone()
    });
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.trash_chapter(&id_c, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    assert_eq!(stored_active_titles(&root), vec!["A", "B"]);
    assert_eq!(stored_trashed_titles(&root), vec!["C"]);
    workbench.read_with(cx, |wb, _| {
        assert_eq!(
            wb.active_chapter_title(),
            "A",
            "activation moved to the first remaining chapter"
        );
        assert!(
            !wb.adapters.contains_key(&id_c),
            "trashed chapter no longer holds an adapter"
        );
    });

    // Restore puts C back at the end of the active ordering.
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.restore_chapter(&id_c, cx));
    })
    .unwrap();
    assert_eq!(stored_active_titles(&root), vec!["A", "B", "C"]);
    assert_eq!(stored_trashed_titles(&root), Vec::<String>::new());

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// EDITOR-ADAPTER.md composition boundary: switching chapters while a
/// composition is open must first unmark (keeps the composed text, ends the
/// composition), drain the flushed edits, then flush-save. The composed text
/// therefore reaches the store through the outgoing chapter.
/// / 组合态边界：组合中切章先 unmark（保留组合文本）、排干事件，再保存。
/// 组合文本经被离开章节入库。
#[gpui_kit::test]
fn switch_during_composition_flushes_composed_text(cx: &mut TestAppContext) {
    use gpui_kit::{
        ElementInputHandler,
        test::{TestInput, TestWindowExt},
    };

    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "ime-switch");

    for title in ["First", "Second"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }
    // Active chapter is Second.
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active_chapter_title(), "Second");
    });

    let editor = workbench.read_with(cx, |wb, _| {
        wb.active_adapter().expect("active adapter").editor.clone()
    });

    // Open a composition and step the preedit; do NOT commit explicitly.
    let id = gpui_kit::ElementId::from(("input", editor.entity_id()));
    cx.update_window(handle, |_, window, cx| {
        window.click(id.clone(), cx);
        let bounds = window.find(id.clone()).bounds();
        {
            let mut input =
                TestInput::new(ElementInputHandler::new(bounds, editor.clone()), window);
            input.compose_text(None, "ni", None, cx);
            input.compose_text(None, "nihao", None, cx);
        }
        let composing = workbench.read_with(cx, |wb, cx| {
            wb.active_adapter().unwrap().editor.read(cx).is_composing()
        });
        assert!(composing, "composition is open before the switch");

        let id_first = workbench
            .read(cx)
            .chapters
            .iter()
            .find(|row| row.title == "First")
            .unwrap()
            .id
            .clone();
        workbench.update(cx, |wb, cx| wb.switch_chapter(&id_first, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, cx| {
        assert_eq!(wb.active_chapter_title(), "First", "switch completed");
        let composing = wb.active_adapter().unwrap().editor.read(cx).is_composing();
        assert!(!composing, "incoming editor is not composing");
    });

    // The unmark flush retained the current preedit text (upstream #3965
    // semantics: unmark keeps the composed text, so "nihao" — the last
    // preedit step — became real text and persisted on the outgoing chapter).
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let rows = store.chapters().unwrap();
    let second = rows.iter().find(|row| row.title == "Second").unwrap();
    let text = store.load(&second.document_id).unwrap().unwrap().text;
    assert_eq!(
        text, "nihao",
        "preedit text retained by unmark and persisted on switch"
    );

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Switching chapters flushes the outgoing chapter: typed text (folded before
/// the switch) is acknowledged by the store, and the incoming chapter mounts
/// its own text.
/// / 切章即保存离开章节：切换前的输入已入库，进入章节挂载各自文本。
#[gpui_kit::test]
fn switch_chapter_flushes_outgoing_document(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "switch");

    for title in ["First", "Second"] {
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title.to_owned(), window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }

    // Type into the active chapter (Second) through the real editor element,
    // so the text flows through the adapter pipeline.
    use gpui_kit::{
        ElementInputHandler,
        test::{TestInput, TestWindowExt},
    };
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
        input.commit_text("draft text", cx);
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    // Switch to First: the flush happens during finalization.
    let id_first = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "First")
            .unwrap()
            .id
            .clone()
    });
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.switch_chapter(&id_first, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active_chapter_title(), "First");
    });

    // The outgoing chapter's body was flushed to the store before the swap.
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let titles = store.chapters().unwrap();
    let second = titles.iter().find(|row| row.title == "Second").unwrap();
    let text = store.load(&second.document_id).unwrap().unwrap().text;
    assert_eq!(text, "draft text", "outgoing chapter persisted on switch");

    // And the incoming chapter mounted its (empty) text.
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.active_adapter().unwrap().text(), "");
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Permanent delete (trash section action): after a trashed chapter gains body
/// text and annotation anchors, the delete removes the chapter row, its body
/// document and every anchor together; the confirm path reports the anchor
/// count via `Store::count_anchors`.
/// / 永久删除（回收站动作）：章节行、正文文档与批注锚点一并移除；确认路径
/// 经 `Store::count_anchors` 统计锚点数量。
#[gpui_kit::test]
fn permanent_delete_removes_chapter_document_and_anchors(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "permanent");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("Doomed".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);

    // Give the chapter a persisted body through the adapter pipeline.
    use gpui_kit::{
        ElementInputHandler,
        test::{TestInput, TestWindowExt},
    };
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
        input.commit_text("body to lose", cx);
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    // Trash it: the row leaves the active set, its adapter is dropped.
    let id = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "Doomed")
            .unwrap()
            .id
            .clone()
    });
    let document_id = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "Doomed")
            .unwrap()
            .document_id
            .clone()
    });
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.trash_chapter(&id, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    // Attach two annotation anchors directly in the store on top of the
    // persisted snapshot (phase 1 has no annotation UI; anchors travel with
    // the document). Persistence requires a strictly higher revision.
    // / 直接在存储层基于已持久化快照附加两个锚点（阶段 1 无批注 UI；锚点随
    // // 文档走）。持久化要求 revision 严格递增。
    {
        let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
        let mut document = store.load(&document_id).unwrap().expect("body document");
        let persisted = document.revision;
        document.revision = persisted + 1;
        let revision = document.revision;
        let text = document.text.clone();
        let make_anchor = |id: &str, start: usize, end: usize| lorea_store::StoredAnchor {
            id: id.to_owned(),
            document_id: document_id.clone(),
            revision,
            start_byte: start,
            end_byte: end,
            quote: text[start..end].to_owned(),
            prefix: String::new(),
            suffix: String::new(),
            state: "attached".into(),
            purpose: "comment".into(),
        };
        document.anchors = vec![
            make_anchor("anchor-b", 0, 4),
            make_anchor("anchor-e", 8, 12),
        ];
        store
            .save(&document, lorea_store::ExpectedRevision::Exact(persisted))
            .unwrap();
        assert_eq!(store.count_anchors(&document_id).unwrap(), 2);
    }

    // Confirm-side delete: the trash row's dialog calls this action.
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.permanently_delete_chapter(&id, cx));
    })
    .unwrap();

    // Chapter row, body document and anchors are all gone.
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    assert!(
        store.chapters().unwrap().iter().all(|row| row.id != id),
        "chapter row removed"
    );
    assert_eq!(store.load(&document_id).unwrap(), None, "body removed");
    assert_eq!(
        store.count_anchors(&document_id).unwrap(),
        0,
        "anchors gone"
    );
    workbench.read_with(cx, |wb, _| {
        assert!(!wb.adapters.contains_key(&id));
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Refusal path: permanent delete on a chapter that is not in the trash (the
/// active one) must surface a status-bar error and keep the chapter intact —
/// never panic.
/// / 拒绝路径：对不在回收站的章节（当前激活章）执行永久删除，必须以状态栏
/// 报错并保持章节完好，绝不 panic。
#[gpui_kit::test]
fn permanent_delete_on_active_chapter_errors(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "refuse");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("Alive".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);

    let id = workbench.read_with(cx, |wb, _| wb.active.clone().expect("active chapter"));
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.permanently_delete_chapter(&id, cx));
    })
    .unwrap();

    workbench.read_with(cx, |wb, _| {
        assert!(
            wb.status_message.contains("not in the trash"),
            "refusal is surfaced: {}",
            wb.status_message
        );
    });
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let rows = store.chapters().unwrap();
    assert_eq!(rows.len(), 1, "the chapter survives");
    assert!(rows[0].deleted_at.is_none(), "still active");
    assert_eq!(store.load(&rows[0].document_id).unwrap().unwrap().text, "");

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Inline rename is the VS Code-style path used by new chapters/groups: the
/// target is set in the tree, Enter commits to the store, Escape cancels.
/// / 内联重命名是新建章节/分组使用的 VS Code 式路径：树中设置目标，回车落库，
/// Esc 取消。
#[gpui_kit::test]
fn inline_rename_commits_chapter_and_group(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount_workbench(cx, "inline-rename");

    let _ = cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.add_chapter_group("Volume".to_owned(), None, cx);
            wb.add_chapter("Chapter".to_owned(), window, cx);
        });
    });
    pump(cx, handle);

    let chapter_id = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == "Chapter")
            .unwrap()
            .id
            .clone()
    });
    let group_id = workbench.read_with(cx, |wb, _| wb.chapter_groups[0].id.clone());

    let _ = cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.start_chapter_rename(&chapter_id, window, cx);
            assert!(wb.outline_rename_target.is_some());
            wb.outline_rename_input.update(cx, |input, cx| {
                input.set_value("Renamed chapter", window, cx);
            });
            wb.commit_outline_rename(window, cx);
            wb.start_group_rename(&group_id, window, cx);
            wb.outline_rename_input.update(cx, |input, cx| {
                input.set_value("Renamed group", window, cx);
            });
            wb.commit_outline_rename(window, cx);
            assert!(wb.outline_rename_target.is_none());
        });
    });

    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    assert_eq!(
        store
            .chapters()
            .unwrap()
            .into_iter()
            .find(|row| row.id == chapter_id)
            .unwrap()
            .title,
        "Renamed chapter"
    );
    assert_eq!(
        store
            .chapter_groups()
            .unwrap()
            .into_iter()
            .find(|group| group.id == group_id)
            .unwrap()
            .title,
        "Renamed group"
    );

    drop(store);
    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}
