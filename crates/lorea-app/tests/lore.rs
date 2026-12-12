//! Lore workspace state: list filters, detail loading, intro save and fields.
//! / 设定工作区状态：列表筛选、详情加载、介绍保存与字段。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement as _, Point, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions, base::Root,
    div, px, size, test::TestWindowExt as _,
};
use lorea_store::{EntityKind, FieldDefinitionRow};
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
            size: size(px(1000.), px(720.)),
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
    let dir = std::env::temp_dir().join(format!("lorea-lore-ui-{tag}-{}", Uuid::new_v4()));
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
    let opened = project::create_project(&parent, "Lore Novel").expect("create project");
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

/// Creating entities, filtering the list and loading a detail pane with
/// aliases, tags, fields and a saved introduction.
/// / 创建词条、筛选列表，并加载含别名、标签、字段与已存介绍的详情。
#[gpui_kit::test]
fn lore_list_filter_detail_and_intro_roundtrip(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "detail");

    // Seed entities through the same store the UI uses. / 经同一存储写入词条。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
                .unwrap();
            wb.project
                .store
                .create_entity("e2", EntityKind::Person, "林岸", "intro-2", 2)
                .unwrap();
            wb.project
                .store
                .create_entity("p1", EntityKind::Place, "云城", "intro-p", 3)
                .unwrap();
            wb.select_workspace(WorkspaceKind::Lore, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.lore_entities.len(), 2, "only active-kind persons");
        assert!(wb.lore_detail.is_none());
    });

    // Search filters names literally. / 搜索按名称字面筛选。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.lore_search.update(cx, |input, cx| {
                input.set_value("林岸", window, cx);
            });
            wb.reload_lore(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.lore_entities.len(), 1);
        assert_eq!(wb.lore_entities[0].name, "林岸");
    });

    // Clear the search and select the first person. / 清空搜索并选中第一个词条。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.lore_search
                .update(cx, |input, cx| input.set_value("", window, cx));
            wb.reload_lore(cx);
            wb.select_lore_entity("e1", window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        let detail = wb.lore_detail.as_ref().expect("detail loaded");
        assert_eq!(detail.entity.name, "林舟");
        assert_eq!(detail.entity.kind, EntityKind::Person);
        assert_eq!(detail.fields.len(), 6, "six built-in person fields");
        assert!(detail.aliases.is_empty());
    });

    // Aliases, tags and a typed value are loaded into the detail.
    // / 别名、标签与类型值进入详情。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .set_entity_aliases("e1", &["阿舟".into()])
                .unwrap();
            wb.project
                .store
                .set_entity_tags("e1", &["主角".into()], 4)
                .unwrap();
            let fields: Vec<FieldDefinitionRow> = wb
                .project
                .store
                .field_definitions(EntityKind::Person)
                .unwrap();
            let identity = fields.iter().find(|field| field.key == "identity").unwrap();
            wb.project
                .store
                .set_field_value("e1", &identity.id, "\"船工\"")
                .unwrap();
            wb.select_lore_entity("e1", window, cx);
        });
    })
    .unwrap();
    // A gallery reference resolves its immutable asset for rendering.
    // / 图集引用解析不可变资源供渲染。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .upsert_asset(&lorea_store::AssetRow {
                    id: "asset-g1".into(),
                    sha256: "c".repeat(64),
                    relative_path: "assets/cc/image.png".into(),
                    mime: "image/png".into(),
                    bytes: 10,
                    width: Some(2),
                    height: Some(2),
                    created_at: 7,
                })
                .unwrap();
            wb.project
                .store
                .add_entity_image(&lorea_store::EntityImageRow {
                    id: "img-1".into(),
                    entity_id: "e1".into(),
                    asset_id: "asset-g1".into(),
                    caption: "设定图".into(),
                    sort_order: 0,
                })
                .unwrap();
            wb.select_lore_entity("e1", window, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.lore_gallery.len(), 1);
        assert_eq!(wb.lore_gallery[0].0.caption, "设定图");
    });
    workbench.read_with(cx, |wb, _| {
        let detail = wb.lore_detail.as_ref().unwrap();
        assert_eq!(detail.aliases, vec!["阿舟".to_owned()]);
        assert_eq!(detail.tags, vec!["主角".to_owned()]);
        let identity = detail
            .fields
            .iter()
            .find(|field| field.definition.key == "identity")
            .unwrap();
        assert_eq!(identity.value, "船工");
    });

    // Save an introduction through the UI path. / 经 UI 路径保存介绍。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.lore_intro.update(cx, |editor, cx| {
                editor.set_value("他是港口的船工。", window, cx)
            });
            wb.save_lore_intro(cx);
        });
    })
    .unwrap();
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let document = store.load("intro-1").unwrap().expect("intro document");
    assert_eq!(document.text, "他是港口的船工。");
    assert_eq!(document.revision, 1);

    drop(store);
    let _ = std::fs::remove_dir_all(parent);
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
        let mut input = gpui_kit::test::TestInput::new(
            gpui_kit::ElementInputHandler::new(bounds, editor),
            window,
        );
        input.commit_text(text, cx);
    })
    .unwrap();
}

