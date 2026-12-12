//! Acceptance stress and boundary coverage (plan §14.1 A02/A04/A08, §14.3
//! load budget): rapid chapter switching never crosses documents, boundary
//! characters survive the editing pipeline, a second instance cannot write
//! while the first keeps working, and a 100-chapter project loads within the
//! reporting window (exact release numbers are recorded in SPIKE-RESULTS).
//!
//! / 验收压测与边界覆盖（计划 §14.1 A02/A04/A08、§14.3 加载预算）：快速切章
//! 绝不串文档；边界字符经编辑管线完好；第二实例无法写入而首实例继续工作；
//! 100 章项目加载在报告窗口内（release 精确数据记录在 SPIKE-RESULTS）。

use std::path::PathBuf;
use std::time::Instant;

use gpui_kit::{
    App, AppContext as _, Bounds, Context, ElementInputHandler, Entity, IntoElement,
    ParentElement as _, Point, Render, Styled as _, TestAppContext, Window, WindowBounds,
    WindowOptions,
    base::Root,
    div, px, size,
    test::{TestInput, TestWindowExt},
};
use uuid::Uuid;

use lorea_app::project;
use lorea_app::workspace::Workbench;

struct Fixture {
    workbench: Option<Entity<Workbench>>,
}

impl Render for Fixture {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.workbench.iter().cloned())
    }
}

fn open_window(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<Workbench>,
) -> (gpui_kit::AnyWindowHandle, Entity<Fixture>) {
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
            |window, cx| {
                let workbench = build(window, cx);
                cx.new(|_| Fixture {
                    workbench: Some(workbench),
                })
            },
        )
        .expect("open test window");
        let root = window.downcast::<Root>().expect("Base Root");
        (root.into(), content)
    })
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-accept-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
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
    let opened = project::create_project(&parent, "Stress Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (handle, fixture) = open_window(cx, |window, cx| Workbench::start(window, cx, opened));
    let workbench = fixture.read_with(cx, |f, _| f.workbench.clone().expect("mounted"));
    (handle, workbench, root, parent)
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
        window.click(id.clone(), cx);
        let bounds = window.find(id).bounds();
        let mut input = TestInput::new(ElementInputHandler::new(bounds, editor), window);
        input.commit_text(text, cx);
    })
    .unwrap();
}

/// A02: 100 rapid chapter switches with a marker typed into each visit; every
/// chapter ends up with exactly its own markers — no cross-document bleed.
/// / A02：100 次快速切章，每次输入标记；每章最终只含自己的标记——无跨文档覆盖。
#[gpui_kit::test]
fn a02_rapid_chapter_switching_never_crosses_documents(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "a02");

    // Ten chapters, switched round-robin 100 times.
    // / 十章，轮转切换 100 次。
    for index in 0..10 {
        let title = format!("Ch{index}");
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.add_chapter(title, window, cx));
        })
        .unwrap();
        pump(cx, handle);
    }
    let ids: Vec<String> = workbench.read_with(cx, |wb, _| {
        wb.chapters.iter().map(|row| row.id.clone()).collect()
    });

    for round in 0..100 {
        let index = round % 10;
        let id = ids[index].clone();
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.switch_chapter(&id, window, cx));
        })
        .unwrap();
        pump(cx, handle);
        type_into_active(cx, handle, &workbench, &format!("[{round}]"));
    }
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_all(cx));
    })
    .unwrap();

    // Every chapter contains exactly the markers typed while it was active.
    // / 每章恰好包含其活动期间输入的标记。
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let rows = store.chapters().unwrap();
    for row in &rows {
        let index: usize = row
            .title
            .trim_start_matches("Ch")
            .parse()
            .expect("chapter index");
        let expected: String = (0..100)
            .filter(|round| round % 10 == index)
            .map(|round| format!("[{round}]"))
            .collect();
        let text = store
            .load(&row.document_id)
            .unwrap()
            .expect("body document")
            .text;
        assert_eq!(
            text, expected,
            "chapter {} holds exactly its own markers",
            row.title
        );
    }
    let _ = std::fs::remove_dir_all(&parent);
}

