//! Native project launcher with editable locations and advisory recents.
//! / 原生项目启动器：可编辑保存位置，以及仅记录路径的最近项目列表。

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use crate::project::{self, ProjectError};
use crate::workspace::{AppView, Screen, Workbench};

/// Default creation parent; editable before any filesystem operation.
/// / 默认新建父目录；文件操作前可修改。
fn default_projects_parent() -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(home).join("Documents").join("Lorea")
}

/// The home launcher view.
/// / 首页启动器视图。
pub struct Home {
    new_name: Entity<InputState>,
    new_parent: Entity<InputState>,
    open_path: Entity<InputState>,
    app_view: Entity<AppView>,
    error_message: String,
    recents: Vec<String>,
}

impl Home {
    /// Creates the launcher with a recents list from the user config.
    /// / 从用户配置读取最近项目并创建启动器。
    pub fn new(window: &mut Window, cx: &mut Context<Self>, app_view: Entity<AppView>) -> Self {
        let config = project::load_config();
        let new_name = cx.new(|cx| InputState::new(window, cx).placeholder("例如：未完成的夏天"));
        let new_parent = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("选择或输入保存文件夹")
                .default_value(default_projects_parent().to_string_lossy().into_owned())
        });
        let open_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("粘贴 .lorea 项目文件夹路径"));
        // Keep the destination preview in sync with both editable inputs.
        // / 保存位置预览随两个输入框同步更新。
        cx.observe(&new_name, |_, _, cx| cx.notify()).detach();
        cx.observe(&new_parent, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&new_name, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.create_project(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&open_path, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.open_typed_path(window, cx);
            }
        })
        .detach();
        Self {
            new_name,
            new_parent,
            open_path,
            app_view,
            error_message: String::new(),
            recents: config.recent_projects,
        }
    }

    fn fail(&mut self, error: ProjectError, cx: &mut Context<Self>) {
        self.error_message = match error {
            ProjectError::InvalidName(_) => {
                "请输入有效的项目名，避免使用路径分隔符或特殊字符。".to_owned()
            }
            ProjectError::AlreadyExists(path) => format!(
                "此位置已存在项目，请更改名称或保存文件夹：{}",
                path.display()
            ),
            ProjectError::NotAProject(path) => format!(
                "请选择包含 project.json 的 .lorea 项目文件夹：{}",
                path.display()
            ),
            ProjectError::Locked(_) => {
                "此项目已在其他窗口或应用实例中打开，请先关闭后再试。".to_owned()
            }
            error => format!("操作未完成，请检查路径与访问权限后重试。\n{error}"),
        };
        cx.notify();
    }

    /// Creates a project under the chosen parent and opens the workbench.
    /// / 在所选父目录下创建项目并进入工作台。
    pub fn create_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_name = self.new_name.read(cx).value().trim().to_owned();
        let raw_parent = self.new_parent.read(cx).value().trim().to_owned();
        if raw_parent.is_empty() {
            self.error_message = "请选择或输入保存文件夹。".to_owned();
            cx.notify();
            return;
        }
        let parent = PathBuf::from(raw_parent);
        if !parent.is_absolute() {
            self.error_message = "保存文件夹需要完整路径，请点击“选择”或输入绝对路径。".to_owned();
            cx.notify();
            return;
        }
        match project::create_project(&parent, &raw_name) {
            Ok(opened) => self.enter_workbench(opened, window, cx),
            Err(error) => self.fail(error, cx),
        }
    }

    /// Restores a `.lorea-backup` into the current save folder and opens the
    /// restored copy. The active project (if any) is never overwritten.
    /// / 把备份恢复到当前保存文件夹并打开恢复副本，绝不覆盖既有项目。
    pub fn restore_from_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_parent = self.new_parent.read(cx).value().trim().to_owned();
        let parent = if !raw_parent.is_empty() && Path::new(&raw_parent).is_absolute() {
            PathBuf::from(raw_parent)
        } else {
            default_projects_parent()
        };
        let handle = window.window_handle();
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 .lorea-backup 文件 / Choose a .lorea-backup file".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match selection.await {
                Ok(Ok(Some(paths))) => paths.first().cloned(),
                _ => None,
            };
            let Some(archive) = picked else {
                return;
            };
            let destination = parent.clone();
            let result = cx
                .background_executor()
                .spawn(async move { crate::backup::restore_backup(&archive, &destination) })
                .await;
            match result {
                Ok(restored) => {
                    let display = crate::project::display_path(&restored);
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |home, cx| {
                            home.error_message.clear();
                            home.open_recent(&display, window, cx);
                        });
                    });
                }
                Err(error) => {
                    let _ = this.update(cx, |home, cx| {
                        home.error_message = format!(
                            "恢复失败，未改动任何既有项目。
{error}"
                        );
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Opens the project directory typed into the path input.
    /// / 打开路径输入框中的项目目录。
    pub fn open_typed_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.open_path.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            self.error_message = "请选择项目文件夹，或粘贴已有项目的完整路径。".to_owned();
            cx.notify();
            return;
        }
        self.open_recent(&raw, window, cx);
    }

    /// Validates the selected target at click time, then opens it.
    /// / 点击时校验目标目录，然后打开项目。
    pub fn open_recent(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = Path::new(path);
        if !target.is_dir() {
            self.error_message = format!(
                "找不到此项目文件夹，请确认位置或重新选择。移除记录不会删除项目文件。\n{path}"
            );
            cx.notify();
            return;
        }
        match project::open_project(target) {
            Ok(opened) => self.enter_workbench(opened, window, cx),
            Err(error) => self.fail(error, cx),
        }
    }

    /// Uses the platform folder picker for either opening or choosing a parent.
    /// / 使用系统文件夹选择器打开项目或选择新建父目录。
    fn choose_folder(&mut self, for_creation: bool, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if for_creation {
                    "选择保存文件夹"
                } else {
                    "打开 Lorea 项目"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        let value = path.to_string_lossy().into_owned();
                        this.error_message.clear();
                        if for_creation {
                            this.new_parent
                                .update(cx, |input, cx| input.set_value(value, window, cx));
                        } else {
                            this.open_path
                                .update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                            this.open_recent(&value, window, cx);
                        }
                        cx.notify();
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(error)) => {
                    this.error_message =
                        format!("无法打开文件夹选择器，请在输入框中填写路径。\n{error}");
                    cx.notify();
                }
                Err(_) => {
                    this.error_message =
                        "文件夹选择器未返回结果，请重试或手动输入路径。".to_owned();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Removes a config entry only; never touches the project directory.
    /// / 仅移除配置中的记录，绝不操作项目目录。
    fn remove_recent(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut config = project::load_config();
        let key = project::recents_key(path);
        config
            .recent_projects
            .retain(|entry| project::recents_key(entry) != key);
        match project::save_config(&config) {
            Ok(()) => {
                self.recents = config.recent_projects;
                self.error_message.clear();
                cx.notify();
            }
            Err(error) => self.fail(error, cx),
        }
    }

    /// Opens the workbench and persists the advisory recent-project entry.
    /// / 进入工作台并保存最近项目路径记录。
    fn enter_workbench(
        &mut self,
        opened: project::OpenedProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error_message.clear();
        let root = opened.paths.root.clone();
        let mut config = project::load_config();
        project::push_recent(&mut config, &root);
        let _ = project::save_config(&config);
        self.recents = config.recent_projects;

        let workbench = Workbench::start(window, cx, opened);
        let switch_target = self.app_view.downgrade();
        workbench.update(cx, |workbench, _| {
            workbench.set_switch_target(switch_target)
        });
        self.app_view.update(cx, |view, cx| {
            view.screen = Screen::Workbench(workbench);
            cx.notify();
        });
    }
}

impl Render for Home {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let raw_name = self.new_name.read(cx).value();
        let raw_parent = self.new_parent.read(cx).value();
        let destination = if raw_parent.trim().is_empty() {
            "请先选择保存文件夹".to_owned()
        } else {
            let folder = match project::validate_project_name(raw_name.trim()) {
                Ok(name) => format!("{name}.lorea"),
                Err(_) => "〈项目名〉.lorea".to_owned(),
            };
            Path::new(raw_parent.trim())
                .join(folder)
                .display()
                .to_string()
        };
        let recents = self.recents.clone();
        let error = self.error_message.clone();

        div()
            .v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    div().h_flex().gap_2()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Lorea"))
                        .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child("项目书架")),
                ),
            )
            .child(
                div()
                    .id("home-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .v_flex()
                            .w_full()
                            .max_w(px(900.))
                            .mx_auto()
                            .px(px(32.))
                            .py(px(44.))
                            .gap(px(32.))
                            .child(
                                div().v_flex().gap_3()
                                    .child(div().text_size(px(38.)).font_weight(FontWeight::SEMIBOLD).child("让故事从这里开始"))
                                    .child(div().text_size(px(14.)).text_color(theme.muted_foreground).child("新建一部作品，或继续上次的写作。项目与正文保存在你的电脑上。")),
                            )
                            .child(
                                div().h_flex().items_start().flex_wrap().gap(px(20.))
                                    .child(
                                        div().v_flex().flex_1().min_w(px(300.)).gap_4()
                                            .p(px(24.)).border_1().border_color(theme.border).rounded(px(12.))
                                            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("新建项目"))
                                            .child(div().text_size(px(13.)).text_color(theme.muted_foreground).child("为新故事留一个独立的文件夹。"))
                                            .child(
                                                div().v_flex().gap_2()
                                                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("项目名称"))
                                                    .child(Input::new(&self.new_name).w_full()),
                                            )
                                            .child(
                                                div().v_flex().gap_2()
                                                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("保存文件夹"))
                                                    .child(div().h_flex().gap_2()
                                                        .child(Input::new(&self.new_parent).flex_1().min_w_0())
                                                        .child(Button::new("choose-parent").outline().icon(IconName::Folder).label("选择").on_click(cx.listener(|this, _, _, cx| this.choose_folder(true, cx))))),
                                            )
                                            .child(
                                                div().v_flex().gap_1().min_w_0()
                                                    .child(div().text_size(px(11.)).text_color(theme.muted_foreground).child("将创建于"))
                                                    .child(div().text_size(px(12.)).child(destination)),
                                            )
                                            .child(Button::new("create-project").primary().icon(IconName::Plus).label("创建并开始写作").on_click(cx.listener(|this, _, window, cx| this.create_project(window, cx)))),
                                    )
                                    .child(
                                        div().v_flex().flex_1().min_w(px(300.)).gap_4()
                                            .p(px(24.)).border_1().border_color(theme.border).rounded(px(12.))
                                            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("打开项目"))
                                            .child(div().text_size(px(13.)).text_color(theme.muted_foreground).child("选择已有的 .lorea 文件夹，继续写作。"))
                                            .child(Button::new("browse-project").outline().icon(IconName::FolderOpen).label("选择项目文件夹").on_click(cx.listener(|this, _, _, cx| this.choose_folder(false, cx))))
                                            .child(
                                                div().v_flex().gap_2().pt_2()
                                                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("也可以直接输入路径"))
                                                    .child(Input::new(&self.open_path).w_full())
                                                    .child(Button::new("open-project").ghost().label("打开此路径").on_click(cx.listener(|this, _, window, cx| this.open_typed_path(window, cx)))),
                                            )
                                            .child(Button::new("restore-backup").outline().icon(IconName::ArchiveRestore).label("从备份恢复").on_click(cx.listener(|this, _, window, cx| this.restore_from_backup(window, cx))))
                                            .child(div().text_size(px(11.)).text_color(theme.muted_foreground).child("恢复会生成一个新项目，不覆盖现有内容。")),
                                    ),
                            )
                            .when(!error.is_empty(), |view| {
                                view.child(
                                    div().v_flex().gap_2().p_4().border_1().border_color(theme.danger).rounded(px(8.))
                                        .child(div().text_size(px(13.)).text_color(theme.danger).child(error))
                                        .child(Button::new("dismiss-home-error").ghost().small().label("收起提示").on_click(cx.listener(|this, _, _, cx| {
                                            this.error_message.clear();
                                            cx.notify();
                                        }))),
                                )
                            })
                            .child(
                                div().v_flex().gap_3()
                                    .child(
                                        div().h_flex().justify_between().items_center()
                                            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("最近项目"))
                                            .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(format!("{} 个项目", recents.len()))),
                                    )
                                    .when(recents.is_empty(), |section| {
                                        section.child(
                                            div().v_flex().gap_2().py(px(28.)).border_t_1().border_color(theme.border)
                                                .child(div().text_size(px(14.)).child("还没有打开过项目"))
                                                .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child("创建或打开项目后，它会显示在这里，方便下次继续。")),
                                        )
                                    })
                                    .children(recents.iter().enumerate().map(|(ix, path)| {
                                        let name = Path::new(path).file_name().and_then(|name| name.to_str())
                                            .map(|name| name.strip_suffix(".lorea").unwrap_or(name)).unwrap_or("未命名项目").to_owned();
                                        let open_path = path.clone();
                                        let remove_path = path.clone();
                                        div().h_flex().items_center().gap_3().p_4()
                                            .border_1().border_color(theme.border).rounded(px(10.))
                                            .child(
                                                div().v_flex().flex_1().min_w_0().gap_1()
                                                    .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(name))
                                                    .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(path.clone())),
                                            )
                                            .child(Button::new(("recent-open", ix)).outline().small().label("继续写作").on_click(cx.listener(move |this, _, window, cx| this.open_recent(&open_path, window, cx))))
                                            .child(Button::new(("recent-remove", ix)).ghost().small().label("移除记录").tooltip("仅从最近列表移除，不会删除项目文件").on_click(cx.listener(move |this, _, _, cx| this.remove_recent(&remove_path, cx))))
                                    }))
                                    .when(!recents.is_empty(), |section| section.child(div().text_size(px(11.)).text_color(theme.muted_foreground).child("移除记录仅整理此列表，不会删除磁盘上的项目。"))),
                            )
                            .child(div().pt_2().border_t_1().border_color(theme.border).text_size(px(11.)).text_color(theme.muted_foreground).child("Lorea · 本地写作工作台")),
                    ),
            )
    }
}
