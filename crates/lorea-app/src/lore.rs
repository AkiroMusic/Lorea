//! Lore workspace: six built-in entity kinds, aliases, tags, typed fields,
//! field links, introductions and gallery references. Entity identity is a
//! UUID; renaming never rewrites prose. `/ 设定工作区：六类词条、别名、标签、
//! 类型字段、字段链接、介绍与图集引用；词条以 UUID 为身份，改名不改写正文。

use std::collections::HashMap;

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::{
    ActiveTheme as _, InteractiveElementExt as _, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div, px,
};
use lorea_store::{EntityImageRow, EntityKind, EntityLinkHit, EntityRow, FieldDefinitionRow};
use uuid::Uuid;

use crate::context_menu::{ContextMenuItem, context_menu};
use crate::workspace::Workbench;

/// Loaded detail for the selected entity. / 选中词条的已加载详情。
#[derive(Clone, Debug)]
pub struct LoreDetail {
    pub entity: EntityRow,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub fields: Vec<LoreField>,
    pub images: Vec<EntityImageRow>,
}

/// One built-in field with its current scalar and links.
/// / 一个内置字段及其当前标量与链接。
#[derive(Clone, Debug)]
pub struct LoreField {
    pub definition: FieldDefinitionRow,
    pub value: String,
    pub links: Vec<(String, String)>,
}

struct LoreDraft {
    kind: EntityKind,
    name: gpui_kit::Entity<InputState>,
}

fn now_seconds() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

fn value_text(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .map(|value| match value {
            serde_json::Value::String(text) => text,
            other => other.to_string(),
        })
        .unwrap_or_else(|_| raw.to_owned())
}

/// Parses a Number field input into a real JSON number: integer first, then a
/// finite float. / 把 Number 字段输入解析为真正的 JSON 数字：先整数，再有限小数。
fn field_number(value: &str) -> Option<serde_json::Value> {
    if let Ok(number) = value.parse::<i64>() {
        Some(serde_json::Value::from(number))
    } else {
        value
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(serde_json::Value::Number)
    }
}

impl Workbench {
    /// Reloads the active-kind list, applying the search box as a literal
    /// substring filter on names. `/ 重新加载当前类型列表，搜索框按名称字面匹配。
    pub fn reload_lore(&mut self, cx: &mut Context<Self>) {
        let kind = self.lore_kind;
        let query = self.lore_search.read(cx).value().trim().to_lowercase();
        match self.project.store.entities(Some(kind)) {
            Ok(rows) => {
                self.lore_entities = rows
                    .into_iter()
                    .filter(|row| query.is_empty() || row.name.to_lowercase().contains(&query))
                    .collect();
            }
            Err(error) => {
                self.status_message = format!("读取设定失败 / Load lore failed: {error}");
            }
        }
        if self
            .lore_selected
            .as_ref()
            .is_some_and(|id| !self.lore_entities.iter().any(|row| row.id == *id))
        {
            self.lore_selected = None;
            self.lore_detail = None;
        }
        cx.notify();
    }

