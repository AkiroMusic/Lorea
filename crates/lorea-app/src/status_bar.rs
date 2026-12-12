//! Bottom status bar per plan §3.1/§3.3: save state, active chapter title and
//! the word count with an explicit counting rule.
//!
//! / 底部状态栏：保存状态、当前章节标题与字数（口径明确展示）。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};

use crate::editor_adapter::SaveStatus;
use crate::workspace::{DrawerTab, Workbench};

/// Word count rule from plan §3.3: count of non-whitespace characters (Unicode
/// scalars), never a byte length. Kept here as the single entry point the UI
/// documents in its tooltip.
/// / 计划 §3.3 的字数口径：非空白字符数（Unicode 标量），非字节长度。
pub fn word_count(text: &str) -> usize {
    crate::editor_adapter::word_count(text)
}

/// Whole-second autosave label. Decimals made the status label jump ten times
/// a second and disturbed writing, so the countdown rounds up and only changes
/// once per second; waiting edits always show at least `1s`.
/// / 整秒自动保存标签。小数会让状态栏每秒跳动十次、干扰写作，因此向上取整，
/// 每秒最多变化一次；等待中的编辑至少显示 `1s`。
pub fn countdown_label(remaining: std::time::Duration) -> String {
    let seconds = remaining.as_millis().div_ceil(1_000).max(1);
    format!("{seconds}s 后自动保存")
}

impl Workbench {
    /// Renders the bottom status bar. The word-count tooltip states the rule
    /// explicitly per plan §3.3 ("non-whitespace characters, not bytes").
    /// 渲染底部状态栏；字数 tooltip 明确“非空白字符数，非字节”的口径。
    pub fn render_status_bar(&self, _window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let adapter = self.active_adapter();
        let save_status = adapter
            .map(|a| a.save_status.clone())
            .unwrap_or(SaveStatus::Saved);
        let word_label = adapter
            .map(|a| format!("{} 字", crate::status_bar::word_count(&a.editor_text(cx))))
            .unwrap_or_default();

        let failed = matches!(save_status, SaveStatus::Failed(_));
        let retryable = adapter.is_some_and(|a| {
            a.failure
                .as_ref()
                .is_some_and(crate::editor_adapter::AdapterFailure::retryable)
        });
        // A quiet countdown while edits wait; no modal or toast interrupts
        // writing. Clicking the label opens the save/history/backup menu.
        // / 有待保存编辑时显示安静倒计时，不弹窗打断写作；点击标签打开
        // 保存/历史/备份菜单。
        let countdown = if failed {
            None
        } else {
            self.autosave.remaining(std::time::Instant::now())
        };
        let save_label = match (&save_status, countdown) {
            (SaveStatus::Failed(reason), _) => {
                format!("保存失败 / Failed: {reason}")
            }
            (_, Some(remaining)) => countdown_label(remaining),
            (SaveStatus::Saving, _) => "Saving / 保存中".to_owned(),
            (SaveStatus::Unsaved, _) => "Unsaved / 未保存".to_owned(),
            (SaveStatus::Saved, _) => "Saved / 已保存".to_owned(),
        };

        let save_entity = cx.entity();
        let retry_entity = cx.entity();
        let rescue_entity = cx.entity();
        let history_entity = cx.entity();
        let backup_entity = cx.entity();
        let manager_entity = cx.entity();
        let save_menu = Button::new("save-status-menu")
            .ghost()
            .xsmall()
            .when(failed, |button| button.danger())
            .label(save_label)
            .tooltip("保存状态、重试、恢复副本、历史与备份 / Save state and actions")
            .dropdown_menu(move |menu, _, _| {
                let save_entity = save_entity.clone();
                let retry_entity = retry_entity.clone();
                let rescue_entity = rescue_entity.clone();
                let history_entity = history_entity.clone();
                let backup_entity = backup_entity.clone();
                let manager_entity = manager_entity.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new("立即保存")
                        .icon(IconName::Save)
                        .on_click(move |_, window, cx| {
                            save_entity.update(cx, |this, cx| this.manual_save(window, cx));
                        }),
                );
                if retryable {
                    menu = menu.item(
                        PopupMenuItem::new("重试保存")
                            .icon(IconName::RefreshCw)
                            .on_click(move |_, _, cx| {
                                retry_entity.update(cx, |this, cx| this.retry_save(cx));
                            }),
                    );
                }
                if failed {
                    menu = menu.item(
                        PopupMenuItem::new("导出恢复副本…")
                            .icon(IconName::ArchiveRestore)
                            .on_click(move |_, window, cx| {
                                rescue_entity
                                    .update(cx, |this, cx| this.prompt_rescue_export(window, cx));
                            }),
                    );
                }
                menu.separator()
                    .item(
                        PopupMenuItem::new("历史版本")
                            .icon(IconName::FileClock)
                            .on_click(move |_, _, cx| {
                                history_entity.update(cx, |this, cx| {
                                    this.toggle_drawer(DrawerTab::History, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("备份到项目")
                            .icon(IconName::Archive)
                            .on_click(move |_, _, cx| {
                                backup_entity.update(cx, |this, cx| this.backup_now(cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new("管理备份…")
                            .icon(IconName::Trash)
                            .on_click(move |_, window, cx| {
                                manager_entity
                                    .update(cx, |this, cx| this.open_backup_manager(window, cx));
                            }),
                    )
            });

        StatusBar::new()
            .left(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .when_some(
                        Some(self.status_message.clone()).filter(|m| !m.is_empty()),
                        |row, message| {
                            row.child(
                                div()
                                    .max_w(px(480.))
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(message),
                            )
                        },
                    )
                    .child(save_menu),
            )
            .right(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.active_chapter_title().to_owned()),
                    )
                    .child(
                        Button::new("word-count")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Info)
                            .label(word_label)
                            .tooltip(
                                "Counts non-whitespace characters (Unicode \
                                 scalars), never bytes. / 统计非空白字符数，非字节长度。",
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::countdown_label;
    use std::time::Duration;

    #[test]
    fn countdown_rounds_up_to_whole_seconds() {
        // 1 ms still reads as one second; no decimals ever appear.
        // / 1ms 也显示 1 秒，永不出现小数。
        assert_eq!(countdown_label(Duration::from_millis(1)), "1s 后自动保存");
        assert_eq!(countdown_label(Duration::from_millis(999)), "1s 后自动保存");
        assert_eq!(
            countdown_label(Duration::from_millis(1_000)),
            "1s 后自动保存"
        );
        assert_eq!(
            countdown_label(Duration::from_millis(1_001)),
            "2s 后自动保存"
        );
        assert_eq!(
            countdown_label(Duration::from_millis(2_000)),
            "2s 后自动保存"
        );
        assert_eq!(countdown_label(Duration::ZERO), "1s 后自动保存");
    }
}