/// Explicit link creation writes an EntityName anchor and a link row in one
/// bundle; the lore detail lists the occurrence and navigating returns to the
/// chapter with the range selected.
/// / 显式链接以单包写入 EntityName 锚点与链接行；设定详情列出出场，定位回到章节
/// 并选中范围。
#[gpui_kit::test]
fn explicit_link_backlink_and_navigation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "links");
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.add_chapter("One".to_owned(), window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);
    type_into_active(cx, handle, &workbench, "林舟走过港口。");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
                .unwrap();
            let editor = wb.active_adapter().unwrap().editor.clone();
            editor.update(cx, |state, cx| state.set_selected_range(0..6, cx));
            wb.link_selection_to_entity("e1", cx);
            wb.select_workspace(WorkspaceKind::Lore, cx);
            wb.select_lore_entity("e1", window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.entity_links.len(), 1, "active-document link loaded");
        assert_eq!(wb.lore_backlinks.len(), 1, "backlink listed in lore detail");
        assert_eq!(wb.lore_backlinks[0].quote, "林舟");
        assert_eq!(wb.lore_backlinks[0].anchor_state, "Attached");
        let anchor = wb
            .active_adapter()
            .unwrap()
            .anchors()
            .find(|anchor| anchor.purpose == lorea_core::AnchorPurpose::EntityName)
            .expect("entity-name anchor");
        assert_eq!(anchor.quote, "林舟");
    });
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let links = store.entity_links_for_target("e1").unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].origin, "Explicit");
    assert_eq!(links[0].chapter_title, "One");
    drop(store);

    // Navigating from the backlink returns to writing and selects the range.
    let hit = workbench.read_with(cx, |wb, _| wb.lore_backlinks[0].clone());
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.navigate_entity_link(&hit, window, cx));
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, cx| {
        assert_eq!(wb.workspace, WorkspaceKind::Writing);
        assert_eq!(wb.active_adapter().unwrap().selection_range(cx), Some(0..6));
    });

    // A14: changing linked text inside the range makes the entity link
    // NeedsReview instead of silently reporting a confirmed occurrence.
    // / A14：改写链接范围内的文字后实体链接转为待复核，绝不继续冒充确认命中。
    cx.update_window(handle, |_, window, cx| {
        let editor = workbench.read(cx).active_adapter().unwrap().editor.clone();
        editor.update(cx, |state, cx| state.set_selected_range(0..6, cx));
        let id = gpui_kit::ElementId::from(("input", editor.entity_id()));
        let bounds = window.find(id).bounds();
        let mut input = gpui_kit::test::TestInput::new(
            gpui_kit::ElementInputHandler::new(bounds, editor),
            window,
        );
        input.commit_text("李四", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let anchor = wb
            .active_adapter()
            .unwrap()
            .anchors()
            .find(|anchor| anchor.purpose == lorea_core::AnchorPurpose::EntityName)
            .expect("entity anchor");
        assert_eq!(anchor.state.status, lorea_core::AnchorStatus::NeedsReview);
    });

    let _ = std::fs::remove_dir_all(parent);
}

