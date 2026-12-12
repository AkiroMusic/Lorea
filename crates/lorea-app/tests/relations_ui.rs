//! Relations workspace state: filtering, graph focus/hops, relation CRUD and
//! pin persistence through the real workbench. / 关系工作区状态：筛选、关系图
//! 焦点/跳数、关系增删改与图钉持久化（经真实工作台）。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement as _, Point, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions, base::Root,
    div, px, size,
};
use lorea_store::EntityKind;
use uuid::Uuid;

use lorea_app::project;
use lorea_app::workspace::{Workbench, WorkspaceKind};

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
    let dir = std::env::temp_dir().join(format!("lorea-relations-ui-{tag}-{}", Uuid::new_v4()));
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
    let opened = project::create_project(&parent, "Relation Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    (handle.into(), workbench, root, parent)
}

fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

fn seed_people(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
) {
    cx.update_window(handle, |_, _window, cx| {
        workbench.update(cx, |wb, cx| {
            for (id, kind, name, document) in [
                ("r-alice", EntityKind::Person, "阿青", "doc-r-alice"),
                ("r-bob", EntityKind::Person, "白露", "doc-r-bob"),
                ("r-carol", EntityKind::Person, "陈舟", "doc-r-carol"),
            ] {
                wb.project
                    .store
                    .create_entity(id, kind, name, document, 1)
                    .unwrap();
            }
            wb.select_workspace(WorkspaceKind::Relations, cx);
            wb.reload_relations(cx);
        });
    })
    .unwrap();
}

/// The workspace loads types and entities, filters, and focuses a person; the
/// graph projection follows hop settings. / 工作区加载类型与词条、筛选并聚焦
/// 人物；关系图投影随跳数设置变化。
#[gpui_kit::test]
fn relations_workspace_filters_and_focuses_the_graph(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "filter");
    seed_people(cx, handle, &workbench);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.workspace, WorkspaceKind::Relations);
        assert!(wb.relation_types.len() >= 10, "builtin types seeded");
        assert_eq!(wb.relation_entities.len(), 3);
        assert!(
            wb.relation_focus.is_some(),
            "a person becomes the default focus"
        );
        assert_eq!(wb.relation_graph_nodes.len(), 1, "no relations yet");
    });
    // Pin the focus explicitly so the assertions do not depend on name order.
    // / 显式指定焦点，避免依赖名称排序。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.reload_relation_graph("r-alice", cx));
    })
    .unwrap();

    // Create relations through the store path the dialog uses.
    // / 经对话框使用的存储路径创建关系。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_relation("rel-1", "friend", "r-alice", "r-bob", "同行", None, "", 5)
                .unwrap();
            wb.project
                .store
                .create_relation("rel-2", "friend", "r-bob", "r-carol", "", None, "", 6)
                .unwrap();
            wb.reload_relations(cx);
        });
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.relations.len(), 2);
        assert_eq!(wb.relation_graph_nodes.len(), 2, "focus + one hop");
        assert_eq!(wb.relation_graph_edges.len(), 1);
    });

    // Two hops pull in the third person. / 两跳带入第三个人物。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.relation_graph_hops = 2;
            let focus = wb.relation_focus.clone().unwrap();
            wb.reload_relation_graph(&focus, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.relation_graph_nodes.len(), 3);
        assert_eq!(wb.relation_graph_edges.len(), 2);
    });

    // Type filter narrows the table but leaves the graph focus intact.
    // / 类型筛选只收窄表格，不改关系图焦点。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.relation_type_filter = Some("friend".to_owned());
            wb.reload_relations(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.relations.len(), 2);
        assert_eq!(wb.relation_focus.as_deref(), Some("r-alice"));
    });

    // Text search matches names and notes. / 文本搜索匹配姓名与备注。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.relation_search
                .update(cx, |input, cx| input.set_value("同行", window, cx));
            wb.relation_search_value = "同行".to_owned();
            wb.reload_relations(cx);
            wb.relation_search
                .update(cx, |input, cx| input.set_value("", window, cx));
            wb.relation_search_value.clear();
            wb.relation_type_filter = None;
            wb.reload_relations(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| assert_eq!(wb.relations.len(), 2));

    // Focus survives switching workspaces and returning. / 切换工作区后焦点保留。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.select_workspace(WorkspaceKind::Writing, cx);
            wb.select_workspace(WorkspaceKind::Relations, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.workspace, WorkspaceKind::Relations);
        assert_eq!(wb.relation_focus.as_deref(), Some("r-alice"));
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// A dragged node persists its pin; reloading the graph keeps that position
/// and the pin survives a fresh store read. / 拖动节点会持久化图钉；重载关系图
/// 保持该位置，重新打开存储仍可读到。
#[gpui_kit::test]
fn graph_pins_survive_relayout_and_reopen(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "pins");
    seed_people(cx, handle, &workbench);
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_relation("rel-1", "friend", "r-alice", "r-bob", "", None, "", 5)
                .unwrap();
            wb.reload_relations(cx);
            // Simulate the drop at the end of a node drag.
            // / 模拟节点拖动松手。
            wb.project
                .store
                .set_graph_pin("r-bob", -60.0, 120.0, 9)
                .unwrap();
            wb.reload_graph_pins();
            let focus = wb.relation_focus.clone().unwrap();
            wb.reload_relation_graph(&focus, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.graph_pins.len(), 1);
        let node = wb
            .relation_graph_nodes
            .iter()
            .find(|node| node.id == "r-bob")
            .unwrap();
        assert_eq!((node.x, node.y), (-60.0, 120.0));
    });

    // A fresh layout pass (hop change) reapplies the pin. / 换跳数重排仍应用图钉。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.relation_graph_hops = 2;
            let focus = wb.relation_focus.clone().unwrap();
            wb.reload_relation_graph(&focus, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let node = wb
            .relation_graph_nodes
            .iter()
            .find(|node| node.id == "r-bob")
            .unwrap();
        assert_eq!((node.x, node.y), (-60.0, 120.0));
    });

    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let pins = store.graph_pins().unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].entity_id, "r-bob");

    drop(store);
    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// Deleting a relation from the workspace removes it from the table and both
/// graph projections without touching the entities. / 删除关系后表格与关系图
/// 都不再显示该关系，词条本身保留。
#[gpui_kit::test]
fn deleting_a_relation_updates_table_and_graph(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "delete");
    seed_people(cx, handle, &workbench);
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_relation("rel-1", "friend", "r-alice", "r-bob", "", None, "", 5)
                .unwrap();
            wb.reload_relations(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.relations.len(), 1);
        assert_eq!(wb.relation_graph_edges.len(), 1);
    });

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project.store.delete_relation("rel-1").unwrap();
            wb.reload_relations(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert!(wb.relations.is_empty());
        assert!(wb.relation_graph_edges.is_empty());
        assert_eq!(wb.relation_entities.len(), 3, "entities are untouched");
        assert!(wb.entity_name("r-bob").is_some());
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}
