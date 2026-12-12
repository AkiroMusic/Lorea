//! Annotation panel and right context drawer (plan §3.4): create annotations
//! from a real selection, list/filter/edit/resolve/delete/rebind them, navigate
//! to their ranges and render the drawer shell for materials/lore/history.
//! Annotation content lives in the store; ranges live in core anchors, and the
//! two are committed together by an annotation bundle at one revision.
//!
//! / 批注面板与右侧上下文抽屉（计划 §3.4）：从真实选区创建批注，列表筛选、
//! 编辑、解决、删除、重绑、定位，并提供素材/设定/历史抽屉壳。批注内容存于
//! store，范围存于 core 锚点，两者以同一版本的批注包原子提交。

use std::ops::Range;

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use lorea_core::AnchorStatus;
use lorea_store::AnnotationRow;
use uuid::Uuid;

use crate::workspace::{AnnotationFilter, DrawerTab, Workbench};

/// Annotation palette: stable store keys plus bilingual labels and hues.
/// / 批注色板：稳定的存储键、双语文案与色值。
pub const ANNOTATION_COLORS: [(&str, &str, u32); 4] = [
    ("yellow", "黄", 0xE6C15A),
    ("green", "绿", 0x8FBF84),
    ("blue", "蓝", 0x7FA9D1),
    ("pink", "粉", 0xD79AA8),
];

pub fn annotation_color_label(key: &str) -> &'static str {
    ANNOTATION_COLORS
        .iter()
        .find(|(value, _, _)| *value == key)
        .map(|(_, label, _)| *label)
        .unwrap_or("黄")
}

pub fn annotation_color(key: &str, alpha: f32) -> Hsla {
    let hex = ANNOTATION_COLORS
        .iter()
        .find(|(value, _, _)| *value == key)
        .map(|(_, _, hex)| *hex)
        .unwrap_or(0xE6C15A);
    let color: Hsla = rgb(hex).into();
    color.opacity(alpha)
}

impl Workbench {
    /// Opens the drawer on `tab`, or closes it when already showing that tab.
    /// / 在指定标签打开抽屉；已在同标签时关闭。
    pub fn toggle_drawer(&mut self, tab: DrawerTab, cx: &mut Context<Self>) {
        if self.drawer_open && self.drawer_tab == tab {
            self.drawer_open = false;
            cx.notify();
            return;
        }
        self.drawer_open = true;
        self.drawer_tab = tab;
        match tab {
            DrawerTab::Annotations => self.load_annotations(cx),
            DrawerTab::History => self.load_history(cx),
            DrawerTab::Lore => self.reload_drawer_lore(cx),
            DrawerTab::Materials => {}
        }
        cx.notify();
    }

