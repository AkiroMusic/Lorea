//! Relations workspace: a filterable table of typed entity relations plus a
//! deterministic, pannable/zoomable graph focused on one entity. Both are
//! projections of the single `relations` table; edits happen in dialogs.
//! / 关系工作区：可筛选的类型化词条关系表，以及围绕单个词条的确定性可平移
//! 缩放关系图。两者都是 `relations` 表的投影，编辑通过对话框完成。

use std::collections::{HashMap, HashSet};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, Context, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, PathBuilder, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window, canvas, div, fill, point, px,
    size,
};
use lorea_store::{EntityKind, EntityRow};
use uuid::Uuid;

use crate::graph::{GraphNode, hits, layout, node_radius};
use crate::workspace::Workbench;

const NODE_LIMIT: usize = 200;

/// Screen distance a pressed node must move before release counts as a drag
/// worth pinning; below it the press stays a click.
/// / 被按住的节点位移超过该屏幕距离才算拖动落图钉，否则视为单击。
const DRAG_PIN_SLOP: f64 = 4.0;

fn now_seconds() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

fn short_kind(kind: EntityKind) -> &'static str {
    kind.label().split(" / ").next().unwrap_or("")
}

impl Workbench {
    /// Loads relation types, the person list used by pickers, and the rows for
    /// the current filter. / 加载关系类型、选择器用的人物列表与当前筛选的行。
    pub fn reload_relations(&mut self, cx: &mut Context<Self>) {
        self.relation_types = self.project.store.relation_types().unwrap_or_default();
        self.relation_entities = self.project.store.entities(None).unwrap_or_default();
        let rows = match self.project.store.relations() {
            Ok(rows) => rows,
            Err(error) => {
                self.status_message = format!("读取关系失败 / Load relations failed: {error}");
                cx.notify();
                return;
            }
        };
        let type_filter = self.relation_type_filter.clone();
        self.relations = rows
            .into_iter()
            .filter(|row| {
                type_filter
                    .as_ref()
                    .is_none_or(|filter| row.type_id == *filter)
            })
            .filter(|row| {
                let query = self.relation_search_value.trim().to_lowercase();
                if query.is_empty() {
                    return true;
                }
                let from = self
                    .entity_name(&row.from_entity_id)
                    .unwrap_or_default()
                    .to_lowercase();
                let to = self
                    .entity_name(&row.to_entity_id)
                    .unwrap_or_default()
                    .to_lowercase();
                from.contains(&query)
                    || to.contains(&query)
                    || row.note.to_lowercase().contains(&query)
            })
            .collect();
        if self
            .relation_focus
            .as_ref()
            .is_some_and(|id| self.entity_name(id).is_none())
        {
            self.relation_focus = None;
        }
        if self.relation_focus.is_none() {
            self.relation_focus = self
                .relation_entities
                .iter()
                .find(|row| row.kind == EntityKind::Person)
                .map(|row| row.id.clone())
                .or_else(|| self.relation_entities.first().map(|row| row.id.clone()));
        }
        if let Some(focus) = self.relation_focus.clone() {
            self.reload_relation_graph(&focus, cx);
        }
        cx.notify();
    }