/// Global literal search and result navigation across prose and lore.
/// / 全书字面搜索与正文/设定结果跳转。
#[gpui_kit::test]
fn global_search_navigates_prose_and_lore(cx: &mut TestAppContext) {
    use lorea_store::SearchScope;

    cx.update(gpui_kit::init);
    let (handle, workbench, _root, parent) = mount(cx, "search");
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.add_chapter("One".to_owned(), window, cx);
            wb.project
                .store
                .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
                .unwrap();
        });
    })
    .unwrap();
    pump(cx, handle);
    type_into_active(cx, handle, &workbench, "林舟走过港口。");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    let hits = workbench.update(cx, |wb, _| wb.search_project("林舟", SearchScope::All));
    assert!(
        hits.iter().any(|hit| hit.kind == "Prose"),
        "prose hit: {hits:?}"
    );
    let prose = hits
        .iter()
        .find(|hit| hit.kind == "Prose")
        .cloned()
        .expect("prose result");
    let lore = hits
        .iter()
        .find(|hit| hit.kind == "Lore")
        .cloned()
        .expect("lore result");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.open_search_hit(&prose, window, cx));
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, cx| {
        assert_eq!(wb.workspace, WorkspaceKind::Writing);
        assert_eq!(wb.active_chapter_title(), "One");
        assert_eq!(wb.active_adapter().unwrap().selection_range(cx), Some(0..6));
    });

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.open_search_hit(&lore, window, cx));
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.workspace, WorkspaceKind::Lore);
        assert_eq!(wb.lore_selected.as_deref(), Some("e1"));
    });

    let _ = std::fs::remove_dir_all(parent);
}

/// Materials workspace: a committed source exposes chunks, a chunk becomes an
/// excerpt card, and inserting it lands in the prose with provenance.
/// / 素材工作区：已提交来源暴露块，块生成摘录卡，插入正文并记录来源。
#[gpui_kit::test]
fn materials_source_excerpt_and_insertion(cx: &mut TestAppContext) {
    use lorea_store::{AssetRow, SourceRow};

    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "materials");
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("One".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);
    type_into_active(cx, handle, &workbench, "开头。");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .upsert_asset(&AssetRow {
                    id: "asset-1".into(),
                    sha256: "b".repeat(64),
                    relative_path: "assets/bb/source.txt".into(),
                    mime: "text/plain".into(),
                    bytes: 12,
                    width: None,
                    height: None,
                    created_at: 1,
                })
                .unwrap();
            wb.project
                .store
                .create_source(
                    &SourceRow {
                        id: "source-1".into(),
                        asset_id: "asset-1".into(),
                        title: "来源".into(),
                        author: String::new(),
                        source_url: String::new(),
                        original_filename: "source.txt".into(),
                        sha256: "b".repeat(64),
                        parser_version: "lorea-import/1".into(),
                        extraction_status: "committed".into(),
                        active_extraction_id: Some("ex-1".into()),
                        imported_at: 2,
                        chunk_count: 0,
                    },
                    "ex-1",
                    "[]",
                    &[("char:0".into(), "摘录文字".into())],
                )
                .unwrap();
            wb.select_workspace(WorkspaceKind::Materials, cx);
            wb.reload_materials(cx);
            wb.select_materials_source("source-1", cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.sources.len(), 1);
        assert_eq!(wb.materials_chunks.len(), 1);
    });

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.create_excerpt_from_chunk("source-1:chunk:0", cx)
        });
    })
    .unwrap();
    let excerpt_id = workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.excerpts.len(), 1);
        wb.excerpts[0].id.clone()
    });
    let hits = workbench.update(cx, |wb, _| {
        wb.search_project("摘录文字", lorea_store::SearchScope::All)
    });
    assert!(
        hits.iter().any(|hit| hit.kind == "Excerpt"),
        "materials are searchable: {hits:?}"
    );
    assert!(
        hits.iter().any(|hit| hit.kind == "Source"),
        "source title is searchable: {hits:?}"
    );
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.insert_excerpt(&excerpt_id, window, cx));
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.workspace, WorkspaceKind::Writing);
        let text = wb.active_adapter().unwrap().text().to_owned();
        assert!(text.contains("摘录文字"), "inserted prose: {text}");
    });
    cx.update_window(handle, |_, window, cx| {
        window.press("ctrl-z", cx);
    })
    .unwrap();
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        let text = wb.active_adapter().unwrap().text().to_owned();
        assert!(
            !text.contains("摘录文字"),
            "one undo removes the excerpt insertion: {text}"
        );
    });
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    assert_eq!(store.excerpt_insertions(&excerpt_id).unwrap().len(), 1);

    drop(store);
    let _ = std::fs::remove_dir_all(parent);
}

