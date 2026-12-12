//! Export options dialog: format (TXT / Markdown), scope (all chapters /
//! active chapter) and target folder. Export success reveals the target
//! folder in the system file manager so the file is visible immediately
//! instead of burying the path in a status message.
//!
//! / 导出选项对话框：格式（TXT / Markdown）、范围（全部章节 / 当前章节）与
//! 目标文件夹。导出成功后直接在系统文件管理器中打开目标文件夹，让文件立刻
//! 可见，而不是把路径埋在状态消息里。

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};

use crate::export::{ExportFormat, ExportRequest, ExportScope};
use crate::workspace::Workbench;

/// Live options of one open export dialog; held in an entity so the content
/// closure re-reads them on every dialog rebuild.
/// / 单个导出对话框的实时选项；存于实体，内容闭包每次重建时重读。
struct ExportDialogState {
    format: ExportFormat,
    scope: ExportScope,
    target: Entity<InputState>,
    /// Separator typed between chapters; empty means a blank line.
    /// / 章节之间输入的分隔符；空表示空行。
    separator: Entity<InputState>,
    /// Whether prose exports include chapter titles. / 正文导出是否含章节标题。
    include_titles: bool,
}

/// Opens the export dialog over the workbench.
/// / 在工作台上打开导出对话框。
pub fn open_export_dialog(
    workbench: &mut Workbench,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let default_dir = workbench.project.paths.exports.clone();
    let target =
        cx.new(|cx| InputState::new(window, cx).placeholder("导出目标文件夹 / Target folder"));
    target.update(cx, |input, cx| {
        input.set_value(crate::project::display_path(&default_dir), window, cx);
    });
    let separator = cx.new(|cx| InputState::new(window, cx).placeholder("章节分隔符（默认空行）"));
    let state = cx.new(|_| ExportDialogState {
        format: ExportFormat::Txt,
        scope: ExportScope::AllChapters,
        target,
        separator,
        include_titles: true,
    });
    let workbench = cx.weak_entity();
    let state_holder = state.clone();

    window.open_dialog(cx, move |dialog, _window, _cx| {
        let state = state_holder.clone();
        dialog
            .title("导出 / Export")
            .content(move |content, _window, cx| {
                let options = state.read(cx);
                let format = options.format;
                let scope = options.scope;
                let target_input = options.target.clone();
                let separator_input = options.separator.clone();
                let include_titles = options.include_titles;

                // 格式：TXT / Markdown
                let format_row = div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(option_label(cx, "格式"))
                    .child(
                        Button::new("export-fmt-txt")
                            .ghost()
                            .small()
                            .when(format == ExportFormat::Txt, |btn| btn.primary())
                            .label("TXT")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.format = ExportFormat::Txt
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("export-fmt-md")
                            .ghost()
                            .small()
                            .when(format == ExportFormat::Markdown, |btn| btn.primary())
                            .label("Markdown")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.format = ExportFormat::Markdown
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("export-fmt-notes-json")
                            .ghost()
                            .small()
                            .when(format == ExportFormat::AnnotationsJson, |btn| btn.primary())
                            .label("批注 JSON")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.format = ExportFormat::AnnotationsJson
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("export-fmt-notes-md")
                            .ghost()
                            .small()
                            .when(format == ExportFormat::AnnotationsMarkdown, |btn| {
                                btn.primary()
                            })
                            .label("批注 Markdown")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.format = ExportFormat::AnnotationsMarkdown
                                    });
                                }
                            }),
                    );

                // 范围：全部章节 / 当前章节
                let scope_row = div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(option_label(cx, "范围"))
                    .child(
                        Button::new("export-scope-all")
                            .ghost()
                            .small()
                            .when(scope == ExportScope::AllChapters, |btn| btn.primary())
                            .label("全部章节")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.scope = ExportScope::AllChapters
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("export-scope-active")
                            .ghost()
                            .small()
                            .when(scope == ExportScope::ActiveChapter, |btn| btn.primary())
                            .label("当前章节")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.scope = ExportScope::ActiveChapter
                                    });
                                }
                            }),
                    );

                // 章节选项：标题开关与分隔符（仅正文格式使用）。
                // / Chapter options: title toggle and separator (prose only).
                let chapter_row = div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(option_label(cx, "章节"))
                    .child(
                        Button::new("export-titles")
                            .ghost()
                            .small()
                            .when(include_titles, |btn| btn.primary())
                            .label("包含标题")
                            .on_click({
                                let state = state.clone();
                                move |_, _, cx| {
                                    state.update(cx, |options, _| {
                                        options.include_titles = !options.include_titles;
                                    });
                                }
                            }),
                    )
                    .child(Input::new(&separator_input).flex_1().min_w_0());

                // 目标文件夹：输入框 + 系统目录选择
                let state_browse = state.clone();
                let target_row = div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(option_label(cx, "导出到"))
                    .child(Input::new(&target_input).flex_1().min_w_0())
                    .child(
                        Button::new("export-browse")
                            .outline()
                            .small()
                            .icon(IconName::Folder)
                            .label("浏览…")
                            .on_click(move |_, window, cx| {
                                let handle = window.window_handle();
                                let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                                    files: false,
                                    directories: true,
                                    multiple: false,
                                    prompt: Some("选择导出文件夹".into()),
                                });
                                let input = state_browse.read(cx).target.clone();
                                cx.spawn(async move |cx| {
                                    let picked = match selection.await {
                                        Ok(Ok(Some(paths))) => paths.first().cloned(),
                                        _ => None,
                                    };
                                    if let Some(path) = picked {
                                        let value = crate::project::display_path(&path);
                                        let _ = handle.update(cx, |_, window, cx| {
                                            input.update(cx, |field, cx| {
                                                field.set_value(value, window, cx);
                                            });
                                        });
                                    }
                                })
                                .detach();
                            }),
                    );

                content
                    .v_flex()
                    .gap_3()
                    .text_size(px(13.))
                    .child(format_row)
                    .when(!format.is_annotations(), |content| {
                        content.child(chapter_row)
                    })
                    .child(scope_row)
                    .child(target_row)
            })
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("export-cancel")
                            .label("取消 / Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("export-run")
                            .primary()
                            .label("导出 / Export")
                            .on_click({
                                let state = state_holder.clone();
                                let workbench = workbench.clone();
                                move |_, window, cx| {
                                    let options = state.read(cx);
                                    let raw = options.target.read(cx).value().trim().to_owned();
                                    if raw.is_empty() {
                                        window.close_dialog(cx);
                                        return;
                                    }
                                    let separator =
                                        options.separator.read(cx).value().trim().to_owned();
                                    let request = ExportRequest {
                                        format: options.format,
                                        scope: options.scope,
                                        target_dir: PathBuf::from(&raw),
                                        active_document_id: None,
                                        include_chapter_titles: options.include_titles,
                                        chapter_separator: separator,
                                    };
                                    workbench
                                        .update(cx, |workbench, cx| {
                                            workbench.perform_export(&request, window, cx);
                                        })
                                        .ok();
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });
}

/// A fixed-width muted option label.
/// / 定宽弱化选项标签。
fn option_label(cx: &gpui_kit::App, text: &'static str) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    div()
        .w(px(48.))
        .flex_shrink_0()
        .text_size(px(12.))
        .text_color(theme.muted_foreground)
        .child(text)
}
