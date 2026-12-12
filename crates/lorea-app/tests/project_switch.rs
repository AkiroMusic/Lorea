//! In-app project switching (activity-bar bottom action): the flush-first
//! pipeline must persist the dirty chapter before the workbench is dropped,
//! the OS project lock must release so the next instance can take it, and
//! returning to the same project must work repeatedly within one session.
//!
//! / 应用内切换项目（活动栏底部动作）：切换前必须先保存脏章节；工作台释放后
//! OS 项目锁随之释放，下一个实例可获取；同一会话内反复来回切换必须稳定。

use std::path::PathBuf;

use gpui_kit::test::{TestInput, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Bounds, ElementInputHandler, Entity, Point, TestAppContext, WindowBounds,
    WindowHandle, WindowOptions, base::Root, px, size,
};
use lorea_app::project;
use lorea_app::workspace::{ActiveWorkbench, AppView, Screen};

/// One test window holding the root AppView (home launcher first), built the
/// same way as main.rs.
/// / 持有根 AppView 的测试窗口（先显示首页启动器），与 main.rs 相同的构建方式。
fn open_window(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<AppView>) {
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
                // Same bootstrap as main.rs: the launcher needs the AppView
                // handle during construction.
                // / 与 main.rs 相同的引导：启动器在构造期拿到 AppView 句柄。
                cx.new(|cx| {
                    let app_view = cx.entity();
                    let home = cx.new(|cx| lorea_app::home::Home::new(window, cx, app_view));
                    AppView {
                        screen: Screen::Home(home),
                    }
                })
            },
        )
        .expect("open test window");
        let root = window.downcast::<Root>().expect("Base Root");
        (root, content)
    })
}

/// Runs one deferred-cleanup update cycle so pending `defer_in` callbacks
/// (switch finalization) execute deterministically.
/// / 跑一个空 update 周期，让挂起的 defer_in 回调确定性地执行。
fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

/// The workbench currently mounted in the AppView (panics otherwise).
/// / 取出当前挂载的工作台（否则 panic）。
fn workbench_of(
    cx: &TestAppContext,
    app_view: &Entity<AppView>,
) -> Entity<lorea_app::workspace::Workbench> {
    app_view.read_with(cx, |view, _| match &view.screen {
        Screen::Workbench(workbench) => workbench.clone(),
        Screen::Home(_) => panic!("expected a workbench on screen"),
    })
}

/// The home launcher currently mounted in the AppView (panics otherwise).
/// / 取出当前挂载的首页启动器（否则 panic）。
fn home_of(cx: &TestAppContext, app_view: &Entity<AppView>) -> Entity<lorea_app::home::Home> {
    app_view.read_with(cx, |view, _| match &view.screen {
        Screen::Home(home) => home.clone(),
        Screen::Workbench(_) => panic!("expected the home launcher on screen"),
    })
}

/// Unique temp project parent; also redirected user-config storage so the
/// launcher's save_config never touches the real `%APPDATA%` config.
/// / 唯一临时项目父目录；同时重定向用户配置存储，避免触碰真实配置。
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-app-switch-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Opens a project through the home launcher's recents action and pumps the
/// switch cycle.
/// / 经首页启动器的最近项目动作打开项目，并跑一次切换周期。
fn open_via_launcher(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    app_view: &Entity<AppView>,
    root: &std::path::Path,
) -> Entity<lorea_app::workspace::Workbench> {
    let home = home_of(cx, app_view);
    let path = root.to_string_lossy().to_string();
    cx.update_window(handle, |_, window, cx| {
        home.update(cx, |home, cx| home.open_recent(&path, window, cx));
    })
    .unwrap();
    pump(cx, handle);
    workbench_of(cx, app_view)
}

