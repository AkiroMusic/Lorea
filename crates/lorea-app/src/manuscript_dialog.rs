//! Manuscript import dialog: pick a TXT / Markdown / DOCX file, split it into
//! chapters inside the worker subprocess, preview the plan, then commit it as
//! a new volume. The original file is never modified.
//! / 旧稿导入对话框：选择 TXT / Markdown / DOCX 文件，经 worker 子进程切分
//! 章节，预览计划后作为新卷写入。原文件不做任何修改。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, WindowExt as _};
use gpui_kit::{
    AppContext as _, Context, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use lorea_import::ImportFormat;

use crate::manuscript_import::{ImportPlan, commit, plan_from_extracted};
use crate::workspace::Workbench;

/// Preview chapters displayed before the plan is written; the full list stays
/// in the entity. / 写入前展示的章节预览；完整计划保存在实体中。
struct ManuscriptPreview {
    plan: ImportPlan,
}

/// How many chapter rows the preview lists before an ellipsis line.
/// / 预览最多列出的章节行数，超出显示省略行。
const PREVIEW_ROWS: usize = 200;

impl Workbench {
    /// Opens the file picker, extracts the manuscript in the worker
    /// subprocess and opens the preview dialog.
    /// / 打开文件选择器，经 worker 子进程解析旧稿并打开预览对话框。
    pub fn open_manuscript_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let handle = window.window_handle();
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择旧稿文件（TXT / Markdown / DOCX）".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match selection.await {
                Ok(Ok(Some(paths))) => paths.first().cloned(),
                _ => None,
            };
            let Some(path) = picked else {
                return;
            };
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_default();
            let format = match extension.as_str() {
                "txt" | "md" | "markdown" => ImportFormat::Txt,
                "docx" => ImportFormat::Docx,
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.status_message =
                            "旧稿导入仅支持 TXT / Markdown / DOCX / manuscript import supports TXT, Markdown and DOCX only"
                                .to_owned();
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.status_message = "正在解析旧稿… / Parsing manuscript…".to_owned();
                cx.notify();
            });
            let extract_path = path.clone();
            let extraction = cx
                .background_executor()
                .spawn(async move { crate::import_worker::extract_in_subprocess(&extract_path, format) })
                .await;
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("导入的旧稿")
                .to_owned();
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match extraction {
                    Ok(document) => match plan_from_extracted(&stem, &document) {
                        Ok(plan) => this.show_manuscript_preview(plan, window, cx),
                        Err(error) => {
                            this.status_message =
                                format!("旧稿解析失败 / Manuscript parse failed: {error}");
                            cx.notify();
                        }
                    },
                    Err(error) => {
                        this.status_message = format!("提取失败 / Extraction failed: {error}");
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// Preview dialog: volume summary, chapter list with counts, then commit.
    /// / 预览对话框：卷摘要、带字数的章节列表，然后写入。
    fn show_manuscript_preview(
        &mut self,
        plan: ImportPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            self.status_message =
                "已有弹窗打开，旧稿导入已取消 / A dialog is open; manuscript import cancelled"
                    .to_owned();
            cx.notify();
            return;
        }
        let state = cx.new(|_| ManuscriptPreview { plan: plan.clone() });
        let workbench = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _window, cx| {
            let state = state.clone();
            let workbench = workbench.clone();
            let content_state = state.clone();
            dialog
                .title("导入旧稿 / Import manuscript")
                .w(px(560.))
                .content(move |content, _, cx| {
                    let options = content_state.read(cx);
                    let plan = options.plan.clone();
                    let total_chapters = plan.chapters.len();
                    let total_chars: usize = plan.chapters.iter().map(|c| c.char_count()).sum();
                    let mut column = content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "将创建卷「{}」：共 {} 章 · {} 字；原文件保持不变。 / Creates volume 「{}」: {} chapters · {} chars; the original file is untouched.",
                                    plan.volume_title,
                                    total_chapters,
                                    total_chars,
                                    plan.volume_title,
                                    total_chapters,
                                    total_chars
                                )),
                        );
                    let mut list = div()
                        .id("manuscript-chapters")
                        .v_flex()
                        .flex_1()
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .gap_1();
                    let shown = total_chapters.min(PREVIEW_ROWS);
                    for (index, chapter) in plan.chapters.iter().take(shown).enumerate() {
                        list = list.child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px_2()
                                .py_1()
                                .rounded(px(4.))
                                .hover(|style| style.bg(cx.theme().list_hover))
                                .child(
                                    div()
                                        .truncate()
                                        .child(format!("{}. {}", index + 1, chapter.title)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} 字 / {} chars",
                                            chapter.char_count(),
                                            chapter.char_count()
                                        )),
                                ),
                        );
                    }
                    if total_chapters > shown {
                        list = list.child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "…共 {} 章 / {} chapters in total",
                                    total_chapters, total_chapters
                                )),
                        );
                    }
                    column = column.child(list);
                    column
                })
                .footer({
                    let state = state.clone();
                    let workbench = workbench.clone();
                    let total_chapters = state.read(cx).plan.chapters.len();
                    div().h_flex().justify_end().gap_2()
                        .child(
                            Button::new("manuscript-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("manuscript-import")
                                .primary()
                                .label(format!("导入 {} 章 / Import {} chapters", total_chapters, total_chapters))
                                .on_click(move |_, window, cx| {
                                    let plan = state.read(cx).plan.clone();
                                    let workbench = workbench.clone();
                                    window.close_dialog(cx);
                                    if let Some(workbench) = workbench.upgrade() {
                                        workbench.update(cx, |this, cx| {
                                            this.confirm_manuscript_import(plan, cx)
                                        });
                                    }
                                }),
                        )
                })
        });
    }

    /// Writes the confirmed plan into the store as a new volume.
    /// / 把确认后的计划写入存储为新卷。
    pub fn confirm_manuscript_import(&mut self, plan: ImportPlan, cx: &mut Context<Self>) {
        match commit(&mut self.project.store, &plan) {
            Ok(count) => {
                self.reload_chapters(cx);
                self.status_message = format!("已导入 {} 章 / Imported {} chapters", count, count);
            }
            Err(error) => {
                self.status_message = format!("导入失败 / Import failed: {error}");
            }
        }
        cx.notify();
    }
}