    /// Selects an entity and loads aliases, tags, fields, links and intro.
    /// / 选中词条并加载别名、标签、字段、链接与介绍。
    pub fn select_lore_entity(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The introduction buffer is shared across entities: auto-save the
        // outgoing text first and abort the switch when saving fails.
        // / 介绍缓冲区为词条共享：先自动保存离开的文本，保存失败则中止切换。
        if !self.flush_lore_intro(cx) {
            let reason = std::mem::take(&mut self.status_message);
            self.status_message = format!("未切换词条 / Switch aborted: {reason}");
            cx.notify();
            return;
        }
        let entity = match self.project.store.entity(id) {
            Ok(Some(entity)) => entity,
            Ok(None) => {
                self.status_message = "词条不存在 / Entity missing".to_owned();
                cx.notify();
                return;
            }
            Err(error) => {
                self.status_message = format!("读取词条失败 / Load entity failed: {error}");
                cx.notify();
                return;
            }
        };
        // A failed read aborts the switch: the editors prefill dialog inputs
        // from these rows, and their saves replace (delete-all-then-insert),
        // so a silent empty read followed by an ordinary save wipes the real
        // data. / 这些读取失败时中止切换：编辑对话框以它们预填，保存又是先
        // 整表删除再插入，静默置空后一次普通保存就会抹掉真实数据。
        let (aliases, tags, images) = match (
            self.project.store.entity_aliases(id),
            self.project.store.entity_tags(id),
            self.project.store.entity_images(id),
        ) {
            (Ok(aliases), Ok(tags), Ok(images)) => (aliases, tags, images),
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                self.status_message = format!("读取设定失败 / Load lore failed: {error}");
                cx.notify();
                return;
            }
        };
        let gallery = images
            .iter()
            .filter_map(|image| {
                self.project
                    .store
                    .asset(&image.asset_id)
                    .ok()
                    .flatten()
                    .map(|asset| (image.clone(), asset))
            })
            .collect::<Vec<_>>();
        let definitions = match self.project.store.field_definitions(entity.kind) {
            Ok(definitions) => definitions,
            Err(error) => {
                self.status_message = format!("读取字段失败 / Load fields failed: {error}");
                cx.notify();
                return;
            }
        };
        // Field values and links prefill the field editors the same way, and
        // their saves also replace existing rows. / 字段值与链接同样预填编辑
        // 对话框，其保存同样是替换式写入。
        let (values, links) = match (
            self.project.store.field_values(id),
            self.project.store.field_links(id),
        ) {
            (Ok(values), Ok(links)) => (values, links),
            (Err(error), _) | (_, Err(error)) => {
                self.status_message = format!("读取字段失败 / Load fields failed: {error}");
                cx.notify();
                return;
            }
        };
        let mut value_map: HashMap<String, String> = values.into_iter().collect();
        let mut field = Vec::with_capacity(definitions.len());
        for definition in definitions {
            let raw = value_map.remove(&definition.id);
            let link_targets = links
                .iter()
                .filter(|link| link.field_id == definition.id)
                .filter_map(|link| {
                    self.project
                        .store
                        .entity(&link.target_id)
                        .ok()
                        .flatten()
                        .map(|target| (target.id, target.name))
                })
                .collect::<Vec<_>>();
            field.push(LoreField {
                definition,
                value: raw.as_deref().map(value_text).unwrap_or_default(),
                links: link_targets,
            });
        }
        self.lore_backlinks = self
            .project
            .store
            .entity_links_for_target(id)
            .unwrap_or_default();
        let intro = self
            .project
            .store
            .load(&entity.intro_document_id)
            .ok()
            .flatten();
        let (intro_text, intro_revision) = intro
            .map(|document| (document.text, document.revision))
            .unwrap_or_default();
        // Re-selecting the same entity with an unchanged buffer keeps the
        // editor and its undo history instead of a redundant set_value.
        // / 同词条且缓冲未变时保留编辑器与撤销历史，不做冗余 set_value。
        let same_buffer = self.lore_intro_document.as_deref()
            == Some(entity.intro_document_id.as_str())
            && self.lore_intro.read(cx).value() == intro_text;
        if !same_buffer {
            // Baseline for the dirty check before set_value swaps the buffer.
            // / set_value 换缓冲区前记录脏检查基线。
            self.lore_intro_saved_text = intro_text.clone();
            self.lore_intro
                .update(cx, |editor, cx| editor.set_value(intro_text, window, cx));
            self.lore_intro_document = Some(entity.intro_document_id.clone());
        }
        self.lore_intro_revision = intro_revision;
        self.lore_selected = Some(entity.id.clone());
        // The event time section on the detail pane reads this cached row; the
        // timeline editor writes the same record. / 详情页的事件时间区读取此
        // 缓存行；时间线编辑器写入同一条记录。
        self.lore_event_time = if entity.kind == EntityKind::Event {
            self.project.store.event_time(&entity.id).ok().flatten()
        } else {
            None
        };
        // Assigned with the rest of the detail so a failed read aborts the
        // switch without mixing one entity's gallery into another's pane.
        // / 与详情一起赋值：任一读取失败即中止切换，不会把一个词条的图集
        // 混进另一个词条的详情页。
        self.lore_gallery = gallery;
        self.lore_detail = Some(LoreDetail {
            entity,
            aliases,
            tags,
            fields: field,
            images,
        });
        cx.notify();
    }

    /// Saves the introduction as the next document revision. Manual and quiet:
    /// no dialog interrupts writing. / 以文档下一版本保存介绍，手动且安静，不弹窗。
    pub fn save_lore_intro(&mut self, cx: &mut Context<Self>) {
        let Some(document_id) = self.lore_intro_document.clone() else {
            return;
        };
        let text = self.lore_intro.read(cx).value().to_string();
        let Ok(Some(mut document)) = self.project.store.load(&document_id) else {
            self.status_message = "读取介绍失败 / Load introduction failed".to_owned();
            cx.notify();
            return;
        };
        if document.text == text {
            self.status_message = "介绍没有变化 / Introduction unchanged".to_owned();
            cx.notify();
            return;
        }
        let base = document.revision;
        document.revision = base + 1;
        document.text = text;
        match self
            .project
            .store
            .save(&document, lorea_store::ExpectedRevision::Exact(base))
        {
            Ok(()) => {
                self.lore_intro_revision = document.revision;
                self.lore_intro_saved_text = document.text.clone();
                self.status_message = "介绍已保存 / Introduction saved".to_owned();
            }
            Err(error) => {
                self.status_message = format!("介绍保存失败 / Save failed: {error}");
            }
        }
        cx.notify();
    }

    /// Whether the shared introduction editor holds text not yet persisted.
    /// / 共享介绍编辑器是否持有尚未持久化的文本。
    pub(crate) fn lore_intro_dirty(&self, cx: &App) -> bool {
        self.lore_intro_document.is_some()
            && self.lore_intro.read(cx).value() != self.lore_intro_saved_text
    }

    /// Quietly saves a dirty introduction; `false` means the save failed and
    /// the reason is already in the status bar. / 安静保存未存介绍；返回
    /// `false` 表示保存失败，原因已在状态栏。
    pub(crate) fn flush_lore_intro(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.lore_intro_dirty(cx) {
            return true;
        }
        self.save_lore_intro(cx);
        // Still dirty means the save above failed. / 仍为脏即上方保存失败。
        !self.lore_intro_dirty(cx)
    }

    /// New-entity dialog with a kind picker. / 带类型选择的新建词条对话框。
    pub fn open_new_entity_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One dialog at a time: a double click can reach the opener twice.
        // / 同时只保留一个对话框：双击可能连触两次入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("词条名称 / Name"));
        let state = cx.new(|_| LoreDraft {
            kind: self.lore_kind,
            name,
        });
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let state = state.clone();
            let entity = entity.clone();
            let footer_state = state.clone();
            let footer_entity = entity.clone();
            dialog
                .title("新建词条 / New entity")
                .w(px(480.))
                .content(move |content, _, cx| {
                    let draft = state.read(cx);
                    let current = draft.kind;
                    let name_input = draft.name.clone();
                    let mut kinds = div().h_flex().flex_wrap().gap_1();
                    for kind in EntityKind::ALL {
                        let selected = current == kind;
                        let state = state.clone();
                        kinds = kinds.child(
                            Button::new(format!("lore-new-kind-{}", kind.as_str()))
                                .ghost()
                                .xsmall()
                                .when(selected, |button| button.primary())
                                .label(kind.label())
                                .on_click(move |_, _, cx| {
                                    state.update(cx, |draft, _| draft.kind = kind);
                                }),
                        );
                    }
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(kinds)
                        .child(Input::new(&name_input))
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("lore-new-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("lore-new-ok")
                                .primary()
                                .label("创建 / Create")
                                .on_click(move |_, window, cx| {
                                    let draft = footer_state.read(cx);
                                    let name = draft.name.read(cx).value().trim().to_owned();
                                    let kind = draft.kind;
                                    if name.is_empty() {
                                        return;
                                    }
                                    let id = Uuid::new_v4().to_string();
                                    let document_id = Uuid::new_v4().to_string();
                                    let created = footer_entity.update(cx, |this, cx| {
                                        match this.project.store.create_entity(
                                            &id,
                                            kind,
                                            &name,
                                            &document_id,
                                            now_seconds(),
                                        ) {
                                            Ok(()) => {
                                                this.reload_lore(cx);
                                                this.select_lore_entity(&id, window, cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "创建词条失败 / Create failed: {error}"
                                                );
                                                cx.notify();
                                                false
                                            }
                                        }
                                    });
                                    if created {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    /// Rename dialog; the UUID identity and every link stay unchanged.
    /// / 重命名对话框；UUID 身份与所有链接保持不变。
    pub fn open_rename_entity_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One dialog at a time: a double click can reach the row, its edit
        // button and the opener in sequence. / 同时只保留一个对话框：双击可能
        // 先后触发行、编辑按钮与入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(detail) = self.lore_detail.clone() else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(detail.entity.name.clone(), window, cx);
            input
        });
        let entity = cx.entity();
        let id = detail.entity.id.clone();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let id = id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_id = id.clone();
            dialog
                .title("重命名词条 / Rename entity")
                .w(px(420.))
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("lore-rename-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("lore-rename-ok")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let name = footer_input.read(cx).value().trim().to_owned();
                                    if name.is_empty() {
                                        return;
                                    }
                                    let saved = footer_entity.update(cx, |this, cx| {
                                        match this.project.store.rename_entity(
                                            &footer_id,
                                            &name,
                                            now_seconds(),
                                        ) {
                                            Ok(_) => {
                                                this.reload_lore(cx);
                                                this.select_lore_entity(&footer_id, window, cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message =
                                                    format!("重命名失败 / Rename failed: {error}");
                                                cx.notify();
                                                false
                                            }
                                        }
                                    });
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    /// Soft-deletes an entity after confirmation; content is kept for restore.
    /// / 确认后软删除词条；内容保留以便恢复。
    pub fn confirm_delete_entity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One dialog at a time: a double click can reach the opener twice.
        // / 同时只保留一个对话框：双击可能连触两次入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(detail) = self.lore_detail.clone() else {
            return;
        };
        let entity = cx.entity();
        let id = detail.entity.id.clone();
        let name = detail.entity.name.clone();
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let id = id.clone();
            let name = name.clone();
            alert
                .title("删除词条 / Delete entity")
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .child(div().child(
                            "词条将移出设定库；正文中的链接会显示目标已删除 / \
                             The entity leaves the library; prose links report a missing target",
                        ))
                })
                .ok_text("删除 / Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        let _ = this.project.store.soft_delete_entity(&id, now_seconds());
                        this.lore_selected = None;
                        this.lore_detail = None;
                        this.reload_lore(cx);
                        this.status_message = "词条已删除 / Entity deleted".to_owned();
                        cx.notify();
                    });
                    true
                })
        });
    }

    /// Alias/tag editor: comma-separated text, quiet dialog, no popup during
    /// writing. / 别名/标签编辑器：逗号分隔，安静对话框，写作中不弹窗。
    pub fn open_lore_list_dialog(
        &mut self,
        tags: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One dialog at a time: a double click can reach the row, its edit
        // button and the opener in sequence. / 同时只保留一个对话框：双击可能
        // 先后触发行、编辑按钮与入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(detail) = self.lore_detail.clone() else {
            return;
        };
        let id = detail.entity.id.clone();
        let existing = if tags {
            detail.tags.clone()
        } else {
            detail.aliases.clone()
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(existing.join(", "), window, cx);
            input
        });
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let id = id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_id = id.clone();
            dialog
                .title(if tags {
                    "编辑标签 / Edit tags"
                } else {
                    "编辑别名 / Edit aliases"
                })
                .w(px(440.))
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("lore-list-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("lore-list-ok")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let raw = footer_input.read(cx).value().to_string();
                                    let items = raw
                                        .split([',', '，'])
                                        .map(str::trim)
                                        .filter(|item| !item.is_empty())
                                        .map(str::to_owned)
                                        .collect::<Vec<_>>();
                                    let saved = footer_entity.update(cx, |this, cx| {
                                        let result = if tags {
                                            this.project.store.set_entity_tags(
                                                &footer_id,
                                                &items,
                                                now_seconds(),
                                            )
                                        } else {
                                            this.project
                                                .store
                                                .set_entity_aliases(&footer_id, &items)
                                        };
                                        match result {
                                            Ok(()) => {
                                                this.select_lore_entity(&footer_id, window, cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = if tags {
                                                    format!(
                                                        "标签保存失败 / Save tags failed: {error}"
                                                    )
                                                } else {
                                                    format!(
                                                        "别名保存失败 / Save aliases failed: \
                                                         {error}"
                                                    )
                                                };
                                                cx.notify();
                                                false
                                            }
                                        }
                                    });
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    /// Opens the editor that matches a field's declared value type: scalar
    /// text, one link target, or several. Shared by the row's edit button and
    /// its double-click. / 按字段声明类型打开编辑器：标量、单链接或多链接；
    /// 行内编辑按钮与双击共用此入口。
    pub fn open_field_editor(
        &mut self,
        field_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A double click fires the button once and the row once; the second
        // opener must not stack another dialog over the first.
        // / 双击会先后触发按钮与行的编辑；第二个入口不得再叠一层对话框。
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(detail) = self.lore_detail.clone() else {
            return;
        };
        let Some(field) = detail
            .fields
            .iter()
            .find(|field| field.definition.id == field_id)
        else {
            return;
        };
        match field.definition.value_type.as_str() {
            "EntityLinks" => self.open_multi_link_editor(field_id, window, cx),
            "EntityLink" => self.open_field_link_picker(field_id, window, cx),
            // Number and Enum share the scalar dialog; the save below branches
            // on the declared type (an Enum value is a string by declaration).
            // / Number 与 Enum 共用标量对话框；下方保存按声明类型分派（Enum
            // 的值按声明本就是字符串）。
            _ => self.open_field_edit_dialog(field_id, window, cx),
        }
    }

    /// Edits one scalar field as JSON string/number; an empty value removes
    /// the row. / 以 JSON 字符串/数字编辑单个标量字段；空值移除该行。
    pub fn open_field_edit_dialog(
        &mut self,
        field_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(field.value.clone(), window, cx);
            input
        });
        let entity = cx.entity();
        let field_id = field_id.to_owned();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let entity_id = entity_id.clone();
            let field_id = field_id.clone();
            let field_label = field.definition.label.clone();
            // Number fields persist a real JSON number instead of a JSON
            // string. / Number 字段持久化为真正的 JSON 数字，而非 JSON 字符串。
            let is_number = field.definition.value_type == "Number";
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_entity_id = entity_id.clone();
            let footer_field_id = field_id.clone();
            dialog
                .title(format!("编辑 · {field_label}"))
                .w(px(480.))
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("lore-field-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("lore-field-ok")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let value = footer_input.read(cx).value().trim().to_owned();
                                    let entity_id = footer_entity_id.clone();
                                    let field_id = footer_field_id.clone();
                                    let saved = footer_entity.update(cx, |this, cx| {
                                        let result = if value.is_empty() {
                                            this.project
                                                .store
                                                .delete_field_value(&entity_id, &field_id)
                                        } else if is_number {
                                            match field_number(&value) {
                                                Some(number) => {
                                                    let json = serde_json::to_string(&number)
                                                        .unwrap_or_else(|_| "null".to_owned());
                                                    this.project.store.set_field_value(
                                                        &entity_id, &field_id, &json,
                                                    )
                                                }
                                                None => {
                                                    this.status_message =
                                                        "请输入数字 / Enter a number".to_owned();
                                                    cx.notify();
                                                    return false;
                                                }
                                            }
                                        } else {
                                            let json = serde_json::to_string(&value)
                                                .unwrap_or_else(|_| "\"\"".to_owned());
                                            this.project
                                                .store
                                                .set_field_value(&entity_id, &field_id, &json)
                                        };
                                        match result {
                                            Ok(()) => {
                                                this.select_lore_entity(&entity_id, window, cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "字段保存失败 / Save field failed: {error}"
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
                        ),
                )
        });
    }

    /// Picks one link target for an `EntityLink`/`EntityLinks` field. Multiple
    /// targets are a later extension; one explicit target is already a real
    /// foreign key. / 为链接字段选择一个目标；多目标后续扩展，单个显式目标已是
    /// 真实外键。
    pub fn open_field_link_picker(
        &mut self,
        field_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One dialog at a time: a double click can reach the row, its edit
        // button and the opener in sequence. / 同时只保留一个对话框：双击可能
        // 先后触发行、编辑按钮与入口，不能再叠层。
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(detail) = self.lore_detail.clone() else {
            return;
        };
        let entity_id = detail.entity.id.clone();
        let field = detail
            .fields
            .iter()
            .find(|field| field.definition.id == field_id)
            .cloned();
        let Some(field) = field else {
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
        let entity = cx.entity();
        let field_id = field_id.to_owned();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let has_link = !field.links.is_empty();
            let entity = entity.clone();
            let entity_id = entity_id.clone();
            let field_id = field_id.clone();
            let field_label = field.definition.label.clone();
            let targets = targets.clone();
            // The content closure consumes the handles above; the footer's
            // clear action carries its own. / 内容闭包消费上方句柄；页脚的清除
            // 动作持有独立的一份。
            let clear_entity = entity.clone();
            let clear_entity_id = entity_id.clone();
            let clear_field_id = field_id.clone();
            dialog
                .title(format!("选择链接 · {field_label}"))
                .w(px(460.))
                .content(move |content, _, _| {
                    let mut list = content.v_flex().gap_1().text_size(px(12.));
                    if targets.is_empty() {
                        list = list.child(div().child("还没有其他词条 / No other entities"));
                    }
                    for target in &targets {
                        let entity = entity.clone();
                        let entity_id = entity_id.clone();
                        let field_id = field_id.clone();
                        let target_id = target.id.clone();
                        let label = format!("{} · {}", target.name, target.kind.label());
                        list = list.child(
                            Button::new(format!("lore-link-{}", target.id))
                                .outline()
                                .small()
                                .label(label)
                                .on_click(move |_, window, cx| {
                                    let saved = entity.update(cx, |this, cx| {
                                        match this.project.store.set_field_links(
                                            &entity_id,
                                            &field_id,
                                            std::slice::from_ref(&target_id),
                                        ) {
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
                        );
                    }
                    list
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .when(has_link, |footer| {
                            footer.child(
                                Button::new("lore-link-clear")
                                    .outline()
                                    .label("清除链接 / Clear link")
                                    .on_click(move |_, window, cx| {
                                        let saved = clear_entity.update(cx, |this, cx| match this
                                            .project
                                            .store
                                            .set_field_links(&clear_entity_id, &clear_field_id, &[])
                                        {
                                            Ok(()) => {
                                                this.select_lore_entity(
                                                    &clear_entity_id,
                                                    window,
                                                    cx,
                                                );
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "链接保存失败 / Save link failed: {error}"
                                                );
                                                cx.notify();
                                                false
                                            }
                                        });
                                        if saved {
                                            window.close_dialog(cx);
                                        }
                                    }),
                            )
                        })
                        .child(
                            Button::new("lore-link-cancel")
                                .label("关闭 / Close")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }

    /// Links the current prose selection to an entity as an explicit link.
    /// Flushes first and writes the new anchor + link in one transaction;
    /// returns whether the bundle was actually written.
    /// / 把正文当前选区显式链接到词条；先保存，再以单事务写入新锚点与链接，
    /// 返回链接包是否确实写入。
    pub fn link_selection_to_entity(&mut self, entity_id: &str, cx: &mut Context<Self>) -> bool {
        let target = match self.project.store.entity(entity_id) {
            Ok(Some(target)) if target.deleted_at.is_none() => target,
            _ => {
                self.status_message =
                    "目标词条不存在或已删除 / Target entity is missing".to_owned();
                cx.notify();
                return false;
            }
        };
        let Some(range) = self
            .active_adapter()
            .and_then(|adapter| adapter.selection_range(cx))
        else {
            self.status_message =
                "请先在正文中选中要链接的文字 / Select text in the editor first".to_owned();
            cx.notify();
            return false;
        };
        let Some(chapter_id) = self.active.clone() else {
            return false;
        };
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            return false;
        };
        let chapter_title = self
            .active_adapter()
            .map(|adapter| adapter.title.clone())
            .unwrap_or_default();
        self.flush_active(cx);
        if self.has_unsaved_changes() {
            self.status_message =
                "保存未完成，未创建链接 / Save pending; link not created".to_owned();
            cx.notify();
            return false;
        }
        let anchor_id = Uuid::new_v4().to_string();
        let link_id = Uuid::new_v4().to_string();
        let Some(adapter) = self.adapters.get_mut(&chapter_id) else {
            return false;
        };
        if let Err(failure) = adapter.add_entity_link_anchor(anchor_id.clone(), range.clone()) {
            self.status_message = failure.to_string();
            cx.notify();
            return false;
        }
        let (anchors, revision) = {
            let adapter = self.adapters.get(&chapter_id).expect("adapter just used");
            (adapter.stored_anchors(), adapter.persisted_revision())
        };
        let hit = EntityLinkHit {
            id: link_id,
            document_id: document_id.clone(),
            anchor_id: anchor_id.clone(),
            target_entity_id: target.id.clone(),
            origin: "Explicit".to_owned(),
            created_at: now_seconds(),
            chapter_title,
            quote: String::new(),
            range_utf8: range,
            anchor_state: "Attached".to_owned(),
        };
        let saved = match self.project.store.save_entity_link_bundle(
            &document_id,
            revision,
            &anchors,
            std::slice::from_ref(&hit),
            &[],
        ) {
            Ok(()) => {
                self.load_active_entity_links(cx);
                self.status_message =
                    format!("已链接到「{}」 / Linked to {}", target.name, target.name);
                true
            }
            Err(error) => {
                if let Some(adapter) = self.adapters.get_mut(&chapter_id) {
                    adapter.remove_annotation_anchor(&anchor_id);
                }
                self.status_message = format!("链接未保存 / Link not saved: {error}");
                false
            }
        };
        cx.notify();
        saved
    }

    /// Navigates to an explicit occurrence from the lore detail pane.
    /// / 从设定详情定位到一条显式链接出场。
    pub fn navigate_entity_link(
        &mut self,
        hit: &EntityLinkHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chapter) = self
            .chapters
            .iter()
            .find(|row| row.document_id == hit.document_id && row.deleted_at.is_none())
            .cloned()
        else {
            self.status_message =
                "该链接所在章节不存在或在回收站中 / Chapter is missing or trashed".to_owned();
            cx.notify();
            return;
        };
        self.workspace = crate::workspace::WorkspaceKind::Writing;
        if self
            .active_adapter()
            .is_some_and(|adapter| adapter.document_id == hit.document_id)
        {
            if let Some(adapter) = self.active_adapter() {
                adapter.navigate_to_range(hit.range_utf8.clone(), window, cx);
            }
        } else {
            self.pending_link_nav = Some((hit.document_id.clone(), hit.range_utf8.clone()));
            self.switch_chapter(&chapter.id, window, cx);
        }
        cx.notify();
    }

    /// Drawer lore tab: search plus a one-click “link selection” action.
    /// / 抽屉设定标签：搜索与一键“链接当前选区”。
    pub fn render_lore_drawer_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut list = div()
            .id("drawer-lore-list")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1()
            .px_2()
            .py_2();
        if self.drawer_entities.is_empty() {
            list = list.child(
                div()
                    .py_3()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child("还没有词条；在设定工作区新建 / No entities yet"),
            );
        }
        for row in &self.drawer_entities {
            let id = row.id.clone();
            list = list.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .hover(|style| style.bg(theme.list_hover))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .v_flex()
                            .child(div().truncate().text_size(px(12.)).child(row.name.clone()))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child(row.kind.label()),
                            ),
                    )
                    .child(
                        Button::new(format!("lore-link-selection-{}", row.id))
                            .outline()
                            .xsmall()
                            .label("链接选区")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.link_selection_to_entity(&id, cx);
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
                    .v_flex()
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .child(Input::new(&self.drawer_lore_search))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child("先选中正文文字，再点词条右侧“链接选区”"),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    /// Loads mention candidates for the active document with entity names and
    /// quoted text. / 加载当前文档候选，附词条名与引文。
    pub fn load_mention_candidates(&mut self, _cx: &mut Context<Self>) {
        self.lore_candidates.clear();
        let Some((document_id, text)) = self
            .active_adapter()
            .map(|adapter| (adapter.document_id.clone(), adapter.text().to_owned()))
        else {
            return;
        };
        let Ok(rows) = self.project.store.mention_candidates(&document_id) else {
            return;
        };
        for row in rows {
            let name = self
                .project
                .store
                .entity(&row.entity_id)
                .ok()
                .flatten()
                .map(|entity| entity.name)
                .unwrap_or_else(|| "?".to_owned());
            let quote = text
                .get(row.start_byte..row.end_byte)
                .unwrap_or("")
                .to_owned();
            self.lore_candidates.push((row, name, quote));
        }
    }

    /// Scans the active chapter for entity names/aliases, keeps the longest
    /// match at each start, removes ranges already explicitly linked to the
    /// same entity, and replaces the stored candidate set. Ambiguous names
    /// stay as separate candidates; nothing is auto-confirmed.
    /// / 扫描当前章的名称/别名，每个起点保留最长匹配，排除已显式链接到同一
    /// 词条的范围，并替换候选集；同名保持多个候选，绝不自动确认。
    pub fn scan_mention_candidates(&mut self, cx: &mut Context<Self>) {
        self.scan_mention_candidates_inner(true, cx);
    }

    /// Automatic background pass used when a chapter activates. It refreshes
    /// candidates without replacing the author's status message.
    /// / 章节激活时的自动后台扫描：刷新候选但不覆盖作者的状态消息。
    pub fn scan_mention_candidates_silent(&mut self, cx: &mut Context<Self>) {
        self.scan_mention_candidates_inner(false, cx);
    }

    fn scan_mention_candidates_inner(&mut self, announce: bool, cx: &mut Context<Self>) {
        let Some((document_id, revision, text)) = self.active_adapter().map(|adapter| {
            (
                adapter.document_id.clone(),
                adapter.persisted_revision(),
                adapter.text().to_owned(),
            )
        }) else {
            if announce {
                self.status_message = "没有打开章节 / No active chapter".to_owned();
            }
            cx.notify();
            return;
        };
        // Automatic passes skip the whole entity sweep when the stored
        // candidates already carry this revision and matcher: chapter switches
        // flush saves first, so rows this fresh mean text this fresh. The
        // manual button stays a forced refresh for alias/link changes.
        // / 自动扫描在候选表已是当前 revision 与匹配器时跳过整套实体扫描：切章
        // 前会先保存，行未变即正文未变；手动按钮仍是别名/链接变化后的强制刷新。
        if !announce
            && let Ok(rows) = self.project.store.mention_candidates(&document_id)
            && !rows.is_empty()
            && rows
                .iter()
                .all(|row| row.revision == revision && row.matcher_version == "names-v1")
        {
            self.load_mention_candidates(cx);
            cx.notify();
            return;
        }
        let entities = self.project.store.entities(None).unwrap_or_default();
        let explicit = self
            .project
            .store
            .entity_links_for_document(&document_id)
            .unwrap_or_default();
        let mut names: Vec<(String, String)> = Vec::new();
        for entity in &entities {
            names.push((entity.name.clone(), entity.id.clone()));
            for alias in self
                .project
                .store
                .entity_aliases(&entity.id)
                .unwrap_or_default()
            {
                names.push((alias, entity.id.clone()));
            }
        }
        let mut found: Vec<(usize, usize, String)> = Vec::new();
        for (name, entity_id) in names {
            if name.is_empty() {
                continue;
            }
            let mut offset = 0;
            while let Some(position) = text[offset..].find(&name) {
                let start = offset + position;
                let end = start + name.len();
                let overlaps_link = explicit.iter().any(|link| {
                    link.target_entity_id == entity_id
                        && link.range_utf8.start < end
                        && start < link.range_utf8.end
                });
                if !overlaps_link {
                    found.push((start, end, entity_id.clone()));
                }
                offset = end.max(start + 1);
            }
        }
        // Longest match per start; identical ranges from different entities
        // remain separate ambiguity candidates. / 每个起点保留最长；同一范围
        // 的不同词条保留为歧义候选。
        found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut filtered: Vec<(usize, usize, String)> = Vec::new();
        for candidate in found {
            if let Some(existing) = filtered.last()
                && existing.0 == candidate.0
                && existing.1 > candidate.1
            {
                continue;
            }
            filtered.push(candidate);
        }
        let rows = filtered
            .iter()
            .map(|(start, end, entity_id)| {
                (
                    format!("cand:{document_id}:{entity_id}:{start}:{end}"),
                    *start,
                    *end,
                    entity_id.clone(),
                )
            })
            .collect::<Vec<_>>();
        let count = rows.len();
        match self.project.store.replace_mention_candidates(
            &document_id,
            revision,
            "names-v1",
            &rows,
        ) {
            Ok(()) => {
                self.load_mention_candidates(cx);
                if announce {
                    self.status_message = format!("已扫描 {count} 条候选提及 / {count} candidates");
                }
            }
            Err(error) => {
                if announce {
                    self.status_message = format!("候选扫描失败 / Scan failed: {error}");
                }
            }
        }
        cx.notify();
    }

    /// Confirms one candidate: only while the stored byte range still spells
    /// the entity's name or an alias, selects it and creates the same explicit
    /// link bundle as the drawer action; the candidate is suppressed only
    /// after the link was actually written.
    /// / 确认候选：仅当该字节范围仍拼出词条名或别名时，选中并创建与抽屉动作
    /// 相同的显式链接包；链接确实写入后才抑制该候选。
    pub fn confirm_mention_candidate(&mut self, candidate_id: &str, cx: &mut Context<Self>) {
        let Some((row, _, _)) = self
            .lore_candidates
            .iter()
            .find(|(row, _, _)| row.id == candidate_id)
            .cloned()
        else {
            return;
        };
        let text = self
            .active_adapter()
            .map(|adapter| adapter.text().to_owned());
        // Drifted prose would anchor whatever now occupies the stored range,
        // so the slice must still equal the entity name or one of its aliases.
        // / 正文漂移后该字节范围可能被无关文字占据，切片必须仍等于词条名或
        // 其别名之一。
        let still_valid = text
            .and_then(|text| text.get(row.start_byte..row.end_byte).map(str::to_owned))
            .is_some_and(|slice| {
                self.project
                    .store
                    .entity(&row.entity_id)
                    .ok()
                    .flatten()
                    .is_some_and(|entity| entity.name == slice)
                    || self
                        .project
                        .store
                        .entity_aliases(&row.entity_id)
                        .unwrap_or_default()
                        .contains(&slice)
            });
        if !still_valid {
            self.status_message = "候选已过期，请重新扫描 / Candidate outdated; rescan".to_owned();
            cx.notify();
            return;
        }
        if let Some(adapter) = self.active_adapter() {
            adapter.editor.update(cx, |state, cx| {
                state.set_selected_range(row.start_byte..row.end_byte, cx)
            });
        }
        if !self.link_selection_to_entity(&row.entity_id, cx) {
            // The failure reason is already on the status line; keep the
            // candidate visible so it can be retried.
            // / 失败原因已在状态栏；保留候选以便重试。
            return;
        }
        let _ = self.project.store.set_mention_ignored(candidate_id, true);
        self.load_mention_candidates(cx);
    }

    pub fn ignore_mention_candidate(&mut self, candidate_id: &str, cx: &mut Context<Self>) {
        let _ = self.project.store.set_mention_ignored(candidate_id, true);
        self.load_mention_candidates(cx);
        cx.notify();
    }

    /// Loads explicit links of the active document and repaints frames.
    /// / 加载当前文档显式链接并重绘边框。
    pub fn load_active_entity_links(&mut self, cx: &mut Context<Self>) {
        let Some(document_id) = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone())
        else {
            self.entity_links.clear();
            return;
        };
        match self.project.store.entity_links_for_document(&document_id) {
            Ok(links) => self.entity_links = links,
            Err(error) => {
                self.status_message = format!("读取链接失败 / Load links failed: {error}")
            }
        }
        self.refresh_entity_link_highlights(cx);
    }

    /// Paints frames for attached/needs-review explicit links.
    /// / 为已附着/待复核的显式链接绘制边框。
    pub fn refresh_entity_link_highlights(&mut self, cx: &mut Context<Self>) {
        let color = cx.theme().accent;
        let ranges: Vec<std::ops::Range<usize>> = self
            .entity_links
            .iter()
            .filter(|link| {
                link.anchor_state.eq_ignore_ascii_case("Attached")
                    || link.anchor_state.eq_ignore_ascii_case("Modified")
                    || link.anchor_state.eq_ignore_ascii_case("NeedsReview")
            })
            .map(|link| link.range_utf8.clone())
            .collect();
        if let Some(chapter_id) = self.active.clone()
            && let Some(adapter) = self.adapters.get_mut(&chapter_id)
        {
            adapter.set_link_highlights(&ranges, color, cx);
        }
    }

    /// Reloads the drawer's all-kinds entity list. / 重载抽屉的全类型词条列表。
    pub fn reload_drawer_lore(&mut self, cx: &mut Context<Self>) {
        let query = self
            .drawer_lore_search
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        match self.project.store.entities(None) {
            Ok(rows) => {
                self.drawer_entities = rows
                    .into_iter()
                    .filter(|row| query.is_empty() || row.name.to_lowercase().contains(&query))
                    .collect();
            }
            Err(error) => self.status_message = format!("读取设定失败 / Load lore failed: {error}"),
        }
        cx.notify();
    }

    /// Left panel for the lore workspace. / 设定工作区左侧列表。
    pub fn render_lore_sidebar(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let current = self.lore_kind;
        let selected = self.lore_selected.clone();
        let mut kind_row = div().h_flex().flex_wrap().gap_1().px_2();
        for kind in EntityKind::ALL {
            let selected_kind = current == kind;
            kind_row = kind_row.child(
                Button::new(format!("lore-filter-{}", kind.as_str()))
                    .ghost()
                    .xsmall()
                    .when(selected_kind, |button| button.primary())
                    .label(kind.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lore_kind = kind;
                        this.reload_lore(cx);
                    })),
            );
        }
        let mut list = div()
            .id("lore-list")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1()
            .px_2()
            .py_2();
        if self.lore_entities.is_empty() {
            list = list.child(
                div()
                    .py_4()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child("还没有词条 / No entities yet"),
            );
        }
        for row in &self.lore_entities {
            let active = selected.as_deref() == Some(row.id.as_str());
            let id = row.id.clone();
            let row_element = div()
                .id(format!("lore-row-{}", row.id))
                .h_flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .when(active, |element| element.bg(theme.list_active))
                .hover(|style| style.bg(theme.list_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_lore_entity(&id, window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .child(row.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child(row.kind.label().split(" / ").next().unwrap_or("")),
                );
            let open_entity = cx.entity();
            let open_id = row.id.clone();
            let rename_entity = cx.entity();
            let rename_id = row.id.clone();
            let delete_entity = cx.entity();
            let delete_id = row.id.clone();
            list = list.child(context_menu(
                format!("lore-context-{}", row.id),
                row_element.into_any_element(),
                vec![
                    ContextMenuItem::new("打开详情", move |window, cx| {
                        open_entity.update(cx, |this, cx| {
                            this.select_lore_entity(&open_id, window, cx);
                        });
                    }),
                    ContextMenuItem::new("重命名…", move |window, cx| {
                        rename_entity.update(cx, |this, cx| {
                            this.select_lore_entity(&rename_id, window, cx);
                            this.open_rename_entity_dialog(window, cx);
                        });
                    }),
                    ContextMenuItem::new("删除词条", move |window, cx| {
                        delete_entity.update(cx, |this, cx| {
                            this.select_lore_entity(&delete_id, window, cx);
                            this.confirm_delete_entity(window, cx);
                        });
                    })
                    .danger(),
                ],
            ));
        }
        div()
            .v_flex()
            .size_full()
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .v_flex()
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("设定库 / Lore"),
                    )
                    .child(kind_row)
                    .child(Input::new(&self.lore_search))
                    .child(
                        Button::new("lore-new")
                            .primary()
                            .small()
                            .w_full()
                            .icon(gpui_kit::assets::IconName::Plus)
                            .label("新建词条 / New")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_entity_dialog(window, cx)
                            })),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    /// Main pane for the lore workspace: metadata, fields, gallery and intro.
    /// / 设定工作区主面板：元数据、字段、图集与介绍。
    pub fn render_lore_detail(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(detail) = self.lore_detail.clone() else {
            return div()
                .flex_1()
                .h_full()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(theme.muted_foreground)
                .child("选择一个词条，或新建一个 / Select an entity or create one")
                .into_any_element();
        };
        let mut fields = div().v_flex().gap_2();
        for field in &detail.fields {
            // Events edit story time only in the structured section below;
            // the seeded event.time text field would render a second,
            // divergent "故事时间". / 事件仅在下方结构化区编辑故事时间；种子
            // event.time 文本字段会渲染出第二套可能矛盾的同名词面。
            if detail.entity.kind == EntityKind::Event && field.definition.id == "event.time" {
                continue;
            }
            let field_id = field.definition.id.clone();
            let is_link = field.definition.value_type == "EntityLink"
                || field.definition.value_type == "EntityLinks";
            let display = if is_link {
                let names = field
                    .links
                    .iter()
                    .map(|(_, name)| name.clone())
                    .collect::<Vec<_>>();
                if names.is_empty() {
                    "—".to_owned()
                } else {
                    names.join("、")
                }
            } else if field.value.is_empty() {
                "—".to_owned()
            } else {
                field.value.clone()
            };
            let field_label = field.definition.label.clone();
            let entity = cx.entity();
            let row_entity = cx.entity();
            let row_field_id = field_id.clone();
            fields = fields.child(
                div()
                    .id(format!("lore-field-row-{field_id}"))
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .hover(|style| style.bg(theme.list_hover))
                    .cursor_pointer()
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "双击编辑 / Double-click to edit",
                        )
                        .build(window, cx)
                    })
                    .on_double_click(move |_, window, cx| {
                        row_entity.update(cx, |this, cx| {
                            this.open_field_editor(&row_field_id, window, cx);
                        });
                    })
                    .test_support()
                    .child(
                        div()
                            .w(px(96.))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(field_label),
                    )
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(display))
                    .child(
                        Button::new(format!("lore-field-edit-{field_id}"))
                            .ghost()
                            .xsmall()
                            .label(if is_link { "选择链接" } else { "编辑" })
                            .on_click({
                                let field_id = field_id.clone();
                                move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.open_field_editor(&field_id, window, cx);
                                    });
                                }
                            }),
                    ),
            );
        }

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .overflow_hidden()
            .bg(theme.background)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_5()
                    .h(px(52.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("lore-title-block")
                            .v_flex()
                            .gap_0()
                            .rounded(px(4.))
                            .px_1()
                            .hover(|style| style.bg(theme.list_hover))
                            .cursor_pointer()
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "双击重命名 / Double-click to rename",
                                )
                                .build(window, cx)
                            })
                            .on_double_click(cx.listener(|this, _, window, cx| {
                                this.open_rename_entity_dialog(window, cx)
                            }))
                            .test_support()
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(detail.entity.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child(detail.entity.kind.label()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new("lore-rename")
                                    .ghost()
                                    .xsmall()
                                    .label("重命名")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_rename_entity_dialog(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("lore-delete")
                                    .ghost()
                                    .xsmall()
                                    .label("删除")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_delete_entity(window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("lore-detail-scroll")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_3()
                    .p_5()
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child("别名 / Aliases"),
                            )
                            .child(
                                div()
                                    .id("lore-aliases-row")
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded(px(4.))
                                    .px_1()
                                    .hover(|style| style.bg(theme.list_hover))
                                    .cursor_pointer()
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "双击编辑别名 / Double-click to edit aliases",
                                        )
                                        .build(window, cx)
                                    })
                                    .on_double_click(cx.listener(|this, _, window, cx| {
                                        this.open_lore_list_dialog(false, window, cx)
                                    }))
                                    .test_support()
                                    .child(div().flex_1().text_size(px(13.)).child(
                                        if detail.aliases.is_empty() {
                                            "—".to_owned()
                                        } else {
                                            detail.aliases.join("、")
                                        },
                                    ))
                                    .child(
                                        Button::new("lore-edit-aliases")
                                            .ghost()
                                            .xsmall()
                                            .label("编辑")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_lore_list_dialog(false, window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child("标签 / Tags"),
                            )
                            .child(
                                div()
                                    .id("lore-tags-row")
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded(px(4.))
                                    .px_1()
                                    .hover(|style| style.bg(theme.list_hover))
                                    .cursor_pointer()
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "双击编辑标签 / Double-click to edit tags",
                                        )
                                        .build(window, cx)
                                    })
                                    .on_double_click(cx.listener(|this, _, window, cx| {
                                        this.open_lore_list_dialog(true, window, cx)
                                    }))
                                    .test_support()
                                    .child(div().flex_1().text_size(px(13.)).child(
                                        if detail.tags.is_empty() {
                                            "—".to_owned()
                                        } else {
                                            detail.tags.join("、")
                                        },
                                    ))
                                    .child(
                                        Button::new("lore-edit-tags")
                                            .ghost()
                                            .xsmall()
                                            .label("编辑")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_lore_list_dialog(true, window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(fields)
                    .child({
                        let mut section = div().v_flex().gap_1().child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .child("出场与链接 / Appearances"),
                                )
                                .child(
                                    Button::new("lore-scan-candidates")
                                        .outline()
                                        .xsmall()
                                        .label("扫描候选")
                                        .tooltip("按词条名与别名扫描当前章；结果需人工确认")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.scan_mention_candidates(cx)
                                        })),
                                ),
                        );
                        if self.lore_backlinks.is_empty() {
                            section = section.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(
                                        "还没有显式链接；在写作工作区选中文字后从右侧“设定”链接",
                                    ),
                            );
                        }
                        for hit in &self.lore_backlinks {
                            let hit = hit.clone();
                            let entity = cx.entity();
                            let state = if hit.anchor_state.eq_ignore_ascii_case("Attached") {
                                "已附着"
                            } else if hit.anchor_state.eq_ignore_ascii_case("NeedsReview") {
                                "待复核"
                            } else if hit.anchor_state.eq_ignore_ascii_case("Detached") {
                                "失联"
                            } else {
                                "已修改"
                            };
                            section = section.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .py_1()
                                    .border_b_1()
                                    .border_color(theme.border)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .v_flex()
                                            .child(div().text_size(px(12.)).child(format!(
                                                "{} · 「{}」",
                                                hit.chapter_title, hit.quote
                                            )))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(theme.muted_foreground)
                                                    .child(state),
                                            ),
                                    )
                                    .child(
                                        Button::new(format!("lore-goto-{}", hit.id))
                                            .ghost()
                                            .xsmall()
                                            .label("定位")
                                            .on_click(move |_, window, cx| {
                                                entity.update(cx, |this, cx| {
                                                    this.navigate_entity_link(&hit, window, cx)
                                                });
                                            }),
                                    ),
                            );
                        }
                        let candidates = self
                            .lore_candidates
                            .iter()
                            .filter(|(row, _, _)| !row.ignored)
                            .cloned()
                            .collect::<Vec<_>>();
                        if !candidates.is_empty() {
                            section = section.child(
                                div()
                                    .pt_1()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child("候选提及（需人工确认）/ Candidates"),
                            );
                            for (row, name, quote) in candidates {
                                let candidate_id = row.id.clone();
                                let confirm_entity = cx.entity();
                                let ignore_entity = cx.entity();
                                section = section.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .py_1()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .v_flex()
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .child(format!("{} · 「{}」", name, quote)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(theme.muted_foreground)
                                                        .child("自动候选；确认后成为显式链接"),
                                                ),
                                        )
                                        .child(
                                            Button::new(format!("candidate-confirm-{}", row.id))
                                                .primary()
                                                .xsmall()
                                                .label("确认")
                                                .on_click(move |_, _, cx| {
                                                    let id = candidate_id.clone();
                                                    confirm_entity.update(cx, |this, cx| {
                                                        this.confirm_mention_candidate(&id, cx)
                                                    });
                                                }),
                                        )
                                        .child(
                                            Button::new(format!("candidate-ignore-{}", row.id))
                                                .ghost()
                                                .xsmall()
                                                .label("忽略")
                                                .on_click(move |_, _, cx| {
                                                    let id = row.id.clone();
                                                    ignore_entity.update(cx, |this, cx| {
                                                        this.ignore_mention_candidate(&id, cx)
                                                    });
                                                }),
                                        ),
                                );
                            }
                        }
                        section
                    })
                    .when(detail.entity.kind == EntityKind::Event, |column| {
                        // The same event time the timeline edits; this button
                        // and the timeline row share one entity and one store.
                        // / 与时间线编辑的是同一事件时间；按钮与时间线行共用
                        // 同一实体与存储。
                        let id = detail.entity.id.clone();
                        let stored = self
                            .lore_event_time
                            .as_ref()
                            .map(|time| {
                                if time.display_label.is_empty() {
                                    format!("{} · tick {}", time.calendar_name, time.start_tick)
                                } else {
                                    format!("{} · {}", time.calendar_name, time.display_label)
                                }
                            })
                            .unwrap_or_else(|| "未设定故事时间".to_owned());
                        column.child(
                            div()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .child("故事时间 / Story time"),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_size(px(12.))
                                                .text_color(theme.muted_foreground)
                                                .child(stored),
                                        )
                                        .child(
                                            Button::new("lore-event-time")
                                                .ghost()
                                                .xsmall()
                                                .label("编辑时间")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.open_event_time_dialog(&id, window, cx)
                                                    },
                                                )),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .child("介绍 / Introduction"),
                            )
                            .child(Textarea::new(&self.lore_intro).h(px(220.)))
                            .child(
                                Button::new("lore-save-intro")
                                    .outline()
                                    .small()
                                    .icon(gpui_kit::assets::IconName::Save)
                                    .label("保存介绍")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.save_lore_intro(cx)),
                                    ),
                            ),
                    )
                    .child(self.render_lore_gallery(cx)),
            )
            .into_any_element()
    }
}