/// Switch away (dirty chapter), verify the store flushed the text, the lock
/// released and the quit-flush registration cleared; then switch back and
/// verify the text survived. Repeated twice in one session.
/// / 带脏章节切走：验证正文已入库、锁已释放、退出保存登记已清除；再切回验证
/// 正文完好。同一会话内重复两轮。
#[gpui_kit::test]
fn switch_to_home_flushes_then_reopens_repeatedly(cx: &mut TestAppContext) {
    // Redirect the user config before any launcher call so recents writes land
    // in the temp directory (test-only hook, see project::config_path).
    // / 在任何启动器调用前重定向用户配置（仅测试用钩子）。
    let scratch = temp_dir("config");
    unsafe {
        std::env::set_var("LOREA_CONFIG_PATH", scratch.join("config.json"));
    }

    cx.update(gpui_kit::init);
    let (handle, app_view) = open_window(cx);
    let handle: gpui_kit::AnyWindowHandle = handle.into();

    // Create project A on disk (its launcher recents entry is written by the
    // switch test itself when opening).
    // / 在磁盘上创建项目 A。
    let parent = temp_dir("project");
    let opened = project::create_project(&parent, "Switch Novel").expect("create project");
    let root = opened.paths.root.clone();
    drop(opened); // Only the files remain; the workbench re-opens it.

    for round in 1..=2 {
        let suffix = if round == 1 { "" } else { " v2" };
        let body = format!("persisted body{suffix}");

        // Away -> project A through the launcher.
        // / 经启动器进入项目 A。
        let workbench = open_via_launcher(cx, handle, &app_view, &root);

        // The lock is held again while the workbench lives.
        // / 工作台存活期间锁被重新持有。
        match project::open_project(&root) {
            Err(project::ProjectError::Locked(_)) => {}
            other => panic!("expected Locked while the workbench is open, got {other:?}"),
        }

        // Round 1 starts from an empty project: create the chapter that later
        // rounds reuse (round 2 reopens with the chapter already persisted and
        // activated by Workbench::start).
        // / 第一轮从空项目开始：创建后续轮次复用的章节（第二轮重开时章节已
        // // 持久化并由 Workbench::start 自动激活）。
        if round == 1 {
            cx.update_window(handle, |_, window, cx| {
                workbench.update(cx, |wb, cx| wb.add_chapter("Draft".to_owned(), window, cx));
            })
            .unwrap();
            pump(cx, handle);
        }

        // Make the chapter dirty: type through the real editor pipeline and do
        // NOT flush manually — the project switch must do it. The edit event
        // folds at the end of this update cycle, so the dirty check runs in
        // the next read.
        // / 把章节弄脏：经真实编辑器管线输入，且不手动保存——由切换负责。
        // // 编辑事件在本 update 周期结束时折算，脏检查放到下一拍读取。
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
            input.commit_text(body.as_str(), cx);
        })
        .unwrap();
        let dirty =
            workbench.read_with(cx, |wb, _| wb.active_adapter().expect("adapter").is_dirty());
        assert!(dirty, "round {round}: chapter is dirty before switching");

        // Switch to home: flush-first pipeline, then the workbench drops. The
        // test's own handle is the last strong reference after the screen
        // swap, so it must be released for `on_release` to fire.
        // / 切换回首页：先保存，再释放工作台。屏幕替换后测试持有的句柄是最后
        // // 的强引用，必须释放才能触发 on_release。
        cx.update_window(handle, |_, window, cx| {
            workbench.update(cx, |wb, cx| wb.switch_to_home(window, cx));
        })
        .unwrap();
        drop(workbench);
        pump(cx, handle);

        // The launcher is back on screen and the quit-flush registration was
        // cleared on release.
        // / 首页回到屏幕；退出保存登记已在释放时清除。
        let _ = home_of(cx, &app_view);
        cx.update(|cx| {
            let registration = cx
                .try_global::<ActiveWorkbench>()
                .and_then(|global| global.0.clone());
            assert!(
                registration.is_none(),
                "round {round}: quit-flush registration cleared on release"
            );
        });

        // The OS lock released: another instance can take it.
        // / OS 锁已释放：另一个实例可获取。
        {
            let probe = project::open_project(&root).expect("lock released after switching away");
            drop(probe);
        }

        // The dirty text was flushed before the drop.
        // / 脏正文在释放前已入库。
        {
            let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
            let rows = store.chapters().unwrap();
            let document_id = rows
                .first()
                .expect("chapter row survived the switch")
                .document_id
                .clone();
            let text = store
                .load(&document_id)
                .unwrap()
                .expect("body document")
                .text;
            assert!(
                text.contains(body.as_str()),
                "round {round}: flushed text intact, got {text:?}"
            );
        }
    }

    let _ = handle; // AnyWindowHandle is Copy; the context owns the window.
    let _ = std::fs::remove_dir_all(&parent);
    let _ = std::fs::remove_dir_all(scratch);
}
