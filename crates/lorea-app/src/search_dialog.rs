//! Global literal search dialog: prose, annotations and lore in one quiet
//! panel. Results open the chapter at the matched range or switch to the lore
//! detail; no modal interrupts writing unless the author opens search.
//! / 全书字面搜索对话框：正文、批注与设定集中呈现；结果跳转到章节命中范围或
//! 设定详情。只有作者主动打开搜索，写作中不弹窗。

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px,
};
use lorea_store::{SearchFilter, SearchHit, SearchOutcome, SearchScope};

use crate::workspace::Workbench;

struct SearchDialogState {
    filter: SearchFilter,
    query: Entity<InputState>,
    outcome: SearchOutcome,
    searched: bool,
    workbench: WeakEntity<Workbench>,
}

/// Opens the project-wide search dialog. / 打开全书搜索对话框。
pub fn open_search_dialog(
    _workbench: &mut Workbench,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    // One dialog at a time: Ctrl+Shift+F bypasses the modal backdrop, so a
    // second press would stack a second search panel.
    // / 同时只保留一个对话框：Ctrl+Shift+F 会绕过模态遮挡，弹窗开着时再按
    // 会叠开第二层搜索面板。
    if window.has_active_dialog(cx) {
        return;
    }
    let query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索文字 / Search text"));
    let workbench = cx.weak_entity();
    let state = cx.new(|_| SearchDialogState {
        filter: SearchFilter::all(),
        query,
        outcome: SearchOutcome::default(),
        searched: false,
        workbench: workbench.clone(),
    });
    let state_holder = state.clone();
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let state = state_holder.clone();
        let workbench = workbench.clone();
        dialog
            .title("搜索 / Search")
            .w(px(640.))
            .content(move |content, _, cx| {
                let options = state.read(cx);
                let filter = options.filter;
                let query_input = options.query.clone();
                let outcome = options.outcome.clone();
                let searched = options.searched;
                // Scope is two independent choices: where (active chapter vs
                // whole project) and what (prose / notes / lore / materials).
                // / 范围由两个独立选择组成：何处（当前章/全书）与何物
                // （正文/批注/设定/素材）。
                let mut scope_row = div().h_flex().flex_wrap().items_center().gap_1();
                scope_row = scope_row.child(
                    div()
                        .w(px(40.))
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child("范围"),
                );
                for (current_only, label) in [(false, "全书"), (true, "当前章节")] {
                    let selected = filter.current_chapter_only == current_only;
                    let state = state.clone();
                    scope_row = scope_row.child(
                        Button::new(format!("search-place-{label}"))
                            .ghost()
                            .xsmall()
                            .when(selected, |button| button.primary())
                            .label(label)
                            .on_click(move |_, _, cx| {
                                state.update(cx, |options, cx| {
                                    options.filter.current_chapter_only = current_only;
                                    cx.notify();
                                });
                            }),
                    );
                }
                let mut kind_row = div().h_flex().flex_wrap().items_center().gap_1().child(
                    div()
                        .w(px(40.))
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child("内容"),
                );
                for (kind, label) in [
                    ("prose", "正文"),
                    ("annotations", "批注"),
                    ("lore", "设定"),
                    ("materials", "素材"),
                ] {
                    let selected = match kind {
                        "prose" => filter.prose,
                        "annotations" => filter.annotations,
                        "lore" => filter.lore,
                        _ => filter.materials,
                    };
                    let state = state.clone();
                    kind_row = kind_row.child(
                        Button::new(format!("search-kind-{kind}"))
                            .ghost()
                            .xsmall()
                            .when(selected, |button| button.primary())
                            .label(label)
                            .on_click(move |_, _, cx| {
                                state.update(cx, |options, cx| {
                                    match kind {
                                        "prose" => options.filter.prose = !options.filter.prose,
                                        "annotations" => {
                                            options.filter.annotations = !options.filter.annotations
                                        }
                                        "lore" => options.filter.lore = !options.filter.lore,
                                        _ => options.filter.materials = !options.filter.materials,
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                {
                    let state = state.clone();
                    kind_row = kind_row.child(
                        Button::new("search-kind-all")
                            .ghost()
                            .xsmall()
                            .label("全选")
                            .on_click(move |_, _, cx| {
                                state.update(cx, |options, cx| {
                                    options.filter.prose = true;
                                    options.filter.annotations = true;
                                    options.filter.lore = true;
                                    options.filter.materials = true;
                                    cx.notify();
                                });
                            }),
                    );
                }
                let mut list = div()
                    .id("search-results")
                    .v_flex()
                    .flex_1()
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .gap_1();
                if outcome.hits.is_empty() {
                    list = list.child(
                        div()
                            .py_3()
                            .text_size(px(12.))
                            .text_color(cx.theme().muted_foreground)
                            .child(if searched {
                                "没有匹配结果 / No matches"
                            } else {
                                "输入文字后点击“搜索” / Type text, then Search"
                            }),
                    );
                }
                // The store returns hits grouped by kind in the section order
                // below; only nonempty sections render, each with a "total vs
                // shown" note when truncated. / 存储层按下列分节顺序按类型分组
                // 返回命中；仅渲染非空节，被截断的节附“共/显示前”提示。
                let totals = outcome.totals;
                let totals_sum = totals.prose + totals.annotations + totals.lore + totals.materials;
                let mut rendered = 0;
                for (label, kinds, total) in [
                    ("正文 / Prose", &["Prose"] as &[&str], totals.prose),
                    (
                        "批注 / Annotations",
                        &["Annotation"] as &[&str],
                        totals.annotations,
                    ),
                    ("设定 / Lore", &["Lore"] as &[&str], totals.lore),
                    (
                        "素材 / Materials",
                        &["Source", "Excerpt"] as &[&str],
                        totals.materials,
                    ),
                ] {
                    let shown: Vec<SearchHit> = outcome
                        .hits
                        .iter()
                        .filter(|hit| kinds.contains(&hit.kind.as_str()))
                        .cloned()
                        .collect();
                    let shown_count = shown.len();
                    if shown_count == 0 {
                        continue;
                    }
                    list = list.child(
                        div()
                            .pt_1()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(label.to_owned()),
                    );
                    for hit in &shown {
                        let hit = hit.clone();
                        let kind = match hit.kind.as_str() {
                            "Prose" => "正文",
                            "Annotation" => "批注",
                            "Lore" => "设定",
                            "Source" => "来源",
                            "Excerpt" => "摘录",
                            other => other,
                        };
                        let index = rendered;
                        rendered += 1;
                        let workbench = workbench.clone();
                        list = list.child(
                            Button::new(format!("search-hit-{index}"))
                                .ghost()
                                .small()
                                .label(format!("{kind} · {} — {}", hit.title, hit.subtitle))
                                .on_click(move |_, window, cx| {
                                    let _ = workbench.update(cx, |this, cx| {
                                        this.open_search_hit(&hit, window, cx)
                                    });
                                    window.close_dialog(cx);
                                }),
                        );
                    }
                    if total > shown_count as u64 {
                        list = list.child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "共 {total} 处 · 显示前 {shown_count} 处 / \
                                     {total} total · showing first {shown_count}"
                                )),
                        );
                    }
                }
                if totals_sum > outcome.hits.len() as u64 {
                    list = list.child(
                        div()
                            .pt_1()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child("结果已截断，可缩小范围 / Results truncated; narrow the query"),
                    );
                }
                let state_search = state.clone();
                let query_input_search = query_input.clone();
                content
                    .v_flex()
                    .gap_2()
                    .text_size(px(13.))
                    .child(scope_row)
                    .child(kind_row)
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(Input::new(&query_input))
                            .child(
                                Button::new("search-run")
                                    .primary()
                                    .small()
                                    .label("搜索 / Search")
                                    .on_click(move |_, _, cx| {
                                        let query =
                                            query_input_search.read(cx).value().trim().to_owned();
                                        let options = state_search.read(cx);
                                        let filter = options.filter;
                                        let workbench = options.workbench.clone();
                                        let outcome = workbench
                                            .upgrade()
                                            .map(|workbench| {
                                                workbench.update(cx, |this, _| {
                                                    this.search_project_filtered(&query, filter)
                                                })
                                            })
                                            .unwrap_or_default();
                                        state_search.update(cx, |options, cx| {
                                            options.outcome = outcome;
                                            options.searched = true;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                    .child(list)
            })
            .footer(
                div().h_flex().justify_end().child(
                    Button::new("search-close")
                        .label("关闭 / Close")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}

impl Workbench {
    /// Runs the store's literal search for the active project.
    /// / 在当前项目执行存储层字面搜索。
    pub fn search_project(&mut self, query: &str, scope: SearchScope) -> Vec<SearchHit> {
        self.search_project_filtered(query, scope.to_filter()).hits
    }

    /// Literal search with the panel's custom content/place filter, returning
    /// hits plus per-kind totals. / 按面板的自定义内容/位置筛选执行字面搜索，
    /// 返回命中与每类总数。
    pub fn search_project_filtered(&mut self, query: &str, filter: SearchFilter) -> SearchOutcome {
        if query.is_empty() {
            return SearchOutcome::default();
        }
        let current = self
            .active_adapter()
            .map(|adapter| adapter.document_id.clone());
        match self
            .project
            .store
            .search_literal_outcome(query, filter, current.as_deref(), 100)
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.status_message = format!("搜索失败 / Search failed: {error}");
                SearchOutcome::default()
            }
        }
    }

    /// Opens a search result: lore detail, or the chapter at the matched range.
    /// / 打开搜索结果：设定详情，或章节的命中范围。
    pub fn open_search_hit(
        &mut self,
        hit: &SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if hit.kind == "Excerpt" {
            self.workspace = crate::workspace::WorkspaceKind::Materials;
            self.reload_materials(cx);
            if let Some(excerpt_id) = hit.excerpt_id.clone() {
                self.select_excerpt(&excerpt_id, cx);
            }
            return;
        }
        if hit.kind == "Source" {
            self.workspace = crate::workspace::WorkspaceKind::Materials;
            self.reload_materials(cx);
            if let Some(source_id) = hit.source_id.clone() {
                self.select_materials_source(&source_id, cx);
            }
            return;
        }
        if hit.kind == "Lore" {
            self.workspace = crate::workspace::WorkspaceKind::Lore;
            self.reload_lore(cx);
            if let Some(entity_id) = hit.entity_id.clone() {
                self.select_lore_entity(&entity_id, window, cx);
            }
            return;
        }
        let Some(document_id) = hit.document_id.clone() else {
            return;
        };
        let Some(chapter) = self
            .chapters
            .iter()
            .find(|row| row.document_id == document_id && row.deleted_at.is_none())
            .cloned()
        else {
            self.status_message =
                "命中章节不存在或在回收站中 / Hit chapter is unavailable".to_owned();
            cx.notify();
            return;
        };
        self.workspace = crate::workspace::WorkspaceKind::Writing;
        if hit.kind == "Annotation" {
            self.drawer_open = true;
            self.drawer_tab = crate::workspace::DrawerTab::Annotations;
        }
        if let Some(range) = hit.range_utf8.clone() {
            self.pending_link_nav = Some((document_id, range));
        }
        let same_document = self
            .active_adapter()
            .is_some_and(|adapter| adapter.document_id == chapter.document_id);
        if same_document {
            if let Some((_, range)) = self.pending_link_nav.take()
                && let Some(adapter) = self.active_adapter()
            {
                adapter.navigate_to_range(range, window, cx);
            }
        } else {
            self.switch_chapter(&chapter.id, window, cx);
        }
        cx.notify();
    }
}
