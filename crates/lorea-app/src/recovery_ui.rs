//! Recovery dialog: surfaces crash snapshots that are newer than the stored
//! text and offers “recover as a new chapter” or discard. Recovering never
//! overwrites existing content; the snapshot file is removed either way.
//! / 恢复对话框：呈现比已存正文更新的崩溃快照，提供“恢复为新章节”或丢弃。
//! 恢复绝不覆盖现有内容；两种操作都会移除快照文件。

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::{
    AppContext as _, Context, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use lorea_store::{ExpectedRevision, PersistedDocument, StoreError};
use uuid::Uuid;

use crate::recovery::{self, RecoverySnapshot, StaleSnapshot};
use crate::workspace::Workbench;

/// One dialog row: the snapshot plus the chapter title resolved at open time.
/// / 对话框行：快照加上打开时解析出的章节标题。
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecoveryRow {
    snapshot: RecoverySnapshot,
    path: PathBuf,
    /// Chapter title when the document still exists, else the document id.
    /// / 文档仍存在时的章节标题，否则为文档 id。
    title: String,
    orphan: bool,
}

struct RecoveryChoice {
    rows: Vec<RecoveryRow>,
}

impl Workbench {
    /// Runs the session's stale-snapshot check and opens the dialog when
    /// newer snapshots exist. Scheduled exactly once by the first render.
    /// / 运行本会话的陈旧快照检查；存在更新快照时打开对话框。由首次渲染恰好
    /// 排程一次。
    pub fn check_recovery_snapshots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(stale) =
            crate::recovery::collect_stale(&self.project.paths.root, &mut self.project.store)
        else {
            return;
        };
        if stale.is_empty() {
            return;
        }
        self.open_recovery_dialog(stale, window, cx);
    }

    /// Opens the recovery dialog when newer snapshots exist. Called once per
    /// project session. / 存在更新的快照时打开恢复对话框；每个项目会话至多一次。
    pub fn open_recovery_dialog(
        &mut self,
        entries: Vec<StaleSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if entries.is_empty() {
            return;
        }
        if window.has_active_dialog(cx) {
            // Snapshots stay on disk and are offered again on the next open.
            // / 快照保留在磁盘，下次打开时再次提示。
            self.status_message = "检测到崩溃恢复快照；已有弹窗打开，下次启动会再次提示。 / \
                 Recovery snapshots found; a dialog is open, they will be offered again on next start."
                .to_owned();
            cx.notify();
            return;
        }
        let rows = entries
            .into_iter()
            .map(|entry| {
                let title = self
                    .chapters
                    .iter()
                    .find(|chapter| chapter.document_id == entry.snapshot.document_id)
                    .map(|chapter| chapter.title.clone())
                    .unwrap_or_else(|| entry.snapshot.document_id.clone());
                RecoveryRow {
                    snapshot: entry.snapshot,
                    path: entry.path,
                    title,
                    orphan: entry.orphan,
                }
            })
            .collect();
        let state = cx.new(|_| RecoveryChoice { rows });
        let workbench = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let state = state.clone();
            let workbench = workbench.clone();
            dialog
                .title("检测到未保存的恢复快照 / Unsaved recovery snapshots found")
                .w(px(600.))
                .content(move |content, _, cx| {
                    let options = state.read(cx);
                    let mut column = content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "上次会话可能异常退出。以下快照比项目里保存的正文更新；恢复会创建新章节，绝不覆盖现有内容。/ The last session may have exited abnormally. These snapshots are newer than the saved text; recovering creates new chapters and never overwrites existing content.",
                                ),
                        );
                    let mut list = div()
                        .id("recovery-entries")
                        .v_flex()
                        .flex_1()
                        .max_h(px(340.))
                        .overflow_y_scroll()
                        .gap_2();
                    for (index, row) in options.rows.iter().enumerate() {
                        let captured = row
                            .snapshot
                            .captured_at
                            .get(0..19)
                            .unwrap_or(&row.snapshot.captured_at)
                            .replace('T', " ");
                        let info = div()
                            .v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .child(if row.orphan {
                                        format!(
                                            "{}（原章节已不存在） / {} (original chapter is gone)",
                                            row.title, row.title
                                        )
                                    } else {
                                        format!(
                                            "{}（{} 字） / {} ({} chars)",
                                            row.title,
                                            row.snapshot.text.chars().count(),
                                            row.title,
                                            row.snapshot.text.chars().count()
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("捕获于 / captured at {captured}")),
                            );
                        let state = state.clone();
                        let recover_row = row.clone();
                        let discard_row = row.clone();
                        let row_workbench = workbench.clone();
                        let recover_state = state.clone();
                        let mut actions = div().h_flex().gap_1().flex_shrink_0();
                        if !row.orphan {
                            actions = actions.child(
                                Button::new(format!("recovery-recover-{index}"))
                                    .ghost()
                                    .xsmall()
                                    .label("恢复为新章节 / Recover as new chapter")
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        if let Some(workbench) = row_workbench.upgrade() {
                                            workbench.update(cx, |this, cx| {
                                                this.recover_snapshot_as_chapter(
                                                    recover_row.clone(), cx,
                                                )
                                            });
                                        }
                                        recover_state.update(cx, |options, cx| {
                                            options
                                                .rows
                                                .retain(|candidate| *candidate != recover_row);
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        actions = actions.child(
                            Button::new(format!("recovery-discard-{index}"))
                                .ghost()
                                .xsmall()
                                .label("丢弃 / Discard")
                                .on_click(move |_, window, cx| {
                                    let discard_row = discard_row.clone();
                                    let state = state.clone();
                                    crate::recovery::discard(&discard_row.path);
                                    state.update(cx, |options, cx| {
                                        options
                                            .rows
                                            .retain(|candidate| *candidate != discard_row);
                                        let empty = options.rows.is_empty();
                                        cx.notify();
                                        if empty {
                                            window.close_dialog(cx);
                                        }
                                    });
                                }),
                        );
                        list = list.child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded(px(4.))
                                .hover(|style| style.bg(cx.theme().list_hover))
                                .child(info)
                                .child(actions),
                        );
                    }
                    if options.rows.is_empty() {
                        list = list.child(
                            div()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground)
                                .child("没有待处理的快照 / No snapshots left"),
                        );
                    }
                    column = column.child(list);
                    column
                })
                .footer(
                    div().h_flex().justify_end().child(
                        Button::new("recovery-later")
                            .label("稍后处理 / Later")
                            .on_click(|_, window, cx| {
                                // Nothing is deleted: the snapshots stay and the
                                // dialog reappears on the next project open.
                                // / 什么都不删除：快照保留，下次打开项目时再次提示。
                                window.close_dialog(cx)
                            }),
                    ),
                )
        });
    }

    /// Writes one snapshot's text as a brand-new chapter, then discards the
    /// file. / 把快照文本写成全新章节，然后删除快照文件。
    fn recover_snapshot_as_chapter(&mut self, row: RecoveryRow, cx: &mut Context<Self>) {
        let captured = row
            .snapshot
            .captured_at
            .get(0..19)
            .unwrap_or(&row.snapshot.captured_at)
            .replace('T', " ");
        let title = format!("恢复 · {} · {}", row.title, captured);
        let chapter_id = Uuid::new_v4().to_string();
        let document_id = Uuid::new_v4().to_string();
        let outcome: Result<(), StoreError> = (|| {
            self.project
                .store
                .create_chapter(&chapter_id, &title, &document_id)?;
            self.project.store.save(
                &PersistedDocument {
                    id: document_id,
                    revision: 1,
                    text: row.snapshot.text.clone(),
                    anchors: Vec::new(),
                },
                ExpectedRevision::Exact(0),
            )?;
            Ok(())
        })();
        match outcome {
            Ok(()) => {
                self.reload_chapters(cx);
                recovery::discard(&row.path);
                self.status_message =
                    format!("已恢复为新章节「{title}」/ Recovered as new chapter「{title}」");
            }
            Err(error) => {
                self.status_message = format!("恢复失败 / Recovery failed: {error}");
            }
        }
        cx.notify();
    }
}
