//! Multi-target entity-link fields (e.g. event participants): toggle several
//! target entities and save the ordered foreign-key links in one transaction.
//! / 多目标实体链接字段（如事件参与者）：勾选多个目标词条并以单事务保存有序外键。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AppContext as _, Context, ParentElement as _, Styled as _, Window, div, px};

use crate::workspace::Workbench;

struct MultiLinkDraft {
    selected: Vec<String>,
}

impl Workbench {
    /// Opens the multi-target picker for an `EntityLinks` field.
    /// / 打开 EntityLinks 字段的多目标选择器。
    pub fn open_multi_link_editor(
        &mut self,
        field_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(detail) = self.lore_detail.clone() else {
            return;
        };
        let entity_id = detail.entity.id.clone();
        let Some(field) = detail
            .fields
            .iter()
            .find(|field| field.definition.id == field_id)
            .cloned()
        else {
            return;
        };
        let targets = self
            .project
            .store
            .entities(None)
            .unwrap_or_default()
            .into_iter()
            .filter(|target| target.id != entity_id)
            .collect::<Vec<_>>();
        let selected = field.links.iter().map(|(id, _)| id.clone()).collect();
        let draft = cx.new(|_| MultiLinkDraft { selected });
        let entity = cx.entity();
        let field_label = field.definition.label.clone();
        let field_id = field_id.to_owned();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let content_draft = draft.clone();
            let footer_draft = draft.clone();
            let targets = targets.clone();
            let entity = entity.clone();
            let entity_id = entity_id.clone();
            let field_id = field_id.clone();
            let field_label = field_label.clone();
            dialog
                .title(format!("编辑 · {field_label}"))
                .w(px(480.))
                .content(move |content, _, cx| {
                    let mut list = content.v_flex().gap_1().text_size(px(12.)).child(
                        div().child("可多选；保存后按选择顺序建立外键 / Multi-select, ordered"),
                    );
                    if targets.is_empty() {
                        list = list.child(div().child("还没有其他词条 / No other entities"));
                    }
                    for target in &targets {
                        let selected = content_draft.read(cx).selected.contains(&target.id);
                        let target_id = target.id.clone();
                        let draft = content_draft.clone();
                        list = list.child(
                            Button::new(format!("multi-link-{}", target.id))
                                .outline()
                                .small()
                                .when(selected, |button| button.primary())
                                .label(format!(
                                    "{}{} · {}",
                                    if selected { "✓ " } else { "" },
                                    target.name,
                                    target.kind.label()
                                ))
                                .on_click(move |_, _, cx| {
                                    draft.update(cx, |draft, cx| {
                                        if let Some(index) =
                                            draft.selected.iter().position(|id| id == &target_id)
                                        {
                                            draft.selected.remove(index);
                                        } else {
                                            draft.selected.push(target_id.clone());
                                        }
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    list
                })
                .footer({
                    let draft = footer_draft.clone();
                    let entity = entity.clone();
                    let entity_id = entity_id.clone();
                    let field_id = field_id.clone();
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("multi-link-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("multi-link-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let selected = draft.read(cx).selected.clone();
                                    let saved = entity.update(cx, |this, cx| {
                                        match this
                                            .project
                                            .store
                                            .set_field_links(&entity_id, &field_id, &selected)
                                        {
                                            Ok(()) => {
                                                this.select_lore_entity(&entity_id, window, cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "链接保存失败 / Save link failed: {error}"
                                                );
                                                cx.notify();
                                                false
                                            }
                                        }
                                    });
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        )
                })
        });
    }
}