    /// Loads the active chapter's annotations and refreshes highlights.
    /// / 读取当前章节批注并刷新高亮。
    pub fn load_annotations(&mut self, cx: &mut Context<Self>) {
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            self.annotations.clear();
            return;
        };
        match self.project.store.annotations(&document_id) {
            Ok(rows) => self.annotations = rows,
            Err(error) => {
                self.status_message = format!("读取批注失败 / Load annotations failed: {error}")
            }
        }
        self.refresh_annotation_highlights(cx);
    }

    /// Rebuilds the editor highlight set from live anchors. Resolved notes stay
    /// reachable in the list but keep their highlight (they are still text
    /// annotations); detached notes have no range to paint.
    /// / 按活动锚点重建编辑器高亮。已解决批注仍可在列表访问并保留高亮；
    /// 失联批注无范围可画。
    pub fn refresh_annotation_highlights(&mut self, cx: &mut Context<Self>) {
        let highlights: Vec<(Range<usize>, Hsla)> = {
            let Some(adapter) = self.active_adapter() else {
                return;
            };
            self.annotations
                .iter()
                .filter_map(|row| {
                    let anchor = adapter.annotation_anchor(&row.anchor_id)?;
                    match anchor.state.status {
                        AnchorStatus::Attached
                        | AnchorStatus::Modified
                        | AnchorStatus::NeedsReview => Some((
                            anchor.state.range_utf8.clone(),
                            annotation_color(&row.color, 0.28),
                        )),
                        AnchorStatus::Detached => None,
                    }
                })
                .collect()
        };
        let Some(chapter_id) = self.active.clone() else {
            return;
        };
        if let Some(adapter) = self.adapters.get_mut(&chapter_id) {
            adapter.set_annotation_highlights(&highlights, cx);
        }
    }

    /// Creates an annotation over the current editor selection. Flushes text
    /// first so the bundle is written at the acknowledged revision and a
    /// failed save refuses the operation instead of forking state.
    /// / 在当前选区创建批注。先保存正文，使批注包写入已确认版本；保存失败时拒绝
    /// 操作，避免派生出分叉状态。
    pub fn add_annotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.annotation_input.read(cx).value().trim().to_owned();
        if body.is_empty() {
            self.status_message = "批注内容不能为空 / Annotation body is empty".to_owned();
            cx.notify();
            return;
        }
        let Some(range) = self
            .active_adapter()
            .and_then(|adapter| adapter.selection_range(cx))
        else {
            self.status_message =
                "请先在正文中选中要批注的文字 / Select text in the editor first".to_owned();
            cx.notify();
            return;
        };
        let Some(chapter_id) = self.active.clone() else {
            return;
        };
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            return;
        };
        self.flush_active(cx);
        if self.has_unsaved_changes() {
            self.status_message =
                "保存未完成，未添加批注 / Save pending; annotation not added".to_owned();
            cx.notify();
            return;
        }
        let annotation_id = Uuid::new_v4().to_string();
        let anchor_id = Uuid::new_v4().to_string();
        let Some(adapter) = self.adapters.get_mut(&chapter_id) else {
            return;
        };
        if let Err(failure) = adapter.add_annotation_anchor(anchor_id.clone(), range) {
            self.status_message = failure.to_string();
            cx.notify();
            return;
        }
        let now = Utc::now().timestamp().max(0) as u64;
        let row = AnnotationRow {
            id: annotation_id.clone(),
            document_id: document_id.clone(),
            anchor_id: anchor_id.clone(),
            body,
            color: self.annotation_color.clone(),
            resolved_at: None,
            created_at: now,
            updated_at: now,
        };
        let (anchors, revision) = {
            let adapter = self.adapters.get(&chapter_id).expect("adapter just used");
            (adapter.stored_anchors(), adapter.persisted_revision())
        };
        match self.project.store.save_annotation_bundle(
            &document_id,
            revision,
            &anchors,
            std::slice::from_ref(&row),
            &[],
        ) {
            Ok(()) => {
                self.annotations.push(row);
                self.annotation_input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                });
                // A new note is unresolved and has the composer's color; clear
                // filters so it cannot disappear behind an active filter.
                // / 新批注未解决且使用输入区颜色；清除筛选，避免添加后看不见。
                self.annotation_filter = crate::workspace::AnnotationFilter::All;
                self.annotation_color_filter = None;
                self.refresh_annotation_highlights(cx);
                self.status_message = "已添加批注 / Annotation added".to_owned();
            }
            Err(error) => {
                if let Some(adapter) = self.adapters.get_mut(&chapter_id) {
                    adapter.remove_annotation_anchor(&anchor_id);
                }
                self.status_message = format!("批注未保存 / Annotation not saved: {error}");
            }
        }
        cx.notify();
    }

    /// Edits an annotation's text (content only; anchors are untouched).
    /// / 编辑批注正文（仅内容，不动锚点）。
    pub fn update_annotation_body(
        &mut self,
        annotation_id: &str,
        body: String,
        cx: &mut Context<Self>,
    ) {
        let body = body.trim().to_owned();
        if body.is_empty() {
            self.status_message = "批注内容不能为空 / Annotation body is empty".to_owned();
            cx.notify();
            return;
        }
        let now = Utc::now().timestamp().max(0) as u64;
        match self
            .project
            .store
            .update_annotation_body(annotation_id, &body, now)
        {
            Ok(true) => {
                if let Some(row) = self
                    .annotations
                    .iter_mut()
                    .find(|row| row.id == annotation_id)
                {
                    row.body = body;
                    row.updated_at = now;
                }
                self.status_message = "批注已更新 / Annotation updated".to_owned();
            }
            Ok(false) => self.status_message = "批注不存在 / Annotation missing".to_owned(),
            Err(error) => self.status_message = format!("批注更新失败 / Update failed: {error}"),
        }
        cx.notify();
    }

    /// Updates one annotation's color and repaints highlights.
    /// / 更新单条批注颜色并重画高亮。
    pub fn set_annotation_color(
        &mut self,
        annotation_id: &str,
        color: &str,
        cx: &mut Context<Self>,
    ) {
        let now = Utc::now().timestamp().max(0) as u64;
        match self
            .project
            .store
            .update_annotation_color(annotation_id, color, now)
        {
            Ok(true) => {
                if let Some(row) = self
                    .annotations
                    .iter_mut()
                    .find(|row| row.id == annotation_id)
                {
                    row.color = color.to_owned();
                    row.updated_at = now;
                }
                self.refresh_annotation_highlights(cx);
            }
            Ok(false) => {}
            Err(error) => {
                self.status_message = format!("批注颜色未保存 / Color not saved: {error}");
            }
        }
        cx.notify();
    }

    /// Resolves or reopens an annotation. / 解决或重新打开批注。
    pub fn toggle_annotation_resolved(&mut self, annotation_id: &str, cx: &mut Context<Self>) {
        let Some(row) = self
            .annotations
            .iter()
            .find(|row| row.id == annotation_id)
            .cloned()
        else {
            return;
        };
        let resolve = row.resolved_at.is_none();
        let now = Utc::now().timestamp().max(0) as u64;
        match self
            .project
            .store
            .set_annotation_resolved(annotation_id, resolve, now)
        {
            Ok(true) => {
                if let Some(row) = self
                    .annotations
                    .iter_mut()
                    .find(|row| row.id == annotation_id)
                {
                    row.resolved_at = if resolve { Some(now) } else { None };
                    row.updated_at = now;
                }
                self.status_message = if resolve {
                    "批注已解决 / Annotation resolved".to_owned()
                } else {
                    "批注已重新打开 / Annotation reopened".to_owned()
                };
            }
            Ok(false) => self.status_message = "批注不存在 / Annotation missing".to_owned(),
            Err(error) => self.status_message = format!("批注状态保存失败 / Save failed: {error}"),
        }
        cx.notify();
    }

    /// Deletes an annotation and its anchor in one bundle. The anchor returns
    /// to the document if the bundle is rejected. / 以批注包同时删除批注与锚点；
    /// 包被拒绝时恢复锚点。
    pub fn delete_annotation(&mut self, annotation_id: &str, cx: &mut Context<Self>) {
        let Some(row) = self
            .annotations
            .iter()
            .find(|row| row.id == annotation_id)
            .cloned()
        else {
            return;
        };
        let Some(chapter_id) = self.active.clone() else {
            return;
        };
        self.flush_active(cx);
        if self.has_unsaved_changes() {
            self.status_message = "保存未完成，未删除批注 / Save pending; not deleted".to_owned();
            cx.notify();
            return;
        }
        let removed = self
            .adapters
            .get_mut(&chapter_id)
            .and_then(|adapter| adapter.remove_annotation_anchor(&row.anchor_id));
        let (anchors, revision) = match self.adapters.get(&chapter_id) {
            Some(adapter) => (adapter.stored_anchors(), adapter.persisted_revision()),
            None => return,
        };
        match self.project.store.save_annotation_bundle(
            &row.document_id,
            revision,
            &anchors,
            &[],
            &[annotation_id.to_owned()],
        ) {
            Ok(()) => {
                self.annotations.retain(|row| row.id != annotation_id);
                self.refresh_annotation_highlights(cx);
                self.status_message = "批注已删除 / Annotation deleted".to_owned();
            }
            Err(error) => {
                if let (Some(adapter), Some(anchor)) = (self.adapters.get_mut(&chapter_id), removed)
                {
                    let _ = adapter.restore_annotation_anchor(anchor);
                }
                self.status_message = format!("批注未删除 / Not deleted: {error}");
            }
        }
        cx.notify();
    }

    /// Rebinds an annotation to the current selection, recapturing evidence.
    /// / 把批注重绑到当前选区并重采证据。
    pub fn rebind_annotation(&mut self, annotation_id: &str, cx: &mut Context<Self>) {
        let Some(row) = self
            .annotations
            .iter()
            .find(|row| row.id == annotation_id)
            .cloned()
        else {
            return;
        };
        let Some(range) = self
            .active_adapter()
            .and_then(|adapter| adapter.selection_range(cx))
        else {
            self.status_message =
                "请先在正文选中新的文字，再点击重新关联 / Select the new text first".to_owned();
            cx.notify();
            return;
        };
        let Some(chapter_id) = self.active.clone() else {
            return;
        };
        self.flush_active(cx);
        if self.has_unsaved_changes() {
            self.status_message = "保存未完成，未重绑批注 / Save pending; not rebound".to_owned();
            cx.notify();
            return;
        }
        let old_anchor = self
            .adapters
            .get(&chapter_id)
            .and_then(|adapter| adapter.annotation_anchor(&row.anchor_id).cloned());
        let rebind = self
            .adapters
            .get_mut(&chapter_id)
            .map(|adapter| adapter.rebind_annotation_anchor(&row.anchor_id, range));
        if let Some(Err(failure)) = rebind {
            self.status_message = failure.to_string();
            cx.notify();
            return;
        }
        let (anchors, revision) = match self.adapters.get(&chapter_id) {
            Some(adapter) => (adapter.stored_anchors(), adapter.persisted_revision()),
            None => return,
        };
        let now = Utc::now().timestamp().max(0) as u64;
        let mut updated = row.clone();
        updated.updated_at = now;
        match self.project.store.save_annotation_bundle(
            &row.document_id,
            revision,
            &anchors,
            std::slice::from_ref(&updated),
            &[],
        ) {
            Ok(()) => {
                if let Some(row) = self
                    .annotations
                    .iter_mut()
                    .find(|row| row.id == annotation_id)
                {
                    row.updated_at = now;
                }
                self.refresh_annotation_highlights(cx);
                self.status_message = "批注已重新关联 / Annotation rebound".to_owned();
            }
            Err(error) => {
                if let (Some(adapter), Some(anchor)) =
                    (self.adapters.get_mut(&chapter_id), old_anchor)
                {
                    let _ = adapter.replace_annotation_anchor(anchor);
                }
                self.status_message = format!("重绑未保存 / Rebind not saved: {error}");
            }
        }
        cx.notify();
    }

    /// Opens the edit dialog for one annotation body. / 打开批注正文编辑对话框。
    pub fn open_edit_annotation_dialog(
        &mut self,
        annotation_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(body) = self
            .annotations
            .iter()
            .find(|row| row.id == annotation_id)
            .map(|row| row.body.clone())
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(body, window, cx);
            state
        });
        let entity = cx.entity();
        let annotation_id = annotation_id.to_owned();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_id = annotation_id.clone();
            dialog
                .title("编辑批注 / Edit annotation")
                .w(px(480.))
                .content(move |content, _, _| content.child(Textarea::new(&input).h(px(140.))))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("annotation-edit-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("annotation-edit-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let body = footer_input.read(cx).value().trim().to_owned();
                                    if body.is_empty() {
                                        return;
                                    }
                                    footer_entity.update(cx, |this, cx| {
                                        this.update_annotation_body(&footer_id, body, cx)
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    /// Confirms annotation deletion (content and anchor together).
    /// / 确认删除批注（内容与锚点一起）。
    pub fn confirm_delete_annotation(
        &mut self,
        annotation_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self
            .annotations
            .iter()
            .find(|row| row.id == annotation_id)
            .cloned()
        else {
            return;
        };
        let entity = cx.entity();
        let annotation_id = annotation_id.to_owned();
        let body_preview = if row.body.chars().count() > 40 {
            format!("{}…", row.body.chars().take(40).collect::<String>())
        } else {
            row.body.clone()
        };
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let id = annotation_id.clone();
            let body_preview = body_preview.clone();
            alert
                .title("删除批注 / Delete annotation")
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(body_preview.clone()),
                        )
                        .child(div().child(
                            "批注内容与锚点将一起删除；正文文字不受影响 / The note and \
                             its anchor are removed; the prose stays untouched",
                        ))
                })
                .ok_text("删除 / Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, _window, cx| {
                    entity.update(cx, |this, cx| this.delete_annotation(&id, cx));
                    true
                })
        });
    }

    /// Renders the right drawer shell and its active tab.
    /// / 渲染右侧抽屉壳与当前标签。
    pub fn render_context_drawer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let active_tab = self.drawer_tab;
        let tabs = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(40.))
            .border_b_1()
            .border_color(theme.border)
            .children(
                [
                    DrawerTab::Annotations,
                    DrawerTab::Materials,
                    DrawerTab::Lore,
                ]
                .into_iter()
                .map(|tab| {
                    let selected = tab == active_tab;
                    Button::new(format!("drawer-tab-{}", tab.label()))
                        .ghost()
                        .xsmall()
                        .when(selected, |button| button.primary())
                        .label(tab.label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.drawer_tab = tab;
                            match tab {
                                DrawerTab::Annotations => this.load_annotations(cx),
                                DrawerTab::History => this.load_history(cx),
                                DrawerTab::Lore => this.reload_drawer_lore(cx),
                                DrawerTab::Materials => this.reload_materials(cx),
                            }
                            cx.notify();
                        }))
                }),
            )
            .child(div().flex_1())
            .child({
                let selected = active_tab == DrawerTab::History;
                Button::new("drawer-tab-history")
                    .ghost()
                    .xsmall()
                    .when(selected, |button| button.primary())
                    .label(DrawerTab::History.label())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.drawer_tab = DrawerTab::History;
                        this.load_history(cx);
                        cx.notify();
                    }))
            });
        let content = match active_tab {
            DrawerTab::Annotations => self.render_annotation_tab(window, cx),
            DrawerTab::History => self.render_history_tab(window, cx),
            DrawerTab::Materials => self.render_materials_drawer_tab(window, cx),
            DrawerTab::Lore => self.render_lore_drawer_tab(cx),
        };
        div()
            .v_flex()
            .size_full()
            .h_full()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.border)
            .child(tabs)
            .child(content)
            .into_any_element()
    }

    fn render_annotation_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let filter = self.annotation_filter;
        let color_filter = self.annotation_color_filter.clone();
        let rows = {
            let annotations = &self.annotations;
            annotations
                .iter()
                .filter(|row| match filter {
                    AnnotationFilter::All => true,
                    AnnotationFilter::Open => row.resolved_at.is_none(),
                    AnnotationFilter::Resolved => row.resolved_at.is_some(),
                })
                .filter(|row| {
                    color_filter
                        .as_ref()
                        .is_none_or(|color| row.color == *color)
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        let anchor_states = {
            let Some(adapter) = self.active_adapter() else {
                return div().into_any_element();
            };
            rows.iter()
                .map(|row| {
                    adapter
                        .annotation_anchor(&row.anchor_id)
                        .map(|anchor| (anchor.state.status, anchor.quote.clone()))
                })
                .collect::<Vec<_>>()
        };
        let filter_row = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .children(
                [
                    AnnotationFilter::All,
                    AnnotationFilter::Open,
                    AnnotationFilter::Resolved,
                ]
                .into_iter()
                .map(|value| {
                    let selected = value == filter;
                    Button::new(format!("annotation-filter-{}", value.label()))
                        .ghost()
                        .xsmall()
                        .when(selected, |button| button.primary())
                        .label(value.label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.annotation_filter = value;
                            cx.notify();
                        }))
                }),
            );

        let mut color_filter_row = div()
            .h_flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_3()
            .pb_2()
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("颜色"),
            )
            .child(
                Button::new("annotation-color-all")
                    .ghost()
                    .xsmall()
                    .when(color_filter.is_none(), |button| button.primary())
                    .label("全部")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.annotation_color_filter = None;
                        cx.notify();
                    })),
            );
        for (key, label, _) in ANNOTATION_COLORS {
            let selected = color_filter.as_deref() == Some(key);
            color_filter_row = color_filter_row.child(
                Button::new(format!("annotation-color-filter-{key}"))
                    .ghost()
                    .xsmall()
                    .when(selected, |button| button.primary())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.annotation_color_filter = Some(key.to_owned());
                        cx.notify();
                    })),
            );
        }

        let mut color_choices = div().h_flex().items_center().gap_1().child(
            div()
                .text_size(px(10.))
                .text_color(theme.muted_foreground)
                .child("颜色"),
        );
        for (key, label, _) in ANNOTATION_COLORS {
            let selected = self.annotation_color == key;
            color_choices = color_choices.child(
                Button::new(format!("annotation-color-{key}"))
                    .ghost()
                    .xsmall()
                    .when(selected, |button| button.primary())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.annotation_color = key.to_owned();
                        cx.notify();
                    })),
            );
        }

        // Composer first: new notes enter at the top and the list grows below.
        // / 输入区在最上方：新批注在上方添加，列表向下延伸。
        let composer = div()
            .v_flex()
            .flex_none()
            .gap_2()
            .p_3()
            .child(color_choices)
            .child(Textarea::new(&self.annotation_input).h(px(64.)))
            .child(
                Button::new("annotation-add")
                    .primary()
                    .small()
                    .label("添加批注 / Add")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_annotation(window, cx);
                    })),
            );

        let list = {
            let mut list = div()
                .id("annotation-list")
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
                        .child(if color_filter.is_some() {
                            "该颜色暂无批注 / No notes in this color"
                        } else {
                            "选中正文后添加批注 / Select text, then add a note"
                        }),
                );
            }
            for (row, anchor) in rows.iter().zip(anchor_states.iter()) {
                list = list.child(self.render_annotation_card(row, anchor, window, cx));
            }
            list
        };

        // VS Code-style split: the note list occupies the upper pane and the
        // filters sit in a lower panel with a draggable divider.
        // / VS Code 式分栏：批注列表在上，筛选在下，分隔条可拖动。
        let top_pane = div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .child(composer)
            .child(list);
        let filter_pane = div()
            .v_flex()
            .flex_none()
            .gap_1()
            .bg(theme.secondary)
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .pt_2()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child("筛选 / Filters"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{} 条", rows.len())),
                    ),
            )
            .child(filter_row)
            .child(color_filter_row);
        v_resizable("annotation-tab-split")
            .with_state(&self.annotation_layout_state)
            .child(resizable_panel().child(top_pane))
            .child(
                resizable_panel()
                    .size(px(112.))
                    .size_range(px(92.)..px(190.))
                    .child(filter_pane),
            )
            .into_any_element()
    }

    fn render_annotation_card(
        &mut self,
        row: &AnnotationRow,
        anchor: &Option<(AnchorStatus, String)>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = row.id.clone();
        let anchor_id = row.anchor_id.clone();
        let rebind_id = id.clone();
        let edit_id = id.clone();
        let resolve_id = id.clone();
        let delete_id = id.clone();
        let resolved = row.resolved_at.is_some();
        let (status_label, status_color) = match anchor {
            Some((AnchorStatus::Attached, _)) => ("锚定正常", theme.success),
            Some((AnchorStatus::Modified, _)) => ("原文已修改", theme.warning),
            Some((AnchorStatus::NeedsReview, _)) => ("待复核", theme.warning),
            Some((AnchorStatus::Detached, _)) => ("原文已删除，等待重新关联", theme.danger),
            None => ("锚点缺失", theme.danger),
        };
        let quote = anchor
            .as_ref()
            .map(|(_, quote)| quote.clone())
            .unwrap_or_default();
        let actions = div()
            .h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new(format!("annotation-locate-{id}"))
                    .ghost()
                    .xsmall()
                    .label("定位")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let range = this
                            .active_adapter()
                            .and_then(|adapter| adapter.annotation_anchor(&anchor_id))
                            .map(|anchor| anchor.state.range_utf8.clone());
                        if let Some(range) = range
                            && let Some(adapter) = this.active_adapter()
                        {
                            adapter.navigate_to_range(range, window, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new(format!("annotation-rebind-{id}"))
                    .ghost()
                    .xsmall()
                    .label("重绑选区")
                    .tooltip("先选中新文字，再点击 / Select the new text first")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rebind_annotation(&rebind_id, cx);
                    })),
            )
            .child(
                Button::new(format!("annotation-edit-{id}"))
                    .ghost()
                    .xsmall()
                    .label("编辑")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_edit_annotation_dialog(&edit_id, window, cx);
                    })),
            )
            .child(
                Button::new(format!("annotation-resolve-{id}"))
                    .ghost()
                    .xsmall()
                    .label(if resolved { "重开" } else { "解决" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_annotation_resolved(&resolve_id, cx);
                    })),
            )
            .child(
                Button::new(format!("annotation-delete-{id}"))
                    .ghost()
                    .xsmall()
                    .label("删除")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_delete_annotation(&delete_id, window, cx);
                    })),
            );

        div()
            .id(format!("annotation-card-{}", row.id))
            .v_flex()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .text_color(status_color)
                    .child(status_label)
                    .when(resolved, |row| {
                        row.child(div().text_color(theme.muted_foreground).child("已解决"))
                    })
                    .child(div().flex_1())
                    .child({
                        let mut swatches = div().h_flex().items_center().gap_1();
                        for (key, label, _) in ANNOTATION_COLORS {
                            let selected = row.color == key;
                            let color_id = id.clone();
                            swatches = swatches.child(
                                div()
                                    .id(format!("annotation-color-set-{id}-{key}"))
                                    .size(px(20.))
                                    .rounded(px(10.))
                                    .bg(annotation_color(key, 0.95))
                                    .border_2()
                                    .border_color(if selected {
                                        theme.foreground
                                    } else {
                                        theme.border
                                    })
                                    .cursor_pointer()
                                    .tooltip(move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(format!(
                                            "{label}色 / {key}"
                                        ))
                                        .build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_annotation_color(&color_id, key, cx);
                                    })),
                            );
                        }
                        swatches
                    }),
            )
            .child(div().text_size(px(13.)).child(row.body.clone()))
            .when(!quote.is_empty(), |card| {
                card.child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .line_clamp(2)
                        .child(format!("「{quote}」")),
                )
            })
            .child(actions)
            .into_any_element()
    }
}