    pub fn entity_name(&self, id: &str) -> Option<String> {
        self.relation_entities
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.name.clone())
            .or_else(|| {
                self.relation_entities
                    .iter()
                    .find(|row| row.id == id)
                    .map(|row| row.name.clone())
            })
    }

    pub fn entity_row(&self, id: &str) -> Option<&EntityRow> {
        self.relation_entities.iter().find(|row| row.id == id)
    }

    /// Recomputes the focused subgraph and its deterministic layout. Pins are
    /// applied on top; the old layout is replaced wholesale, so a stale
    /// revision cannot survive. / 重算聚焦子图与确定性布局，图钉覆盖其上；
    /// 旧布局整体替换，过期版本不会残留。
    pub fn reload_relation_graph(&mut self, focus: &str, cx: &mut Context<Self>) {
        self.relation_focus = Some(focus.to_owned());
        let hop_count = if self.relation_graph_hops == 2 { 2 } else { 1 };
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        if self.relation_graph_visible {
            match self
                .project
                .store
                .relation_graph(focus, hop_count, NODE_LIMIT)
            {
                Ok((rows, relations)) => {
                    let mut seen = HashSet::new();
                    let mut collected = Vec::new();
                    let mut add = |id: String, name: String, ring: u8| {
                        if seen.insert(id.clone()) {
                            collected.push((id, name, ring));
                        }
                    };
                    for row in &rows {
                        let ring = if row.id == focus {
                            0
                        } else if relations.iter().any(|relation| {
                            (relation.from_entity_id == focus && relation.to_entity_id == row.id)
                                || (relation.to_entity_id == focus
                                    && relation.from_entity_id == row.id)
                        }) {
                            1
                        } else {
                            2
                        };
                        add(row.id.clone(), row.name.clone(), ring);
                    }
                    nodes = collected;
                    edges = relations;
                }
                Err(error) => {
                    self.status_message = format!("构建关系图失败 / Build graph failed: {error}");
                }
            }
        }
        let pins: HashMap<String, (f64, f64)> = self
            .graph_pins
            .iter()
            .map(|pin| (pin.entity_id.clone(), (pin.x, pin.y)))
            .collect();
        self.relation_graph_nodes = if self.relation_graph_visible {
            layout(focus, &nodes, &pins)
        } else {
            Vec::new()
        };
        self.relation_graph_edges = edges;
        self.graph_selected = None;
        cx.notify();
    }

    pub fn reload_graph_pins(&mut self) {
        self.graph_pins = self.project.store.graph_pins().unwrap_or_default();
    }

    /// Ends a graph gesture: only a node dragged past the click slop keeps a
    /// pin, a plain click or pan leaves nothing behind.
    /// / 结束关系图手势：只有位移超过点击阈值的节点才落图钉，单击或平移不落。
    fn finish_graph_drag(&mut self, cx: &mut Context<Self>) {
        match self.graph_drag.take() {
            Some(GraphDrag::Node {
                id,
                last_screen,
                origin,
            }) => {
                let dx = last_screen.0 - origin.0;
                let dy = last_screen.1 - origin.1;
                if dx * dx + dy * dy > DRAG_PIN_SLOP * DRAG_PIN_SLOP
                    && let Some(node) = self.relation_graph_nodes.iter().find(|node| node.id == id)
                {
                    let (x, y) = (node.x, node.y);
                    if self
                        .project
                        .store
                        .set_graph_pin(&id, x, y, now_seconds())
                        .is_ok()
                    {
                        self.graph_pins = self.project.store.graph_pins().unwrap_or_default();
                    }
                }
                cx.notify();
            }
            Some(GraphDrag::Pan { .. }) => cx.notify(),
            None => {}
        }
    }

    /// Opens the create-relation dialog. Forward direction is from the focused
    /// entity unless the author picks otherwise. / 打开新建关系对话框；默认从
    /// 聚焦词条出发，可改选两端。
    pub fn open_create_relation_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        if self.relation_entities.len() < 2 {
            self.status_message = "至少需要两个词条才能建立关系 / Need two entities".to_owned();
            cx.notify();
            return;
        }
        let types = self.relation_types.clone();
        let entities = self.relation_entities.clone();
        if types.is_empty() {
            self.status_message = "关系类型缺失 / No relation types".to_owned();
            cx.notify();
            return;
        }
        let state = cx.new(|_| RelationDraft {
            type_id: types[0].id.clone(),
            from_id: self.relation_focus.clone().unwrap_or_default(),
            to_id: String::new(),
            note: String::new(),
            use_selection: false,
        });
        let note_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("备注（可选） / Note"));
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let state = state.clone();
            let note_input = note_input.clone();
            let types = types.clone();
            let entities = entities.clone();
            let entity = entity.clone();
            let footer_state = state.clone();
            let footer_note = note_input.clone();
            let footer_entity = entity.clone();
            dialog
                .title("新建关系 / New relation")
                .w(px(520.))
                .content(move |content, _, cx| {
                    let draft = state.read(cx).clone();
                    let mut type_buttons = div().h_flex().flex_wrap().gap_1();
                    for relation_type in &types {
                        let selected = draft.type_id == relation_type.id;
                        let state = state.clone();
                        let type_id = relation_type.id.clone();
                        type_buttons = type_buttons.child(
                            Button::new(format!("relation-type-{}", relation_type.id))
                                .ghost()
                                .xsmall()
                                .when(selected, |button| button.primary())
                                .label(format!(
                                    "{} / {}",
                                    relation_type.label, relation_type.inverse_label
                                ))
                                .on_click(move |_, _, cx| {
                                    let type_id = type_id.clone();
                                    state.update(cx, |draft, _| draft.type_id = type_id);
                                }),
                        );
                    }
                    let mut from_buttons = div().v_flex().gap_1();
                    for candidate in &entities {
                        let selected = draft.from_id == candidate.id;
                        let state = state.clone();
                        let id = candidate.id.clone();
                        from_buttons = from_buttons.child(
                            Button::new(format!("relation-from-{}", candidate.id))
                                .ghost()
                                .xsmall()
                                .when(selected, |button| button.primary())
                                .label(format!(
                                    "{} · {}",
                                    candidate.name,
                                    short_kind(candidate.kind)
                                ))
                                .on_click(move |_, _, cx| {
                                    let id = id.clone();
                                    state.update(cx, |draft, _| draft.from_id = id);
                                }),
                        );
                    }
                    let mut to_buttons = div().v_flex().gap_1();
                    for candidate in &entities {
                        let selected = draft.to_id == candidate.id;
                        let state = state.clone();
                        let id = candidate.id.clone();
                        to_buttons = to_buttons.child(
                            Button::new(format!("relation-to-{}", candidate.id))
                                .ghost()
                                .xsmall()
                                .when(selected, |button| button.primary())
                                .label(format!(
                                    "{} · {}",
                                    candidate.name,
                                    short_kind(candidate.kind)
                                ))
                                .on_click(move |_, _, cx| {
                                    let id = id.clone();
                                    state.update(cx, |draft, _| draft.to_id = id);
                                }),
                        );
                    }
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child("关系类型 / Type"),
                        )
                        .child(type_buttons)
                        .child(
                            div()
                                .h_flex()
                                .gap_3()
                                .items_start()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .v_flex()
                                        .gap_1()
                                        .child("从 / From")
                                        .child(
                                            div()
                                                .id("relation-from-list")
                                                .max_h(px(180.))
                                                .overflow_y_scroll()
                                                .child(from_buttons),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .v_flex()
                                        .gap_1()
                                        .child("到 / To")
                                        .child(
                                            div()
                                                .id("relation-to-list")
                                                .max_h(px(180.))
                                                .overflow_y_scroll()
                                                .child(to_buttons),
                                        ),
                                ),
                        )
                        .child(div().child("备注 / Note"))
                        .child(Input::new(&note_input))
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("relation-create-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("relation-create-ok")
                                .primary()
                                .label("建立 / Create")
                                .on_click(move |_, window, cx| {
                                    let draft = footer_state.read(cx).clone();
                                    let note = footer_note.read(cx).value().trim().to_owned();
                                    let created = footer_entity.update(cx, |this, cx| {
                                        if draft.from_id.is_empty()
                                            || draft.to_id.is_empty()
                                            || draft.from_id == draft.to_id
                                        {
                                            this.status_message =
                                                "请选择两个不同词条 / Pick two different entities"
                                                    .to_owned();
                                            cx.notify();
                                            return false;
                                        }
                                        let id = Uuid::new_v4().to_string();
                                        match this.project.store.create_relation(
                                            &id,
                                            &draft.type_id,
                                            &draft.from_id,
                                            &draft.to_id,
                                            &note,
                                            None,
                                            "",
                                            now_seconds(),
                                        ) {
                                            Ok(()) => {
                                                this.status_message =
                                                    "关系已建立 / Relation created".to_owned();
                                                this.reload_relations(cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "建立关系失败 / Create failed: {error}"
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

    /// Note-only edit: evidence and endpoints stay unchanged.
    /// / 只改备注，端点与证据不变。
    pub fn open_relation_note_dialog(
        &mut self,
        relation_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(relation) = self
            .relations
            .iter()
            .find(|row| row.id == relation_id)
            .cloned()
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("备注 / Note");
            input.set_value(relation.note.clone(), window, cx);
            input
        });
        let entity = cx.entity();
        let id = relation.id.clone();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let input = input.clone();
            let entity = entity.clone();
            let id = id.clone();
            let footer_input = input.clone();
            let footer_entity = entity.clone();
            let footer_id = id.clone();
            dialog
                .title("关系备注 / Relation note")
                .w(px(460.))
                .child(Input::new(&input))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("relation-note-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("relation-note-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click(move |_, window, cx| {
                                    let note = footer_input.read(cx).value().trim().to_owned();
                                    footer_entity.update(cx, |this, cx| {
                                        match this.project.store.update_relation_note(
                                            &footer_id,
                                            &note,
                                            now_seconds(),
                                        ) {
                                            Ok(_) => this.reload_relations(cx),
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "备注保存失败 / Save note failed: {error}"
                                                );
                                                cx.notify();
                                            }
                                        }
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    /// Picks one prose link of either endpoint as this relation's evidence.
    /// The relation stores the link id and quote; the link keeps owning the
    /// anchor. / 从两端任一词条的正文链接中挑一条作为关系证据；关系只保存
    /// 链接 ID 与引文，锚点仍归链接所有。
    pub fn open_relation_evidence_dialog(
        &mut self,
        relation_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(relation) = self
            .relations
            .iter()
            .find(|row| row.id == relation_id)
            .cloned()
        else {
            return;
        };
        let mut candidates = Vec::new();
        for entity_id in [&relation.from_entity_id, &relation.to_entity_id] {
            if let Ok(hits) = self.project.store.entity_links_for_target(entity_id) {
                candidates.extend(hits);
            }
        }
        candidates.sort_by(|a, b| {
            a.chapter_title
                .cmp(&b.chapter_title)
                .then_with(|| a.range_utf8.start.cmp(&b.range_utf8.start))
        });
        candidates.dedup_by(|a, b| a.id == b.id);
        let entity = cx.entity();
        let id = relation.id.clone();
        let clears_evidence = relation.evidence_link_id.is_some();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let entity = entity.clone();
            let id = id.clone();
            let candidates = candidates.clone();
            dialog
                .title("关系证据 / Relation evidence")
                .w(px(560.))
                .content(move |content, _, cx| {
                    let mut list = content.v_flex().gap_1().text_size(px(12.));
                    // Explanation uses a lower-brightness block, separate from
                    // the clickable evidence rows. / 说明使用较低亮度块，
                    // 与可点击的证据行区分。
                    list = list.child(
                        div()
                            .rounded(px(4.))
                            .bg(cx.theme().muted)
                            .p_2()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "证据引用正文里已有的词条链接；删除章节只解除引用，关系保留 / \
                                 Evidence points at an existing prose link",
                            ),
                    );
                    if candidates.is_empty() {
                        list = list.child(
                            div().child("两端词条还没有正文链接 / No prose links for either side"),
                        );
                    }
                    for hit in &candidates {
                        let entity = entity.clone();
                        let id = id.clone();
                        let link_id = hit.id.clone();
                        let quote = hit.quote.clone();
                        let label = format!(
                            "{} · 「{}」",
                            if hit.chapter_title.is_empty() {
                                "未命名章节"
                            } else {
                                hit.chapter_title.as_str()
                            },
                            hit.quote
                        );
                        list = list.child(
                            Button::new(format!("relation-evidence-{}", hit.id))
                                .outline()
                                .small()
                                .label(label)
                                .on_click(move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        let result = this.project.store.set_relation_evidence(
                                            &id,
                                            Some(&link_id),
                                            &quote,
                                            now_seconds(),
                                        );
                                        match result {
                                            Ok(_) => {
                                                this.reload_relations(cx);
                                                this.status_message =
                                                    "关系证据已更新 / Evidence updated".to_owned();
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "证据更新失败 / Evidence update failed: {error}"
                                                );
                                                cx.notify();
                                            }
                                        }
                                    });
                                    window.close_dialog(cx);
                                }),
                        );
                    }
                    if clears_evidence {
                        let entity = entity.clone();
                        let id = id.clone();
                        list = list.child(
                            Button::new("relation-evidence-clear")
                                .danger()
                                .small()
                                .label("清除证据 / Clear evidence")
                                .on_click(move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        let _ = this.project.store.set_relation_evidence(
                                            &id,
                                            None,
                                            "",
                                            now_seconds(),
                                        );
                                        this.reload_relations(cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        );
                    }
                    list
                })
                .footer(
                    div().h_flex().justify_end().child(
                        Button::new("relation-evidence-cancel")
                            .label("关闭 / Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    pub fn confirm_delete_relation(
        &mut self,
        relation_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(relation) = self
            .relations
            .iter()
            .find(|row| row.id == relation_id)
            .cloned()
        else {
            return;
        };
        let entity = cx.entity();
        let id = relation.id.clone();
        let label = format!(
            "{} → {}",
            self.entity_name(&relation.from_entity_id)
                .unwrap_or_default(),
            self.entity_name(&relation.to_entity_id).unwrap_or_default()
        );
        window.open_alert_dialog(cx, move |alert, _window, _cx| {
            let entity = entity.clone();
            let id = id.clone();
            let label = label.clone();
            alert
                .title("删除关系 / Delete relation")
                .content(move |content, _, _| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(label.clone()),
                        )
                        .child(div().child(
                            "只移除这条关系；正文、批注与词条本身都不受影响 / \
                             Only this relation is removed; prose, notes and entities stay",
                        ))
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("relation-delete-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("relation-delete-ok")
                                .danger()
                                .label("删除 / Delete")
                                .on_click(move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        match this.project.store.delete_relation(&id) {
                                            Ok(_) => {
                                                this.reload_relations(cx);
                                                this.status_message =
                                                    "关系已删除 / Relation deleted".to_owned();
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "删除关系失败 / Delete failed: {error}"
                                                );
                                                cx.notify();
                                            }
                                        }
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    pub fn render_relations_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut type_list = div().v_flex().gap_1().px_2();
        for relation_type in &self.relation_types {
            let selected = self.relation_type_filter.as_deref() == Some(relation_type.id.as_str());
            let id = relation_type.id.clone();
            type_list = type_list.child(
                div()
                    .id(format!("relation-filter-{}", relation_type.id))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .when(selected, |row| row.bg(theme.list_active))
                    .hover(|style| style.bg(theme.list_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.relation_type_filter =
                            if this.relation_type_filter.as_deref() == Some(id.as_str()) {
                                None
                            } else {
                                Some(id.clone())
                            };
                        this.reload_relations(cx);
                    }))
                    .child(relation_type.label.clone())
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(if relation_type.symmetric {
                                "对称"
                            } else {
                                "有向"
                            }),
                    ),
            );
        }
        let focus_entity = self
            .relation_focus
            .clone()
            .and_then(|id| self.entity_row(&id).cloned());
        let focus_label = focus_entity
            .as_ref()
            .map(|row| format!("{} · {}", row.name, short_kind(row.kind)))
            .unwrap_or_else(|| "未选择 / None".to_owned());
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
                            .child("关系 / Relations"),
                    )
                    .child(Input::new(&self.relation_search))
                    .child(
                        Button::new("relation-new")
                            .primary()
                            .small()
                            .w_full()
                            .label("新建关系 / New relation")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_create_relation_dialog(window, cx)
                            })),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child("图焦点 / Graph focus"),
                            )
                            .child(div().text_size(px(12.)).child(focus_label).truncate()),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("类型筛选 / Filter"),
            )
            .child(type_list)
            .child(div().flex_1())
            .child(
                div()
                    .p_3()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("关系只描述结构；正文证据在表格中以引文显示。"),
            )
            .into_any_element()
    }

    pub fn render_relations_detail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.reload_graph_pins();
        let theme = cx.theme().clone();
        let mut rows = div().v_flex().gap_1().p_3();
        if self.relations.is_empty() {
            rows = rows.child(
                div()
                    .py_4()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child("还没有关系 / No relations yet"),
            );
        }
        for relation in &self.relations {
            let id = relation.id.clone();
            let from_name = self
                .entity_name(&relation.from_entity_id)
                .unwrap_or_else(|| "?".to_owned());
            let to_name = self
                .entity_name(&relation.to_entity_id)
                .unwrap_or_else(|| "?".to_owned());
            let focus_here = self.relation_focus.as_deref()
                == Some(relation.from_entity_id.as_str())
                || self.relation_focus.as_deref() == Some(relation.to_entity_id.as_str());
            let note_id = id.clone();
            let delete_id = id.clone();
            let focus_from = relation.from_entity_id.clone();
            let evidence = if relation.evidence_quote.is_empty() {
                String::new()
            } else {
                format!("「{}」", relation.evidence_quote)
            };
            rows = rows.child(
                div()
                    .id(format!("relation-row-{id}"))
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .rounded(px(4.))
                    .border_b_1()
                    .border_color(theme.border)
                    .when(focus_here, |row| row.bg(theme.list_hover))
                    .child(
                        div()
                            .w(px(84.))
                            .flex_none()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} / {}",
                                relation.type_label, relation.inverse_label
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .v_flex()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .child(format!("{from_name} → {to_name}")),
                            )
                            .when(!relation.note.is_empty(), |block| {
                                block.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme.muted_foreground)
                                        .child(relation.note.clone()),
                                )
                            })
                            .when(!evidence.is_empty(), |block| {
                                block.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme.muted_foreground)
                                        .child(evidence.clone()),
                                )
                            }),
                    )
                    .child(
                        Button::new(format!("relation-focus-{id}"))
                            .ghost()
                            .xsmall()
                            .label("聚焦")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reload_relation_graph(&focus_from, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("relation-evidence-{id}"))
                            .ghost()
                            .xsmall()
                            .label("证据")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| {
                                    this.open_relation_evidence_dialog(&id, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("relation-note-{id}"))
                            .ghost()
                            .xsmall()
                            .label("备注")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_relation_note_dialog(&note_id, window, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("relation-delete-{id}"))
                            .ghost()
                            .xsmall()
                            .label("删除")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_delete_relation(&delete_id, window, cx);
                            })),
                    ),
            );
        }
        let mut focus_buttons = div().h_flex().flex_wrap().gap_1();
        let mut people: Vec<EntityRow> = self
            .relation_entities
            .iter()
            .filter(|row| row.kind == EntityKind::Person)
            .cloned()
            .collect();
        people.truncate(24);
        for person in people {
            let id = person.id.clone();
            let selected = self.relation_focus.as_deref() == Some(person.id.as_str());
            focus_buttons = focus_buttons.child(
                Button::new(format!("relation-focus-person-{}", person.id))
                    .ghost()
                    .xsmall()
                    .when(selected, |button| button.primary())
                    .label(person.name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reload_relation_graph(&id, cx);
                    })),
            );
        }
        let graph_toggle_label = if self.relation_graph_visible {
            "收起关系图"
        } else {
            "显示关系图"
        };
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
                    .px_4()
                    .py_2()
                    .h(px(48.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("关系表与关系图 / Relations"),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new("consistency-check")
                                    .ghost()
                                    .xsmall()
                                    .label("一致性检查")
                                    .tooltip(
                                        "只检查结构化数据；自由文本不推断 / Structured checks only",
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_consistency_dialog(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("relation-graph-toggle")
                                    .ghost()
                                    .xsmall()
                                    .label(graph_toggle_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.relation_graph_visible = !this.relation_graph_visible;
                                        if let Some(focus) = this.relation_focus.clone() {
                                            this.reload_relation_graph(&focus, cx);
                                        } else {
                                            this.reload_relations(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("relation-graph-reset-camera")
                                    .ghost()
                                    .xsmall()
                                    .label("重置视图")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.relation_camera.reset();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .flex_none()
                    .gap_1()
                    .p_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child("聚焦人物 / Focus"),
                            )
                            .child(focus_buttons),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child("范围 / Hops"),
                            )
                            .child(
                                Button::new("relation-hops-1")
                                    .ghost()
                                    .xsmall()
                                    .when(self.relation_graph_hops == 1, |button| button.primary())
                                    .label("一跳")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.relation_graph_hops = 1;
                                        if let Some(focus) = this.relation_focus.clone() {
                                            this.reload_relation_graph(&focus, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("relation-hops-2")
                                    .ghost()
                                    .xsmall()
                                    .when(self.relation_graph_hops == 2, |button| button.primary())
                                    .label("两跳")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.relation_graph_hops = 2;
                                        if let Some(focus) = this.relation_focus.clone() {
                                            this.reload_relation_graph(&focus, cx);
                                        }
                                    })),
                            )
                            // Hidden while the graph is collapsed: the skipped
                            // store query would otherwise read as an empty
                            // project.
                            // / 收起关系图时隐藏：查询被跳过，否则会误读为空项目。
                            .when(self.relation_graph_visible, |row| {
                                row.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(theme.muted_foreground)
                                        .child(format!(
                                            "{} 节点 · {} 关系",
                                            self.relation_graph_nodes.len(),
                                            self.relation_graph_edges.len()
                                        )),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.relation_graph_visible, |view| {
                        view.child(self.render_relation_graph(window, cx))
                    })
                    .child(
                        div()
                            .id("relation-table-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(rows),
                    ),
            )
            .into_any_element()
    }

    /// Canvas graph: one transform for paint and hit testing, arrows for
    /// directed edges, a single line for symmetric ones. Dragging empty space
    /// pans; dragging a node moves it and pins it on release, while a plain
    /// click only selects.
    /// / 画布关系图：绘制与命中共享同一变换；有向边画箭头，对称边只画一条线。
    /// 拖空白平移；拖节点移动并在松手时落图钉，单击只选中。
    fn render_relation_graph(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let nodes = self.relation_graph_nodes.clone();
        let edges = self.relation_graph_edges.clone();
        let node_lookup: HashMap<String, GraphNode> = nodes
            .iter()
            .map(|node| (node.id.clone(), node.clone()))
            .collect();
        let camera = self.relation_camera;
        let focus_id = self.relation_focus.clone();
        let selected = self.graph_selected.clone();
        let pinned = selected
            .as_ref()
            .is_some_and(|id| self.graph_pins.iter().any(|pin| pin.entity_id == *id));
        let entity_names: HashMap<String, String> = nodes
            .iter()
            .map(|node| (node.id.clone(), node.name.clone()))
            .collect();
        let border = theme.border;
        let surface = theme.background;
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let accent = theme.primary;
        let line_color: Hsla = border;
        let directed_color: Hsla = accent.opacity(0.65);
        // The canvas center is the world origin; hit testing needs the same
        // offset, so prepaint records it for the pointer handlers.
        // / 画布中心即世界原点；命中也需同一偏移，故预绘制记录给指针回调。
        let center = std::rc::Rc::new(std::cell::Cell::new((0.0f64, 0.0f64)));
        let paint_center = center.clone();
        let paint_nodes = nodes.clone();
        let paint_edges = edges.clone();
        let paint_lookup = node_lookup.clone();
        let paint_focus = focus_id.clone();
        let paint_selected = selected.clone();
        let graph = div()
            .id("relation-graph")
            .relative()
            .flex_none()
            .w_full()
            .h(px(300.))
            .border_b_1()
            .border_color(border)
            .bg(surface)
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| {
                        let origin_x: f32 = bounds.origin.x.into();
                        let origin_y: f32 = bounds.origin.y.into();
                        let width: f32 = bounds.size.width.into();
                        let height: f32 = bounds.size.height.into();
                        paint_center.set((
                            origin_x as f64 + width as f64 / 2.0,
                            origin_y as f64 + height as f64 / 2.0,
                        ));
                        bounds
                    },
                    move |bounds, _, window, cx| {
                        let origin_x: f32 = bounds.origin.x.into();
                        let origin_y: f32 = bounds.origin.y.into();
                        let width: f32 = bounds.size.width.into();
                        let height: f32 = bounds.size.height.into();
                        let origin_x = origin_x as f64 + width as f64 / 2.0;
                        let origin_y = origin_y as f64 + height as f64 / 2.0;
                        let to_screen = |x: f64, y: f64| -> (f64, f64) {
                            (
                                origin_x + camera.pan_x + x * camera.zoom,
                                origin_y + camera.pan_y + y * camera.zoom,
                            )
                        };
                        for edge in &paint_edges {
                            let (Some(from), Some(to)) = (
                                paint_lookup.get(&edge.from_entity_id),
                                paint_lookup.get(&edge.to_entity_id),
                            ) else {
                                continue;
                            };
                            let (x1, y1) = to_screen(from.x, from.y);
                            let (x2, y2) = to_screen(to.x, to.y);
                            let mut path = PathBuilder::stroke(px(1.5));
                            path.move_to(point(px(x1 as f32), px(y1 as f32)));
                            path.line_to(point(px(x2 as f32), px(y2 as f32)));
                            if let Ok(path) = path.build() {
                                window.paint_path(
                                    path,
                                    if edge.symmetric {
                                        line_color
                                    } else {
                                        directed_color
                                    },
                                );
                            }
                            if !edge.symmetric {
                                // Arrow head at the target, shrunk to the node edge.
                                // / 箭头落在目标节点边缘。
                                let radius = node_radius(to.ring, camera.zoom) as f32;
                                let dx = (x2 - x1) as f32;
                                let dy = (y2 - y1) as f32;
                                let length = (dx * dx + dy * dy).sqrt().max(0.001);
                                let ux = dx / length;
                                let uy = dy / length;
                                let tip_x = x2 as f32 - ux * radius;
                                let tip_y = y2 as f32 - uy * radius;
                                let base_x = tip_x - ux * 9.0;
                                let base_y = tip_y - uy * 9.0;
                                let nx = -uy * 4.5;
                                let ny = ux * 4.5;
                                let mut head = PathBuilder::fill();
                                head.move_to(point(px(tip_x), px(tip_y)));
                                head.line_to(point(px(base_x + nx), px(base_y + ny)));
                                head.line_to(point(px(base_x - nx), px(base_y - ny)));
                                head.close();
                                if let Ok(path) = head.build() {
                                    window.paint_path(path, directed_color);
                                }
                            }
                        }
                        let family = cx.theme().font_family.clone();
                        for node in &paint_nodes {
                            let (x, y) = to_screen(node.x, node.y);
                            let radius = node_radius(node.ring, camera.zoom) as f32;
                            let is_focus = paint_focus.as_deref() == Some(node.id.as_str());
                            let is_selected = paint_selected.as_deref() == Some(node.id.as_str());
                            let background = if is_focus {
                                accent
                            } else if is_selected {
                                accent.opacity(0.28)
                            } else if node.ring == 1 {
                                surface
                            } else {
                                surface.opacity(0.6)
                            };
                            let quad_bounds = Bounds {
                                origin: point(px(x as f32 - radius), px(y as f32 - radius)),
                                size: size(px(radius * 2.0), px(radius * 2.0)),
                            };
                            window.paint_quad(
                                fill(quad_bounds, background)
                                    .corner_radii(px(radius))
                                    .border_widths(px(if is_focus || is_selected {
                                        2.0
                                    } else {
                                        1.0
                                    }))
                                    .border_color(if is_focus || is_selected {
                                        accent
                                    } else {
                                        border
                                    }),
                            );
                            let text_color = if is_focus { surface } else { foreground };
                            let font = gpui_kit::Font {
                                family: family.clone(),
                                ..Default::default()
                            };
                            let label = SharedString::from(node.name.clone());
                            let shaped = window.text_system().shape_line(
                                label.clone(),
                                px(11.0 * camera.zoom.clamp(0.75, 1.4) as f32),
                                &[TextRun {
                                    len: label.len(),
                                    font,
                                    color: text_color,
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                }],
                                None,
                            );
                            let text_origin = point(
                                px(x as f32 - f32::from(shaped.width) / 2.0),
                                px(y as f32 + 4.0 * camera.zoom as f32),
                            );
                            let _ = shaped.paint(
                                text_origin,
                                px(12.0),
                                gpui_kit::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .size_full(),
            )
            // Cursor-centered zoom: the wheel delta scales around the pointer.
            // / 光标中心缩放：滚轮增量围绕指针缩放。
            .on_scroll(cx.listener({
                let center = center.clone();
                move |this, event: &gpui_kit::ScrollEvent, _, cx| {
                    let delta = match event.delta {
                        gpui_kit::ScrollDelta::Pixels(delta) => delta.y.into(),
                        gpui_kit::ScrollDelta::Lines(delta) => delta.y as f64 * 24.0,
                    };
                    let factor = if delta > 0.0 { 1.12 } else { 1.0 / 1.12 };
                    let (center_x, center_y) = center.get();
                    let pointer_x: f32 = event.position.x.into();
                    let pointer_y: f32 = event.position.y.into();
                    let local_x = pointer_x as f64 - center_x;
                    let local_y = pointer_y as f64 - center_y;
                    this.relation_camera.zoom_at(local_x, local_y, factor);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let center = center.clone();
                    move |this, event: &gpui_kit::MouseDownEvent, _, cx| {
                        let (center_x, center_y) = center.get();
                        let pointer_x: f32 = event.position.x.into();
                        let pointer_y: f32 = event.position.y.into();
                        let local_x = pointer_x as f64 - center_x;
                        let local_y = pointer_y as f64 - center_y;
                        let mut hit_node = None;
                        for node in &this.relation_graph_nodes {
                            if hits(node, &this.relation_camera, local_x, local_y) {
                                hit_node = Some(node.id.clone());
                                break;
                            }
                        }
                        if let Some(id) = hit_node {
                            this.graph_selected = Some(id.clone());
                            this.graph_drag = Some(GraphDrag::Node {
                                id,
                                last_screen: (local_x, local_y),
                                origin: (local_x, local_y),
                            });
                        } else {
                            this.graph_selected = None;
                            this.graph_drag = Some(GraphDrag::Pan {
                                last_screen: (local_x, local_y),
                            });
                        }
                        cx.notify();
                    }
                }),
            )
            // A gpui drag session keeps move events flowing to the listener
            // below even when the pointer leaves the canvas bounds.
            // / gpui 拖拽会话保证指针出画布边界后移动事件仍送达下方监听。
            .on_drag(GraphDragSession, |_, _, _, cx| cx.new(|_| GraphDragSession))
            .on_drag_move(cx.listener({
                let center = center.clone();
                move |this, drag: &gpui_kit::DragMoveEvent<GraphDragSession>, _, cx| {
                    let event = &drag.event;
                    if event.pressed_button != Some(MouseButton::Left) {
                        return;
                    }
                    let (center_x, center_y) = center.get();
                    let pointer_x: f32 = event.position.x.into();
                    let pointer_y: f32 = event.position.y.into();
                    let local_x = pointer_x as f64 - center_x;
                    let local_y = pointer_y as f64 - center_y;
                    match this.graph_drag.clone() {
                        Some(GraphDrag::Pan { last_screen }) => {
                            this.relation_camera
                                .pan_by(local_x - last_screen.0, local_y - last_screen.1);
                            this.graph_drag = Some(GraphDrag::Pan {
                                last_screen: (local_x, local_y),
                            });
                            cx.notify();
                        }
                        Some(GraphDrag::Node {
                            id,
                            last_screen,
                            origin,
                        }) => {
                            // Move in world units so the node tracks the pointer
                            // at every zoom level. / 以世界单位移动，任意缩放下跟手。
                            let dx = (local_x - last_screen.0) / this.relation_camera.zoom;
                            let dy = (local_y - last_screen.1) / this.relation_camera.zoom;
                            if let Some(node) = this
                                .relation_graph_nodes
                                .iter_mut()
                                .find(|node| node.id == id)
                            {
                                node.x += dx;
                                node.y += dy;
                            }
                            this.graph_drag = Some(GraphDrag::Node {
                                id,
                                last_screen: (local_x, local_y),
                                origin,
                            });
                            cx.notify();
                        }
                        None => {}
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_graph_drag(cx)),
            )
            // Releases outside the canvas must still end the gesture: this
            // capture listener ignores hover, so the pin and drag state land.
            // / 画布外松手也要结束手势：捕获监听不受悬停门控，图钉与拖拽状态得以落定。
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_graph_drag(cx)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .bottom(px(8.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child("滚轮缩放 · 拖空白平移 · 拖节点图钉 · 点击选中"),
            )
            .when_some(selected.clone(), |graph, id| {
                let name = entity_names.get(&id).cloned().unwrap_or_default();
                graph.child(
                    div()
                        .absolute()
                        .right(px(8.))
                        .top(px(8.))
                        .h_flex()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(border)
                        .bg(surface)
                        .text_size(px(11.))
                        .child(name)
                        .child(
                            Button::new("relation-graph-open")
                                .ghost()
                                .xsmall()
                                .label("设为焦点")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.reload_relation_graph(&id, cx);
                                    }
                                })),
                        )
                        .when(pinned, |overlay| {
                            overlay.child(
                                Button::new("relation-graph-unpin")
                                    .ghost()
                                    .xsmall()
                                    .label("取消图钉")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.project.store.clear_graph_pin(&id).is_ok() {
                                            this.reload_graph_pins();
                                            let focus = this.relation_focus.clone();
                                            if let Some(focus) = focus {
                                                this.reload_relation_graph(&focus, cx);
                                            }
                                            this.graph_selected = Some(id.clone());
                                        }
                                    })),
                            )
                        }),
                )
            });
        graph.into_any_element()
    }
}

/// Pointer gesture in the graph: pan the camera or move one node. A node
/// drag remembers the press position so release can tell click from drag.
/// / 关系图指针手势：平移相机或移动单个节点。节点拖动记录按压位置，松手时
/// 借此区分单击与拖动。
#[derive(Clone, Debug, PartialEq)]
pub enum GraphDrag {
    Pan {
        last_screen: (f64, f64),
    },
    Node {
        id: String,
        last_screen: (f64, f64),
        origin: (f64, f64),
    },
}

/// Value that opens the graph's gpui drag session so move events keep
/// reaching `on_drag_move` outside the canvas; it renders nothing, so no
/// ghost follows the pointer.
/// / 开启关系图 gpui 拖拽会话的值，使指针出画布后移动事件仍送达
/// `on_drag_move`；它不渲染内容，指针后没有跟随虚影。
#[derive(Clone)]
struct GraphDragSession;

impl Render for GraphDragSession {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Per-dialog draft state; the content closure reruns, so the selections must
/// live outside it. / 对话框草稿状态；内容闭包会重跑，选择必须保存在外部实体。
#[derive(Clone)]
pub struct RelationDraft {
    pub type_id: String,
    pub from_id: String,
    pub to_id: String,
    pub note: String,
    pub use_selection: bool,
}

impl Workbench {
    /// Deterministic consistency report: structured findings with their source
    /// rows, plus an explicit list of checks that stay unknown.
    /// / 确定性一致性报告：带来源行的结构化结果，以及明确列出仍然未知的检查。
    pub fn open_consistency_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let report = match self.project.store.consistency_report() {
            Ok(report) => report,
            Err(error) => {
                self.status_message = format!("检查失败 / Check failed: {error}");
                cx.notify();
                return;
            }
        };
        let relation_count = self.project.store.relation_count().unwrap_or(0);
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let entity = entity.clone();
            let report = report.clone();
            dialog
                .title("一致性检查 / Consistency check")
                .w(px(620.))
                .content(move |content, _, cx| {
                    let theme = cx.theme().clone();
                    let mut list = content.v_flex().gap_1().text_size(px(12.));
                    list = list.child(
                        div()
                            .rounded(px(4.))
                            .bg(theme.muted)
                            .p_2()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "覆盖 {} 条活动关系；只报告结构化数据能证明的问题 / \
                                 Covers {relation_count} active relations",
                                relation_count
                            )),
                    );
                    if report.issues.is_empty() {
                        list = list.child(
                            div()
                                .py_2()
                                .text_color(theme.success)
                                .child("没有发现问题 / No findings"),
                        );
                    }
                    for issue in &report.issues {
                        let color = if issue.severity == lorea_store::IssueSeverity::Error {
                            theme.danger
                        } else {
                            theme.warning
                        };
                        list = list.child(
                            div()
                                .v_flex()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(theme.border)
                                .child(div().text_size(px(10.)).text_color(color).child(issue.code))
                                .child(div().text_size(px(12.)).child(issue.message.clone())),
                        );
                    }
                    if !report.unknown.is_empty() {
                        let mut unknown = div().v_flex().gap_1();
                        unknown = unknown.child(
                            div()
                                .text_size(px(10.))
                                .text_color(theme.muted_foreground)
                                .child("无法确定（明确未知） / Unknown"),
                        );
                        for item in &report.unknown {
                            unknown = unknown.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child((*item).to_owned()),
                            );
                        }
                        list = list.child(unknown);
                    }
                    let _ = &entity;
                    list
                })
                .footer(
                    div().h_flex().justify_end().child(
                        Button::new("consistency-close")
                            .label("关闭 / Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }
}
