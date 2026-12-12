//! Session restore (plan §3.3): reopening a project resumes the last active
//! chapter, and switching chapters restores that chapter's saved cursor
//! offset (UTF-8 bytes, clamped to a char boundary). State lives in the
//! project database (migration 0003), never in the user config.
//!
//! / 会话恢复（计划 §3.3）：重开项目回到上次活动章节；切章恢复该章保存的
//! 光标偏移（UTF-8 字节，clamp 到字符边界）。状态存项目数据库（迁移 0003），
//! 不放用户配置。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, ElementInputHandler, Entity, IntoElement, ParentElement as _,
    Point, Render, Styled as _, TestAppContext, Window, WindowBounds, WindowOptions,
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
        let root = window.downcast::<Root>().expect("Base Root");
        (root.into(), content)
    })
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-app-session-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
    // A full-app cycle flushes pending entity releases (the old workbench
    // dropping its project lock) that a window-only pass may not.
    // / 全应用周期冲刷挂起的实体释放（旧工作台的项目锁），仅窗口级冲刷可能不够。
    cx.update(|_| {});
}

/// Drops the fixture's workbench handle so the OS project lock releases and
/// the same project can be reopened in a fresh window.
/// / 释放 fixture 持有的工作台句柄，OS 项目锁随之释放，可在新窗口重开。
fn release_workbench(cx: &mut TestAppContext, fixture: &Entity<Fixture>) {
    // `notify` forces a re-render; without it the window's cached element
    // tree keeps the old `Entity<Workbench>` alive and the project lock with
    // it. / `notify` 触发重渲染；否则窗口缓存的元素树继续持有旧 Entity 与项目锁。
    fixture.update(cx, |fixture, cx| {
        fixture.workbench = None;
        cx.notify();
    });
}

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

fn switch_to(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    workbench: &Entity<Workbench>,
    title: &str,
) {
    let id = workbench.read_with(cx, |wb, _| {
        wb.chapters
            .iter()
            .find(|row| row.title == title)
            .expect("chapter row")
            .id
            .clone()
    });
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| wb.switch_chapter(&id, window, cx));
    })
    .unwrap();
    pump(cx, handle);
}

/// Reopening resumes the last active chapter, and the chapter left mid-text
/// comes back with its cursor at the saved UTF-8 offset.
/// / 重开回到上次活动章节；中途离开的章节光标回到保存的 UTF-8 偏移。
#[gpui_kit::test]
fn session_restore_reopens_active_chapter_and_cursor(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = temp_dir("resume");
    let opened = project::create_project(&parent, "Session Novel").expect("create project");
    let root = opened.paths.root.clone();

    // Six CJK characters = 18 UTF-8 bytes; park the cursor after four of
    // them (12 bytes in, on a char boundary).
    // / 六个汉字共 18 字节；光标停在第四个字之后（第 12 字节，字符边界）。
    const BODY: &str = "山有木兮木有枝";
    const CURSOR: usize = 12;

    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture {
            workbench: Some(workbench.clone()),
        })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone().expect("mounted"));
    add_chapters(cx, handle, &workbench, &["第一章", "第二章"]);

    // Leave the second chapter mid-text, then move to the first chapter and
    // park its cursor; switching away must persist both facts.
    // / 在第二章输入并留在其中，再切到第一章停好光标；切走时两者都应入库。
    // Both chapters get text so each holds a meaningful parked cursor.
    // / 两章都有正文，光标停靠才有意义。
    switch_to(cx, handle, &workbench, "第一章");
    type_into_active(cx, handle, &workbench, "白日依山尽");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_all(cx));
    })
    .unwrap();
    switch_to(cx, handle, &workbench, "第二章");
    type_into_active(cx, handle, &workbench, BODY);
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_all(cx));
    })
    .unwrap();

    switch_to(cx, handle, &workbench, "第一章");
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.set_active_cursor(CURSOR, window, cx);
            let restored = wb.active_cursor(cx);
            assert_eq!(restored, Some(CURSOR), "cursor set on the first chapter");
        });
    })
    .unwrap();

    // Switching to the second chapter saves the first chapter's cursor and
    // makes the second chapter the "last active" one.
    // / 切到第二章：第一章光标入库，第二章成为"上次活动章节"。
    switch_to(cx, handle, &workbench, "第二章");
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.flush_all(cx));
    })
    .unwrap();
    release_workbench(cx, &fixture);
    drop(workbench);
    // One update cycle flushes the entity release, which drops the project
    // lock; reopening before that would hit `Locked`.
    // / 一次 update 周期冲刷实体释放，项目锁随之解除；否则重开会撞锁。
    pump(cx, handle);

    // A brand-new workbench over the same project resumes the session.
    // / 同一项目上全新的工作台恢复会话。
    let reopened = project::open_project(&root).expect("reopen");
    let (handle2, fixture2) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, reopened);
        cx.new(|_| Fixture {
            workbench: Some(workbench.clone()),
        })
    });
    let workbench2 =
        fixture2.read_with(cx, |fixture, _| fixture.workbench.clone().expect("mounted"));
    workbench2.read_with(cx, |wb, _| {
        assert_eq!(
            wb.active_chapter_title(),
            "第二章",
            "the last active chapter is restored"
        );
    });
    switch_to(cx, handle2, &workbench2, "第一章");
    workbench2.read_with(cx, |wb, cx| {
        assert_eq!(
            wb.active_cursor(cx),
            Some(CURSOR),
            "the parked cursor is restored on a char boundary"
        );
    });

    let _ = std::fs::remove_dir_all(&parent);
}

