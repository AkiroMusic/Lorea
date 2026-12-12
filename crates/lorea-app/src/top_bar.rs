//! Custom top bar for the workbench. The kit `TitleBar` marks its whole
//! content strip as `WindowControlArea::Drag`, and on Windows that region
//! hit-tests as HTCAPTION — the OS swallows physical mouse clicks before they
//! reach any button rendered inside it (UIA `Invoke` bypasses the hit test,
//! which is why automation did not catch this). This bar keeps the buttons in
//! plain client areas and marks only the empty filler as draggable; the
//! window controls use the platform's own Min/Max/Close areas, so the OS
//! handles their clicks and the close interception (`prepare_close`) still
//! applies.
//!
//! / 工作台自定义顶栏。kit `TitleBar` 将整条内容区标记为 `Drag`，Windows 上
//! 该区域命中为 HTCAPTION——物理点击被系统当作标题栏拖拽吞掉，不会到达其中
//! 渲染的任何按钮（UIA Invoke 绕过命中测试，因此自动化未发现）。此顶栏把按钮
//! 放回普通客户区，仅空白填充区标记为可拖拽；窗口控制按钮使用平台原生
//! Min/Max/Close 区域，系统处理点击，关闭拦截（`prepare_close`）依旧生效。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div, px,
};

use crate::workspace::Workbench;

/// Title-bar height, matching the previous kit bar so nothing else shifts.
/// / 顶栏高度，与此前 kit 标题栏一致，其余布局不受影响。
const TOP_BAR_HEIGHT: f32 = 40.0;

impl Workbench {
    /// Renders the workbench top bar: left cluster, a draggable filler, the
    /// action cluster, then the platform window controls.
    /// / 渲染工作台顶栏：左簇、可拖拽填充、动作簇，以及平台窗口控制按钮。
    pub fn render_top_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let immersive = self.immersive;

        // Left cluster: sidebar, title and immersion. In immersion the only
        // action is the explicit exit. / 左簇：侧栏、标题与沉浸；沉浸时仅保留退出。
        let left = if immersive {
            div().h_flex().flex_none().items_center().gap_1().child(
                Button::new("exit-immersive")
                    .ghost()
                    .small()
                    .label("退出沉浸 (Esc)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_immersive(cx);
                    })),
            )
        } else {
            div()
                .h_flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .small()
                        .icon(if self.sidebar_open {
                            IconName::PanelLeftClose
                        } else {
                            IconName::PanelLeftOpen
                        })
                        .label(if self.sidebar_open {
                            "侧栏"
                        } else {
                            "章节"
                        })
                        .tooltip(if self.sidebar_open {
                            "收起章节侧栏 / Collapse sidebar"
                        } else {
                            "打开章节侧栏 / Open sidebar"
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_sidebar(window, cx);
                        })),
                )
                .child(
                    div()
                        .max_w(px(260.))
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(self.project_title.clone()),
                )
                .child(
                    Button::new("toggle-immersive")
                        .ghost()
                        .small()
                        .label("沉浸")
                        .tooltip("隐藏外围导航专注写作；Esc 退出 / Focus mode; Esc exits")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_immersive(cx);
                        })),
                )
        };

        // Search is the only centered top-bar action. / 搜索是顶栏唯一居中动作。
        let search = Button::new("global-search")
            .ghost()
            .small()
            .icon(IconName::Search)
            .label("搜索")
            .tooltip(
                "全局字面搜索（Ctrl+Shift+F）：正文、批注、设定与素材，范围可定制 / \
                 Global literal search with custom scope",
            )
            .on_click(cx.listener(|this, _, window, cx| {
                crate::search_dialog::open_search_dialog(this, window, cx)
            }));

        // Right cluster: save and project actions; annotations now live beside
        // find/replace above the prose. / 右簇：保存与项目动作；批注已移到正文
        // 上方的查找替换旁。
        let right = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                Button::new("manual-save")
                    .ghost()
                    .small()
                    .icon(IconName::Save)
                    .label("保存")
                    .tooltip("立即保存当前章节")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.manual_save(window, cx);
                    })),
            )
            .child(
                Button::new("show-project-folder")
                    .ghost()
                    .small()
                    .icon(IconName::FolderOpen)
                    .label("项目目录")
                    .tooltip("在系统文件管理器中打开当前项目")
                    .on_click(cx.listener(|this, _, _, cx| {
                        // Explorer rejects verbatim paths; hand it the display
                        // spelling. / 资源管理器不接受 verbatim 路径，改传展示拼写。
                        let display = std::path::PathBuf::from(this.project.paths.display());
                        cx.open_with_system(&display);
                    })),
            )
            .child(backup_menu(cx))
            .child(
                Button::new("export-txt")
                    .ghost()
                    .small()
                    .icon(IconName::Download)
                    .label("导出")
                    .tooltip("选择格式、范围与目标文件夹后导出；成功后自动打开文件夹")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_export(window, cx);
                    })),
            );

        let maximized = window.is_maximized();
        // Equal flexible halves keep the search button exactly in the middle;
        // only the empty stretch inside the left half drags the window.
        // / 左右等宽弹性半区使搜索精确居中；仅左半区空白可拖拽窗口。
        let left_section = div()
            .h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .child(left)
            .child(
                div()
                    .id("top-bar-drag")
                    .flex_1()
                    .h_full()
                    .window_control_area(gpui_kit::WindowControlArea::Drag),
            );
        let right_section = div()
            .h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .justify_end()
            .child(right)
            .child(window_controls(maximized, cx));

        div()
            .h_flex()
            .h(px(TOP_BAR_HEIGHT))
            .flex_none()
            .bg(theme.title_bar)
            .border_b_1()
            .border_color(theme.title_bar_border)
            .pl_3()
            .child(left_section)
            .child(search)
            .child(right_section)
            .into_any_element()
    }
}

