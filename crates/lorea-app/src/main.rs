//! Application entry: GPUI bootstrap, paper theme and the launcher window.
//! The workbench opens inside the same window after a project is opened
//! (v1: one project per window, plan §3.1).
//!
//! / 应用入口：GPUI 引导、纸张主题与启动窗口；项目打开后在同一窗口进入工作台。

use gpui_kit::assets::AllAssets;
use gpui_kit::component::TitleBar;
use gpui_kit::{App, AppContext as _};

use lorea_app::project;
use lorea_app::theme;
use lorea_app::workspace::{self, AppView, Screen};

fn main() {
    if std::env::args().any(|argument| argument == "--import-worker") {
        lorea_app::import_worker::run_worker();
        return;
    }
    gpui_kit::application()
        .with_assets(AllAssets)
        .run(|cx: &mut App| {
            // Required before any GPUI Component feature.
            gpui_kit::init(cx);

            // Initial window size from the user config (recents + geometry).
            let config = project::load_config();
            theme::apply_paper_theme(
                theme::PaperTheme::from_config(config.theme_mode.as_deref()),
                cx,
            );
            let [width, height] = config.window_size.unwrap_or([1180., 760.]);

            let mut options = TitleBar::window_options();
            options.window_min_size = Some(gpui_kit::size(gpui_kit::px(720.), gpui_kit::px(480.)));
            options.window_bounds = Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                origin: gpui_kit::Point::default(),
                size: gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)),
            }));

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| {
                    // The launcher needs this AppView's handle to swap the
                    // screen once a project opens; `cx.entity()` is valid
                    // during construction.
                    let app_view: gpui_kit::Entity<AppView> = cx.entity();
                    let close_target = app_view.downgrade();
                    window.on_window_should_close(cx, move |window, cx| {
                        // Record the last window size so the next launch opens
                        // at the same size; reload the config so recents and
                        // theme written during the session survive.
                        // / 关窗时记录上次窗口尺寸，下次启动按原尺寸打开；
                        // 重新读配置以保留本次会话写入的最近项目与主题。
                        let bounds = window.window_bounds().get_bounds();
                        let mut config = project::load_config();
                        config.window_size =
                            Some([bounds.size.width.as_f32(), bounds.size.height.as_f32()]);
                        let _ = project::save_config(&config);
                        let Some(view) = close_target.upgrade() else {
                            return true;
                        };
                        let workbench = match &view.read(cx).screen {
                            Screen::Home(_) => return true,
                            Screen::Workbench(workbench) => workbench.clone(),
                        };
                        workbench.update(cx, |workbench, cx| workbench.prepare_close(window, cx))
                    });
                    let home = cx.new(|cx| lorea_app::home::Home::new(window, cx, app_view));
                    AppView {
                        screen: Screen::Home(home),
                    }
                })
            })
            .expect("failed to open the Lorea window");

            // The window-close guard above blocks failed saves; the quit hook
            // also flushes every cached chapter on application-level shutdown.
            // / 关闭拦截阻止保存失败时退出；应用退出钩子另保存全部缓存章节。
            cx.on_app_quit(|cx| {
                workspace::flush_active_workbench(cx);
                std::future::ready(())
            })
            .detach();
        });
}