/// Automatic mentions stay candidates until confirmed; two entities sharing a
/// name produce two candidates at the same range, and ignoring one keeps the
/// other. / 自动提及在确认前只是候选；同名两词条在同一范围产生两条候选，忽略
/// 一条不影响另一条。
#[gpui_kit::test]
fn mention_candidates_require_confirmation_and_keep_ambiguity(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "candidates");
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.add_chapter("One".to_owned(), window, cx));
    })
    .unwrap();
    pump(cx, handle);
    type_into_active(cx, handle, &workbench, "林舟走过港口。");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_active(cx));
    })
    .unwrap();

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
                .unwrap();
            wb.project
                .store
                .create_entity("e2", EntityKind::Place, "林舟", "intro-2", 1)
                .unwrap();
            wb.select_workspace(WorkspaceKind::Lore, cx);
            wb.select_lore_entity("e1", window, cx);
            wb.scan_mention_candidates(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let visible = wb
            .lore_candidates
            .iter()
            .filter(|(row, _, _)| !row.ignored)
            .count();
        assert_eq!(visible, 2, "ambiguous name yields two candidates");
        let rows = wb
            .lore_candidates
            .iter()
            .filter(|(row, _, _)| !row.ignored)
            .collect::<Vec<_>>();
        assert_eq!(rows[0].0.start_byte, rows[1].0.start_byte);
    });
    let (confirm_id, other_id) = workbench.read_with(cx, |wb, _| {
        let rows = wb
            .lore_candidates
            .iter()
            .filter(|(row, _, _)| !row.ignored)
            .collect::<Vec<_>>();
        (rows[0].0.id.clone(), rows[1].0.id.clone())
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.confirm_mention_candidate(&confirm_id, cx);
            wb.ignore_mention_candidate(&other_id, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.entity_links.len(), 1, "confirmation creates one link");
        assert_eq!(
            wb.lore_candidates
                .iter()
                .filter(|(row, _, _)| !row.ignored)
                .count(),
            0,
            "both candidates are settled"
        );
    });
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let links = store.entity_links_for_target("e1").unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(store.entity_links_for_target("e2").unwrap().len(), 0);

    drop(store);
    let _ = std::fs::remove_dir_all(parent);
}

/// Double-clicking a metadata row or the entity title opens the same editor
/// as its trailing button, so a freshly created entity can be filled in
/// without hunting for the small controls. / 双击元数据行或标题与右侧按钮
/// 打开同一编辑器，新建词条无需寻找小按钮即可填写。
#[gpui_kit::test]
fn double_click_opens_attribute_editors(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;

    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "double-click");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("dc1", EntityKind::Person, "沈岚", "dc-intro", 1)
                .unwrap();
            wb.select_workspace(WorkspaceKind::Lore, cx);
            wb.reload_lore(cx);
            wb.select_lore_entity("dc1", window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    let field_id = workbench.read_with(cx, |wb, _| {
        wb.lore_detail.as_ref().unwrap().fields[0]
            .definition
            .id
            .clone()
    });

    // A single click only selects; it must not open an editor by accident.
    // / 单击只选中，不应意外打开编辑器。
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let row_id = format!("lore-field-row-{field_id}");
        window.click(row_id, cx);
        assert!(
            !window.has_active_dialog(cx),
            "a single click leaves the editor closed"
        );
    })
    .unwrap();
    pump(cx, handle);

    let cases = [
        (format!("lore-field-row-{field_id}"), "lore-field-cancel"),
        ("lore-aliases-row".to_owned(), "lore-list-cancel"),
        ("lore-tags-row".to_owned(), "lore-list-cancel"),
        ("lore-title-block".to_owned(), "lore-rename-cancel"),
    ];
    for (row, cancel) in cases {
        cx.update_window(handle, |_, window, cx| {
            window.double_click(row.clone(), cx);
            assert!(
                window.has_active_dialog(cx),
                "double-clicking {row} opens an editor"
            );
            assert!(
                window.try_find(cancel).is_some(),
                "double-clicking {row} opens the expected editor ({cancel})"
            );
            window.click(cancel, cx);
        })
        .unwrap();
        // Let the exit transition unmount the dialog before the next click.
        // / 等退出动画卸载对话框，再进行下一次点击。
        cx.background_executor
            .advance_clock(std::time::Duration::from_secs(1));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        pump(cx, handle);
        workbench.read_with(cx, |_, _| {});
        cx.update_window(handle, |_, window, cx| {
            assert!(
                !window.has_active_dialog(cx),
                "the editor for {row} closed before the next case"
            );
        })
        .unwrap();
    }

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}