/// Backup actions: write into the project or choose another folder.
/// / 备份动作：写入项目内或另选文件夹。
fn backup_menu(cx: &Context<Workbench>) -> AnyElement {
    let now_entity = cx.entity();
    let folder_entity = cx.entity();
    let manager_entity = cx.entity();
    Button::new("backup-menu")
        .ghost()
        .small()
        .icon(IconName::Archive)
        .label("备份")
        .tooltip("完整备份：数据库快照、资源与校验清单 / Complete project backup")
        .dropdown_menu(move |menu, _, _cx| {
            let now_entity = now_entity.clone();
            let folder_entity = folder_entity.clone();
            let manager_entity = manager_entity.clone();
            menu.item(
                PopupMenuItem::new("立即备份到项目").on_click(move |_, _, cx| {
                    now_entity.update(cx, |this, cx| this.backup_now(cx));
                }),
            )
            .item(
                PopupMenuItem::new("备份到文件夹…").on_click(move |_, window, cx| {
                    folder_entity.update(cx, |this, cx| this.backup_to_dialog(window, cx));
                }),
            )
            .separator()
            .item(
                PopupMenuItem::new("管理备份…").on_click(move |_, window, cx| {
                    manager_entity.update(cx, |this, cx| this.open_backup_manager(window, cx));
                }),
            )
        })
        .into_any_element()
}

/// One platform window-control hit area. On Windows the OS handles the click
/// for these regions (HTMINBUTTON/HTMAXBUTTON/HTCLOSE); no `on_click` needed,
/// and the platform close still routes through the `on_window_should_close`
/// guard.
/// / 单个平台窗口控制命中区。Windows 上系统处理这些区域的点击
/// （HTMINBUTTON/HTMAXBUTTON/HTCLOSE），无需 `on_click`；平台关闭依旧经过
/// `on_window_should_close` 拦截。
fn window_control(
    id: &'static str,
    icon: IconName,
    area: gpui_kit::WindowControlArea,
    danger: bool,
    cx: &Context<Workbench>,
) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .id(id)
        .flex()
        .w(px(TOP_BAR_HEIGHT))
        .h_full()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .text_color(theme.foreground)
        .when(danger, |el| {
            el.hover(|style| style.bg(theme.danger).text_color(theme.danger_foreground))
        })
        .when(!danger, |el| {
            el.hover(|style| {
                style
                    .bg(theme.secondary_hover)
                    .text_color(theme.secondary_foreground)
            })
        })
        .child(Icon::new(icon).small())
        .into_any_element()
}

/// The three platform controls: minimize, maximize/restore, close.
/// / 三个平台控制按钮：最小化、最大化/还原、关闭。
fn window_controls(maximized: bool, cx: &Context<Workbench>) -> AnyElement {
    div()
        .h_flex()
        .h_full()
        .flex_shrink_0()
        .child(window_control(
            "win-min",
            IconName::WindowMinimize,
            gpui_kit::WindowControlArea::Min,
            false,
            cx,
        ))
        .child(window_control(
            "win-max",
            if maximized {
                IconName::WindowRestore
            } else {
                IconName::WindowMaximize
            },
            gpui_kit::WindowControlArea::Max,
            false,
            cx,
        ))
        .child(window_control(
            "win-close",
            IconName::WindowClose,
            gpui_kit::WindowControlArea::Close,
            true,
            cx,
        ))
        .into_any_element()
}
