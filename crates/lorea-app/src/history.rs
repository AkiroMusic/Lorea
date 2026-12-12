//! Finite document history (plan §7.4): a checkpoint every five minutes when
//! changed, on project close, and immediately before a restore. Checkpoints
//! keep the body plus the exact anchor snapshot; restoring puts the old text
//! back through the normal transaction pipeline, restores anchors that match
//! live annotations and explicit entity links, and detaches later annotations
//! for manual rebind instead of silently guessing a new binding. `/ 有限正文
//! 历史（计划 §7.4）：有改动时每五分钟、关闭项目时及恢复前建立检查点，保存正文
//! 与精确锚点快照；恢复经正常事务写回旧正文，匹配仍存在批注与显式词条链接的
//! 锚点，后来新增批注转为失配待重绑，绝不静默猜测新绑定。

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use lorea_store::{DocumentVersionRow, StoredAnchor};
use std::collections::HashSet;
use uuid::Uuid;

use crate::workspace::Workbench;

/// Checkpoint interval (plan §7.4: five minutes with changes).
/// / 检查点间隔（计划 §7.4：有改动时五分钟）。
pub const HISTORY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(300);

/// Checkpoints retained per document (plan §7.4 default: latest 50).
/// / 每文档保留的检查点数（计划 §7.4 默认最近 50）。
pub const HISTORY_LIMIT: usize = 50;

/// Batch-delete state for the history manager dialog. / 历史管理对话框的批量删除状态。
struct HistoryManagerState {
    versions: Vec<DocumentVersionRow>,
    selected: HashSet<String>,
}