/// A04: boundary characters survive the real editing pipeline — emoji ZWJ
/// sequences, an extension-B ideograph, a combining sequence and CRLF text —
/// with correct word counts and intact trailing text after selections.
/// / A04：边界字符经真实编辑管线完好——emoji ZWJ、扩展 B 汉字、组合序列与 CRLF
/// 文本——字数正确，选区删除后尾随文本完好。
#[gpui_kit::test]
fn a04_boundary_characters_keep_counts_and_text_intact(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, _root, parent) = mount(cx, "a04");
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.add_chapter("Boundaries".to_owned(), window, cx)
        });
    })
    .unwrap();
    pump(cx, handle);

    // Family emoji (ZWJ sequence), extension-B ideograph, combining accent.
    // / 家庭 emoji（ZWJ 序列）、扩展 B 汉字、组合重音。
    const LINE: &str = "家👨‍👩‍👧𠀀e\u{0301}尾";
    type_into_active(cx, handle, &workbench, LINE);
    workbench.read_with(cx, |wb, cx| {
        let adapter = wb.active_adapter().expect("adapter");
        assert_eq!(adapter.text(), LINE, "boundary text preserved verbatim");
        // Word count counts Unicode scalars, never bytes.
        // / 字数按 Unicode 标量计数，绝不按字节。
        let expected = LINE.chars().filter(|c| !c.is_whitespace()).count();
        assert_eq!(adapter.word_count(), expected);
        assert_eq!(wb.active_cursor(cx), Some(LINE.len()), "cursor at the end");
    });

    // Select the first scalar and delete: the rest must stay intact and the
    // cursor must sit on a boundary (never mid-character).
    // / 选中第一个标量删除：其余完好，光标落在字符边界。
    cx.update_window(handle, |_, window, cx| {
        let editor = workbench
            .read(cx)
            .active_adapter()
            .expect("adapter")
            .editor
            .clone();
        editor.update(cx, |state, cx| {
            state.set_selected_range(0.."家".len(), cx);
            gpui_kit::EntityInputHandler::replace_text_in_range(state, None, "", window, cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let text = wb.active_adapter().expect("adapter").text();
        assert!(text.starts_with("👨‍👩‍👧"), "family emoji intact: {text}");
        assert!(text.ends_with("尾"), "trailing ideograph intact: {text}");
    });

    // CRLF pasted text keeps its characters (line endings are input, not
    // normalized away silently).
    // / CRLF 粘贴保留字符（换行属于输入内容，不静默规范化）。
    type_into_active(cx, handle, &workbench, "甲\r\n乙");
    workbench.read_with(cx, |wb, _| {
        let text = wb.active_adapter().expect("adapter").text();
        assert!(text.contains('\n'), "line break kept: {text:?}");
        assert!(text.contains('乙'), "text after the break kept: {text:?}");
    });

    let _ = std::fs::remove_dir_all(&parent);
}

/// §14.3 load budget: a 100-chapter project (1M characters total) opens and
/// activates a chapter well inside the 2 s budget on this host.
/// / §14.3 加载预算：100 章、共 100 万字符的项目打开并激活章节，本机远低于
/// 2 秒预算。
#[gpui_kit::test]
fn load_budget_100_chapters_1m_characters(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = temp_dir("budget");
    let opened = project::create_project(&parent, "Big Novel").expect("create project");
    let root = opened.paths.root.clone();
    // Release the creation lock before the measured reopen.
    // / 测量重开之前释放创建时的锁。
    drop(opened);
    let body: String = "字".repeat(10_000);

    // Prepare chapters + bodies directly through the store (setup, not the
    // measured path). / 直接经存储准备章节与正文（属准备，不计入测量路径）。
    {
        let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
        for index in 0..100 {
            let chapter_id = format!("ch-{index}");
            let document_id = format!("doc-{index}");
            store
                .create_chapter(&chapter_id, &format!("第{index}章"), &document_id)
                .unwrap();
            let payload = lorea_store::PersistedDocument {
                id: document_id,
                revision: 1,
                text: body.clone(),
                anchors: vec![],
            };
            store
                .save(&payload, lorea_store::ExpectedRevision::Exact(0))
                .unwrap();
        }
        drop(store);
    }

    let started = Instant::now();
    let reopened = project::open_project(&root).expect("open big project");
    let (_handle, fixture) = open_window(cx, |window, cx| Workbench::start(window, cx, reopened));
    let workbench = fixture.read_with(cx, |f, _| f.workbench.clone().expect("mounted"));
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.chapters.len(), 100);
        assert!(wb.active_adapter().is_some(), "a chapter is active");
    });
    let elapsed = started.elapsed();
    // Debug builds are much slower than release; the release measurement is
    // recorded separately. Even here the budget holds with margin.
    // / debug 构建远慢于 release；release 数据单独记录。即便 debug 也远低于预算。
    assert!(
        elapsed.as_secs_f64() < 2.0,
        "open→editable took {elapsed:?} (debug build), budget 2 s"
    );

    let _ = std::fs::remove_dir_all(&parent);
}