/// A saved session pointing at a chapter that no longer exists (deleted, or
/// a torn write) falls back to the first chapter instead of failing.
/// / 保存的会话指向已不存在的章节（被删除或写入撕裂）时回落第一章，不报错。
#[gpui_kit::test]
fn missing_state_falls_back_to_first_chapter(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = temp_dir("fallback");
    let opened = project::create_project(&parent, "Fallback Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (_handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture {
            workbench: Some(workbench.clone()),
        })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone().expect("mounted"));
    add_chapters(cx, _handle, &workbench, &["A", "B", "C"]);
    release_workbench(cx, &fixture);
    drop(workbench);
    pump(cx, _handle);

    // The last chapter created ("C") is what the session records; plant a
    // stale id instead, simulating a chapter deleted outside this session.
    // / 创建三章后会话记录的是 "C"；这里改植一个失效 ID，模拟会话之外删除的章节。
    {
        let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
        store
            .set_state("active_chapter_id", "ghost-chapter")
            .unwrap();
    }

    let reopened = project::open_project(&root).expect("reopen");
    let (_handle2, _fixture2) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, reopened);
        cx.new(|_| Fixture {
            workbench: Some(workbench.clone()),
        })
    });
    let workbench2 =
        _fixture2.read_with(cx, |fixture, _| fixture.workbench.clone().expect("mounted"));
    workbench2.read_with(cx, |wb, _| {
        assert_eq!(
            wb.active_chapter_title(),
            "A",
            "falls back to the first chapter"
        );
    });

    let _ = std::fs::remove_dir_all(&parent);
}

/// Immersive mode (§3.1) hides the chrome without disturbing the editor:
/// toggling on/off keeps the adapters, the active chapter and typing alive,
/// and Esc exits instead of closing anything.
/// / 沉浸模式（§3.1）隐藏外围而不扰动编辑器：往返切换保留适配器、活动章节与
/// 输入能力，Esc 退出而不关闭任何内容。
#[gpui_kit::test]
fn immersive_roundtrip_keeps_editor_alive(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let parent = temp_dir("immersive");
    let opened = project::create_project(&parent, "Immersive Novel").expect("create project");

    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture {
            workbench: Some(workbench.clone()),
        })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone().expect("mounted"));
    add_chapters(cx, handle, &workbench, &["Only"]);

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| wb.toggle_immersive(cx));
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert!(wb.immersive, "immersive on");
        assert!(wb.active_adapter().is_some(), "the editor stays mounted");
    });

    // Typing keeps working while the chrome is hidden.
    // / 外围隐藏时输入照常工作。
    type_into_active(cx, handle, &workbench, "深呼吸写作");
    workbench.read_with(cx, |wb, _| {
        let adapter = wb.active_adapter().expect("adapter");
        assert!(adapter.is_dirty(), "typing folded in while immersive");
    });

    // A real Esc keystroke (not a method call) exits immersive mode while the
    // editor has focus, restoring the chrome without closing the project.
    // / 编辑器获焦时真实 Esc 按键（而非直接调用方法）退出沉浸并恢复外围，
    // 不关闭项目。
    cx.simulate_keystrokes(handle, "escape");
    workbench.read_with(cx, |wb, _| {
        assert!(!wb.immersive, "the Esc keystroke exited immersive mode");
        assert!(wb.active_adapter().is_some(), "the editor survives exit");
        assert!(
            wb.active_adapter().expect("adapter").is_dirty(),
            "the typed text survives"
        );
    });

    let _ = std::fs::remove_dir_all(&parent);
}