impl Workbench {
    /// Loads the active chapter's history list (newest first).
    /// / 读取当前章节历史（最新在前）。
    pub fn load_history(&mut self, cx: &mut Context<Self>) {
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            self.history.clear();
            return;
        };
        match self
            .project
            .store
            .document_versions(&document_id, HISTORY_LIMIT)
        {
            Ok(rows) => self.history = rows,
            Err(error) => {
                self.status_message = format!("读取历史失败 / Load history failed: {error}")
            }
        }
        cx.notify();
    }

    /// Sweeps every cached adapter when the five-minute interval elapsed.
    /// / 五分钟间隔到达时为本会话全部缓存章节建立检查点。
    pub fn maybe_checkpoint_history(&mut self, cx: &mut Context<Self>) {
        if self.last_history_checkpoint.elapsed() < HISTORY_INTERVAL {
            return;
        }
        self.last_history_checkpoint = std::time::Instant::now();
        self.checkpoint_all_history("checkpoint", cx);
    }

    /// Checkpoints every clean adapter. Dirty or failed chapters are skipped:
    /// history records committed states, never a saved-looking guess.
    /// / 为全部干净适配器建立检查点；脏或失败章节跳过——历史只记录已提交状态。
    pub fn checkpoint_all_history(&mut self, reason: &str, cx: &mut Context<Self>) {
        let mut rows = Vec::new();
        for adapter in self.adapters.values() {
            if adapter.is_dirty() || adapter.failure.is_some() {
                continue;
            }
            rows.push(self.version_row(adapter, reason));
        }
        for row in rows {
            if let Err(error) = self.project.store.insert_document_version(&row) {
                self.status_message = format!("历史检查点失败 / Checkpoint failed: {error}");
                cx.notify();
                return;
            }
            let _ = self
                .project
                .store
                .prune_document_versions(&row.document_id, HISTORY_LIMIT);
        }
        if self.drawer_open && self.drawer_tab == crate::workspace::DrawerTab::History {
            self.load_history(cx);
        }
    }

    fn version_row(
        &self,
        adapter: &crate::editor_adapter::ChapterAdapter,
        reason: &str,
    ) -> DocumentVersionRow {
        DocumentVersionRow {
            id: Uuid::new_v4().to_string(),
            document_id: adapter.document_id.clone(),
            revision: adapter.persisted_revision(),
            text: adapter.text().to_owned(),
            anchors_json: anchors_to_json(&adapter.stored_anchors()),
            reason: reason.to_owned(),
            created_at: Utc::now().timestamp().max(0) as u64,
        }
    }

    /// Creates a checkpoint for the active chapter now (used before restore).
    /// / 立即为当前章节建立检查点（恢复前使用）。
    pub fn checkpoint_active_history(&mut self, reason: &str, cx: &mut Context<Self>) {
        let Some(chapter_id) = self.active.clone() else {
            return;
        };
        let row = match self.adapters.get(&chapter_id) {
            Some(adapter) if !adapter.is_dirty() && adapter.failure.is_none() => {
                self.version_row(adapter, reason)
            }
            _ => return,
        };
        match self.project.store.insert_document_version(&row) {
            Ok(()) => {
                let _ = self
                    .project
                    .store
                    .prune_document_versions(&row.document_id, HISTORY_LIMIT);
                self.load_history(cx);
            }
            Err(error) => {
                self.status_message = format!("历史检查点失败 / Checkpoint failed: {error}");
                cx.notify();
            }
        }
    }

    /// Opens the history manager: checkbox selection plus one-click retention
    /// (`keep latest 20`), batch delete and an explicit clear. Deleting a
    /// checkpoint only removes that snapshot; the live text, anchors and later
    /// checkpoints are untouched. / 打开历史管理：勾选、快速保留最近 20 个、批量
    /// 删除与显式清空。删除只移除该快照，不动活动正文、锚点与其余检查点。
    pub fn open_history_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            self.status_message = "请先打开一个章节 / Open a chapter first".to_owned();
            cx.notify();
            return;
        };
        let versions = self
            .project
            .store
            .document_versions(&document_id, HISTORY_LIMIT)
            .unwrap_or_default();
        let state = cx.new(|_| HistoryManagerState {
            versions,
            selected: HashSet::new(),
        });
        let workbench = cx.entity();
        let document_id_holder = document_id.clone();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let state = state.clone();
            let workbench = workbench.clone();
            let document_id = document_id_holder.clone();
            dialog
                .title("历史版本管理 / History manager")
                .w(px(560.))
                .content({
                    let state = state.clone();
                    move |content, _, cx| {
                        let snapshot = state.read(cx);
                        let total = snapshot.versions.len();
                        let selected = snapshot.selected.len();
                        let rows = snapshot.versions.clone();
                        let mut list = div()
                            .id("history-manager-list")
                            .v_flex()
                            .max_h(px(380.))
                            .overflow_y_scroll()
                            .gap_1();
                        if rows.is_empty() {
                            list = list.child(
                                div()
                                    .py_3()
                                    .text_size(px(12.))
                                    .child("本章暂无历史版本 / No checkpoints"),
                            );
                        }
                        for version in rows {
                            let id = version.id.clone();
                            let checked = snapshot.selected.contains(&id);
                            let toggle_state = state.clone();
                            let toggle_id = id.clone();
                            list = list.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .p_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        Button::new(format!("history-manager-toggle-{id}"))
                                            .ghost()
                                            .xsmall()
                                            .label(if checked { "☑" } else { "☐" })
                                            .on_click(move |_, _, cx| {
                                                toggle_state.update(cx, |state, cx| {
                                                    if !state.selected.remove(&toggle_id) {
                                                        state.selected.insert(toggle_id.clone());
                                                    }
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.))
                                            .child(reason_label(&version.reason).to_owned())
                                            .child(
                                                div()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(format!(
                                                        "{} · revision {} · {} 字",
                                                        format_timestamp(version.created_at),
                                                        version.revision,
                                                        version
                                                            .text
                                                            .chars()
                                                            .filter(|c| !c.is_whitespace())
                                                            .count()
                                                    )),
                                            ),
                                    ),
                            );
                        }
                        let select_all = state.clone();
                        let clear_selection = state.clone();
                        let delete_selected = state.clone();
                        let workbench_delete = workbench.clone();
                        let document_delete = document_id.clone();
                        let retain_recent = state.clone();
                        let workbench_retain = workbench.clone();
                        let document_retain = document_id.clone();
                        let clear_all = state.clone();
                        let workbench_clear = workbench.clone();
                        let document_clear = document_id.clone();
                        content
                            .v_flex()
                            .gap_2()
                            .text_size(px(12.))
                            .child(crate::ui_blocks::note_block(
                                &cx.theme().clone(),
                                format!(
                                    "共 {total} 个检查点，已选 {selected} 个。删除只影响所选快照，正文与批注不会被修改 / Deleting snapshots never edits the live text."
                                ),
                            ))
                            .child(list)
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        Button::new("history-manager-select-all")
                                            .ghost()
                                            .xsmall()
                                            .label("全选")
                                            .on_click(move |_, _, cx| {
                                                select_all.update(cx, |state, cx| {
                                                    state.selected = state
                                                        .versions
                                                        .iter()
                                                        .map(|version| version.id.clone())
                                                        .collect();
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("history-manager-clear-selection")
                                            .ghost()
                                            .xsmall()
                                            .label("清除选择")
                                            .on_click(move |_, _, cx| {
                                                clear_selection.update(cx, |state, cx| {
                                                    state.selected.clear();
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("history-manager-retain")
                                            .ghost()
                                            .xsmall()
                                            .label("只留最近 20 个")
                                            .on_click(move |_, _, cx| {
                                                let outcome = workbench_retain.update(cx, |this, _| {
                                                    this.project
                                                        .store
                                                        .prune_document_versions(
                                                            &document_retain,
                                                            20,
                                                        )
                                                });
                                                refresh_history_manager(
                                                    &retain_recent,
                                                    &workbench_retain,
                                                    &document_retain,
                                                    cx,
                                                );
                                                workbench_retain.update(cx, |this, cx| {
                                                    this.load_history(cx);
                                                    this.status_message = match outcome {
                                                        Ok(removed) => format!(
                                                            "已删除较早的 {removed} 个检查点 / Removed {removed} old checkpoints"
                                                        ),
                                                        Err(error) => format!(
                                                            "删除检查点失败 / Delete checkpoints failed: {error}"
                                                        ),
                                                    };
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("history-manager-delete")
                                            .ghost()
                                            .xsmall()
                                            .label("删除选中")
                                            .on_click(move |_, _, cx| {
                                                let ids: Vec<String> = delete_selected
                                                    .read(cx)
                                                    .selected
                                                    .iter()
                                                    .cloned()
                                                    .collect();
                                                let outcome = workbench_delete.update(cx, |this, _| {
                                                    this.project
                                                        .store
                                                        .delete_document_versions(&ids)
                                                });
                                                refresh_history_manager(
                                                    &delete_selected,
                                                    &workbench_delete,
                                                    &document_delete,
                                                    cx,
                                                );
                                                workbench_delete.update(cx, |this, cx| {
                                                    this.load_history(cx);
                                                    this.status_message = match outcome {
                                                        Ok(removed) => format!(
                                                            "已删除 {removed} 个检查点 / Removed {removed} checkpoints"
                                                        ),
                                                        Err(error) => format!(
                                                            "删除检查点失败 / Delete checkpoints failed: {error}"
                                                        ),
                                                    };
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("history-manager-clear-all")
                                            .ghost()
                                            .xsmall()
                                            .label("清空本章历史")
                                            .on_click(move |_, _, cx| {
                                                let outcome = workbench_clear.update(cx, |this, _| {
                                                    this.project
                                                        .store
                                                        .delete_all_document_versions(
                                                            &document_clear,
                                                        )
                                                });
                                                refresh_history_manager(
                                                    &clear_all,
                                                    &workbench_clear,
                                                    &document_clear,
                                                    cx,
                                                );
                                                workbench_clear.update(cx, |this, cx| {
                                                    this.load_history(cx);
                                                    this.status_message = match outcome {
                                                        Ok(removed) => format!(
                                                            "已清空 {removed} 个检查点 / Cleared {removed} checkpoints"
                                                        ),
                                                        Err(error) => format!(
                                                            "清空检查点失败 / Clear checkpoints failed: {error}"
                                                        ),
                                                    };
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            )
                    }
                })
                .footer(
                    div().h_flex().justify_end().child(
                        Button::new("history-manager-close")
                            .label("关闭 / Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    /// Restores one checkpoint into the active chapter. The current state is
    /// checkpointed first so the restore itself is reversible.
    /// / 把检查点恢复到当前章节；恢复前先保存当前状态，使恢复本身可回退。
    pub fn restore_history_version(
        &mut self,
        version_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(version) = self
            .history
            .iter()
            .find(|row| row.id == version_id)
            .cloned()
            .or_else(|| {
                self.project
                    .store
                    .document_version(version_id)
                    .ok()
                    .flatten()
            })
        else {
            self.status_message = "历史版本不存在 / History version missing".to_owned();
            cx.notify();
            return;
        };
        let Some(chapter_id) = self.active.clone() else {
            return;
        };
        let Some(active_document) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            return;
        };
        if version.document_id != active_document {
            self.status_message =
                "历史版本属于其他章节 / Version belongs to another chapter".to_owned();
            cx.notify();
            return;
        }
        self.flush_active(cx);
        if self.has_unsaved_changes() {
            self.status_message =
                "保存未完成，未恢复历史 / Save pending; restore refused".to_owned();
            cx.notify();
            return;
        }
        // Keep the pre-restore state recoverable. A checkpoint already recorded
        // for the same (document_id, revision) (for example the close checkpoint
        // after reopening) wins the unique key and absorbs this row by design;
        // the content is identical, only the "before restore" marker is absent.
        // / 保留恢复前状态以便回退。同一 (document_id, revision) 已有检查点（如重开
        // 项目后的关闭检查点）按唯一键首快照胜出、吸收本行，属既定设计；内容一致，
        // 仅缺「恢复前」标记条目。
        self.checkpoint_active_history("before-restore", cx);
        let anchors = match anchors_from_json(&version.anchors_json) {
            Ok(anchors) => anchors,
            Err(reason) => {
                self.status_message = format!("历史锚点损坏 / Corrupt history anchors: {reason}");
                cx.notify();
                return;
            }
        };
        // Live anchors: still-existing annotations plus the anchors that
        // current explicit entity links still bind, so a restore re-attaches
        // link anchors from the snapshot instead of tombstoning them.
        // / 活动锚点：仍存在的批注，加上当前显式词条链接仍绑定的锚点，使恢复
        // 从快照重挂链接锚点，而不是把链接转为失联墓碑。
        let mut live: Vec<String> = self
            .annotations
            .iter()
            .map(|row| row.anchor_id.clone())
            .collect();
        live.extend(self.entity_links.iter().map(|link| link.anchor_id.clone()));
        let Some(adapter) = self.adapters.get_mut(&chapter_id) else {
            return;
        };
        if let Err(failure) =
            adapter.restore_history_text(version.text, &anchors, &live, window, cx)
        {
            self.status_message = format!("恢复失败 / Restore failed: {failure}");
            cx.notify();
            return;
        }
        self.flush_active(cx);
        self.load_annotations(cx);
        self.load_active_entity_links(cx);
        self.load_history(cx);
        self.status_message = if self.has_unsaved_changes() {
            "历史已恢复，但保存未完成，请重试 / Restored; save still pending".to_owned()
        } else {
            "历史版本已恢复 / History version restored".to_owned()
        };
        cx.notify();
    }

    /// Opens the preview/confirm dialog for a history checkpoint.
    /// / 打开历史检查点预览与确认对话框。
    pub fn open_history_preview(
        &mut self,
        version_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(version) = self
            .history
            .iter()
            .find(|row| row.id == version_id)
            .cloned()
        else {
            return;
        };
        let entity = cx.entity();
        let id = version_id.to_owned();
        let preview: String = version.text.chars().take(600).collect();
        let more = version.text.chars().count() > 600;
        let muted = cx.theme().muted_foreground;
        let meta = format!(
            "{} · revision {} · {} 字",
            format_timestamp(version.created_at),
            version.revision,
            version.text.chars().filter(|c| !c.is_whitespace()).count()
        );
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let id = id.clone();
            let preview = preview.clone();
            let meta = meta.clone();
            let muted = muted;
            alert
                .title("历史版本 / History version")
                .content(move |content, _, cx| {
                    let theme = cx.theme().clone();
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(div().text_color(muted).child(meta.clone()))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(muted)
                                .child("版本正文 / Version text"),
                        )
                        .child(
                            div()
                                .id("history-preview-scroll")
                                .max_h(px(280.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.background)
                                .child(format!("{}{}", preview, if more { "
…" } else { "" })),
                        )
                        .child(crate::ui_blocks::note_block(
                            &theme,
                            "恢复会写回上方这段正文；当前状态会先保存为一个检查点，                             后来新增的批注保留并等待重新关联 / Restore rewrites the text                              above; the current state is checkpointed first, and later                              notes stay for manual rebind",
                        ))
                })
                .ok_text("恢复 / Restore")
                .ok_variant(ButtonVariant::Primary)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| this.restore_history_version(&id, window, cx));
                    true
                })
        });
    }

    /// Renders the history tab: checkpoint list plus a manual checkpoint.
    /// / 渲染历史标签：检查点列表与手动检查点。
    pub fn render_history_tab(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = self.history.clone();
        let count = rows.len();
        let mut list = div()
            .id("history-list")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .px_3()
            .py_2();
        if rows.is_empty() {
            list = list.child(
                div()
                    .py_4()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child("暂无历史版本；每五分钟有改动时自动记录 / No checkpoints yet"),
            );
        }
        for version in rows {
            let id = version.id.clone();
            let subtitle = format!(
                "{} · revision {} · {} 字",
                format_timestamp(version.created_at),
                version.revision,
                version.text.chars().filter(|c| !c.is_whitespace()).count()
            );
            list = list.child(
                div()
                    .v_flex()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        div()
                            .text_size(px(12.))
                            .child(reason_label(&version.reason).to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(subtitle),
                    )
                    .child(
                        Button::new(format!("history-open-{id}"))
                            .ghost()
                            .xsmall()
                            .label("预览并恢复")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_history_preview(&id, window, cx);
                            })),
                    ),
            );
        }
        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(format!("最近 {count} 个检查点")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new("history-manage")
                                    .ghost()
                                    .xsmall()
                                    .label("管理…")
                                    .tooltip(
                                        "批量删除、只留最近 20 个或清空本章历史 / Batch delete",
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_history_manager(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("history-checkpoint-now")
                                    .ghost()
                                    .xsmall()
                                    .label("立即记录")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.checkpoint_active_history("manual", cx);
                                    })),
                            ),
                    ),
            )
            .child(list)
            .into_any_element()
    }
}

/// Reloads the manager list from the store and drops selections that vanished.
/// / 从存储重载管理列表，并清理已不存在的选择。
fn refresh_history_manager(
    state: &gpui_kit::Entity<HistoryManagerState>,
    workbench: &gpui_kit::Entity<Workbench>,
    document_id: &str,
    cx: &mut gpui_kit::App,
) {
    let versions = workbench.update(cx, |this, _| {
        this.project
            .store
            .document_versions(document_id, HISTORY_LIMIT)
            .unwrap_or_default()
    });
    state.update(cx, |state, cx| {
        state.versions = versions;
        let live: HashSet<&str> = state
            .versions
            .iter()
            .map(|version| version.id.as_str())
            .collect();
        state.selected.retain(|id| live.contains(id.as_str()));
        cx.notify();
    });
}

fn reason_label(reason: &str) -> &'static str {
    match reason {
        "checkpoint" => "自动检查点 / Checkpoint",
        "manual" => "手动检查点 / Manual",
        "before-restore" => "恢复前 / Before restore",
        "close" => "关闭检查点 / Close checkpoint",
        _ => "检查点 / Checkpoint",
    }
}

fn format_timestamp(seconds: u64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|value| value.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| seconds.to_string())
}

/// Serializes anchor rows for a checkpoint. Kept as JSON so the store treats
/// the snapshot as opaque versioned data. / 把锚点行序列化为 JSON，存储层按不
/// 透明版本化数据处理。
pub fn anchors_to_json(anchors: &[StoredAnchor]) -> String {
    let values = anchors
        .iter()
        .map(|anchor| {
            serde_json::json!({
                "id": anchor.id,
                "document_id": anchor.document_id,
                "revision": anchor.revision,
                "start_byte": anchor.start_byte,
                "end_byte": anchor.end_byte,
                "quote": anchor.quote,
                "prefix": anchor.prefix,
                "suffix": anchor.suffix,
                "state": anchor.state,
                "purpose": anchor.purpose,
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&values).unwrap_or_else(|_| "[]".to_owned())
}

/// Parses a checkpoint anchor snapshot. A malformed snapshot is reported, not
/// silently treated as an empty history. / 解析检查点锚点快照；损坏明确报错，
/// 不静默当作空历史。
pub fn anchors_from_json(raw: &str) -> Result<Vec<StoredAnchor>, String> {
    let values: Vec<serde_json::Value> =
        serde_json::from_str(raw).map_err(|error| error.to_string())?;
    values
        .into_iter()
        .map(|value| {
            let text = |key: &str| {
                value
                    .get(key)
                    .and_then(|item| item.as_str())
                    .map(str::to_owned)
                    .ok_or_else(|| format!("missing {key}"))
            };
            let number = |key: &str| {
                value
                    .get(key)
                    .and_then(|item| item.as_u64())
                    .ok_or_else(|| format!("missing {key}"))
            };
            Ok(StoredAnchor {
                id: text("id")?,
                document_id: text("document_id")?,
                revision: number("revision")?,
                start_byte: number("start_byte")? as usize,
                end_byte: number("end_byte")? as usize,
                quote: text("quote")?,
                prefix: text("prefix")?,
                suffix: text("suffix")?,
                state: text("state")?,
                purpose: text("purpose")?,
            })
        })
        .collect()
}
