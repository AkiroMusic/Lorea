//! Timeline workspace: events ordered by story time, a separate unknown-time
//! group, and one editor shared by the timeline and the lore workspace. Story
//! time never reorders prose; chapters keep narrative order.
//! / 时间线工作区：按故事时间排序的事件、独立的未知时间组，以及时间线与设定库
//! 共用的同一编辑入口；故事时间不重排正文，叙事顺序仍由章节决定。

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use lorea_store::{CalendarRow, EntityKind, EntityRow, EventTimeRow};

use crate::workspace::{TimelineFilter, TimelineRow, Workbench};

fn now_seconds() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

impl Workbench {
    /// Loads events, their story times and calendars, then rebuilds the
    /// display rows: known times grouped/sorted by calendar and tick, unknown
    /// times in their own ordered list. / 加载事件、故事时间与历法，重建展示行：
    /// 已知时间按历法与 tick 分组排序，未知时间单独成组。
    pub fn reload_timeline(&mut self, cx: &mut Context<Self>) {
        self.timeline_calendars = self.project.store.calendars().unwrap_or_default();
        let entities = self
            .project
            .store
            .entities(Some(EntityKind::Event))
            .unwrap_or_default();
        self.timeline_events = entities;
        // Always load hidden rows too: a hidden event must disappear from the
        // default list, not masquerade as an unknown-time event.
        // / 始终加载隐藏行：隐藏事件应从默认列表消失，而不是被当成未知时间。
        let times = match self.project.store.event_times(true) {
            Ok(rows) => rows,
            Err(error) => {
                self.status_message = format!("读取时间线失败 / Load timeline failed: {error}");
                cx.notify();
                return;
            }
        };
        let query = self.timeline_search_value.trim().to_lowercase();
        let filter = self.timeline_filter;
        let mut rows: Vec<TimelineRow> = Vec::new();
        let mut hidden_count = 0;
        for event in &self.timeline_events {
            if !query.is_empty() && !event.name.to_lowercase().contains(&query) {
                continue;
            }
            let time = times.iter().find(|row| row.entity_id == event.id).cloned();
            let hidden = time.as_ref().is_some_and(|row| row.hidden);
            let visible = match filter {
                TimelineFilter::All => true,
                TimelineFilter::Known => time.is_some(),
                TimelineFilter::Unknown => time.is_none(),
                // The hidden filter matches hidden rows directly; the
                // show-hidden toggle must not gate it shut.
                // / 「已隐藏」筛选直接命中隐藏行，不受「显示隐藏事件」门控。
                TimelineFilter::Hidden => hidden,
            };
            if !visible {
                continue;
            }
            // The show-hidden toggle only governs the other filters; count the
            // rows it keeps off the list instead of showing an empty one.
            // / 「显示隐藏事件」只控制其它筛选；把被它拦下的行计数，
            // 而不是展示一个空列表。
            if hidden && !self.timeline_show_hidden && filter != TimelineFilter::Hidden {
                hidden_count += 1;
                continue;
            }
            let summary = self
                .project
                .store
                .field_values(&event.id)
                .unwrap_or_default()
                .into_iter()
                .find(|(field_id, _)| field_id == "event.summary")
                .map(|(_, raw)| raw.trim_matches('"').to_owned())
                .unwrap_or_default();
            rows.push(TimelineRow {
                entity: event.clone(),
                time,
                summary,
            });
        }
        // Known rows sort by calendar mode DESC to match the store's
        // Relative-first order, then name, signed tick, tie order and id;
        // unknown rows keep a stable name order.
        // / 已知行按历法 mode 降序（与存储层相对历在前一致）、名称、tick、tie
        // 与 ID 排序；未知行按名称稳定排序。
        rows.sort_by(|a, b| {
            let a_time = a.time.as_ref();
            let b_time = b.time.as_ref();
            match (a_time, b_time) {
                (Some(a_time), Some(b_time)) => b_time
                    .calendar_mode
                    .cmp(&a_time.calendar_mode)
                    .then_with(|| a_time.calendar_name.cmp(&b_time.calendar_name))
                    .then_with(|| a_time.start_tick.cmp(&b_time.start_tick))
                    .then_with(|| a_time.tie_order.cmp(&b_time.tie_order))
                    .then_with(|| a.entity.id.cmp(&b.entity.id)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a
                    .entity
                    .name
                    .cmp(&b.entity.name)
                    .then_with(|| a.entity.id.cmp(&b.entity.id)),
            }
        });
        self.timeline_hidden_count = hidden_count;
        self.timeline_rows = rows;
        cx.notify();
    }

    pub fn render_timeline_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut filter_buttons = div().h_flex().flex_wrap().gap_1();
        for filter in TimelineFilter::ALL {
            let selected = self.timeline_filter == filter;
            filter_buttons = filter_buttons.child(
                Button::new(format!("timeline-filter-{:?}", filter))
                    .ghost()
                    .xsmall()
                    .when(selected, |button| button.primary())
                    .label(filter.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.timeline_filter = filter;
                        this.reload_timeline(cx);
                    })),
            );
        }
        let mut calendar_rows = div().v_flex().gap_1().px_2();
        for calendar in &self.timeline_calendars {
            calendar_rows = calendar_rows.child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .child(calendar.name.clone())
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme.muted_foreground)
                            .child(if calendar.mode == "Fixed" {
                                "固定历"
                            } else {
                                "相对历"
                            }),
                    ),
            );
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
                            .child("时间线 / Timeline"),
                    )
                    .child(Input::new(&self.timeline_search))
                    .child(filter_buttons)
                    .child(
                        Button::new("timeline-new-event")
                            .primary()
                            .small()
                            .w_full()
                            .label("新建事件 / New event")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_event_dialog(window, cx)
                            })),
                    )
                    .child(
                        Button::new("timeline-new-calendar")
                            .ghost()
                            .small()
                            .w_full()
                            .label("新建历法 / New calendar")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_calendar_dialog(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("历法 / Calendars"),
            )
            .child(calendar_rows)
            .child(div().flex_1())
            .child(
                div()
                    .p_3()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("故事时间只决定时间线顺序；正文顺序仍由章节排版决定。"),
            )
            .into_any_element()
    }

    pub fn render_timeline_detail(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mut rows = div().v_flex().gap_1().p_3();
        let mut last_calendar: Option<String> = None;
        if self.timeline_rows.is_empty() {
            let empty_label = if self.timeline_filter == TimelineFilter::Hidden {
                "没有已隐藏的事件 / No hidden events".to_owned()
            } else if self.timeline_hidden_count > 0 {
                format!(
                    "{} 个事件已隐藏，打开右上角“显示隐藏事件”可见 / {} events hidden; \
                     enable “Show hidden events” in the top-right corner",
                    self.timeline_hidden_count, self.timeline_hidden_count
                )
            } else {
                "还没有事件 / No events yet".to_owned()
            };
            rows = rows.child(
                div()
                    .py_4()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child(empty_label),
            );
        }
        for row in &self.timeline_rows {
            let id = row.entity.id.clone();
            let time = row.time.clone();
            let calendar_header = time
                .as_ref()
                .map(|time| format!("{} · {}", time.calendar_name, calendar_group_label(time)))
                .unwrap_or_else(|| "未知时间 / Unknown time".to_owned());
            if last_calendar.as_deref() != Some(calendar_header.as_str()) {
                rows = rows.child(
                    div()
                        .mt_2()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(calendar_header.clone()),
                );
                last_calendar = Some(calendar_header);
            }
            let tick_label = time
                .as_ref()
                .map(|time| {
                    if time.display_label.is_empty() {
                        format!("tick {}", time.start_tick)
                    } else {
                        time.display_label.clone()
                    }
                })
                .unwrap_or_else(|| "—".to_owned());
            let hidden = time.as_ref().is_some_and(|time| time.hidden);
            rows = rows.child(
                div()
                    .id(format!("timeline-row-{id}"))
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .rounded(px(4.))
                    .border_b_1()
                    .border_color(theme.border)
                    .when(hidden, |row| row.opacity(0.55))
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(tick_label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .v_flex()
                            .child(div().text_size(px(13.)).child(row.entity.name.clone()))
                            .when(!row.summary.is_empty(), |block| {
                                block.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme.muted_foreground)
                                        .child(row.summary.clone()),
                                )
                            }),
                    )
                    .child(
                        Button::new(format!("timeline-edit-{id}"))
                            .ghost()
                            .xsmall()
                            .label("时间")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| {
                                    this.open_event_time_dialog(&id, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("timeline-lore-{id}"))
                            .ghost()
                            .xsmall()
                            .label("设定")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| {
                                    this.open_event_in_lore(&id, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("timeline-hide-{id}"))
                            .ghost()
                            .xsmall()
                            // Unknown-time events have no stored row to hide.
                            // / 未知时间的事件没有存储行可隐藏。
                            .disabled(time.is_none())
                            .label(if hidden { "显示" } else { "隐藏" })
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, _, cx| {
                                    this.toggle_event_hidden(&id, cx);
                                }
                            })),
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
                    .px_4()
                    .h(px(48.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("故事时间线 / Story timeline"),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("timeline-toggle-hidden")
                                    .ghost()
                                    .xsmall()
                                    .when(self.timeline_show_hidden, |button| button.primary())
                                    .label("显示隐藏事件")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.timeline_show_hidden = !this.timeline_show_hidden;
                                        this.reload_timeline(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme.muted_foreground)
                                    .child(if self.timeline_hidden_count > 0 {
                                        format!(
                                            "{} 个事件（{} 个已隐藏）",
                                            self.timeline_rows.len(),
                                            self.timeline_hidden_count
                                        )
                                    } else {
                                        format!("{} 个事件", self.timeline_rows.len())
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .id("timeline-scroll")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .into_any_element()
    }

    /// One event, two entry points: the timeline opens this editor and the
    /// lore detail links to the same entity. / 同一事件两个入口：时间线打开
    /// 本编辑器，设定详情链接到同一词条。
    pub fn open_event_time_dialog(
        &mut self,
        entity_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(event) = self
            .project
            .store
            .entity(entity_id)
            .ok()
            .flatten()
            .filter(|row| row.kind == EntityKind::Event && row.deleted_at.is_none())
        else {
            self.status_message = "事件不存在 / Event missing".to_owned();
            cx.notify();
            return;
        };
        let calendars = self.project.store.calendars().unwrap_or_default();
        if calendars.is_empty() {
            self.status_message = "先新建一个历法 / Create a calendar first".to_owned();
            cx.notify();
            return;
        }
        let existing = self.project.store.event_time(entity_id).unwrap_or(None);
        let calendar_id = existing
            .as_ref()
            .map(|row| row.calendar_id.clone())
            .unwrap_or_else(|| calendars[0].id.clone());
        let selected_calendar = calendars
            .iter()
            .find(|row| row.id == calendar_id)
            .cloned()
            .unwrap_or_else(|| calendars[0].clone());
        let parts = existing
            .as_ref()
            .and_then(|row| StoreCalendarParts::for_row(&selected_calendar, row.start_tick));
        let start = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("开始 tick / Start tick");
            input.set_value(
                existing
                    .as_ref()
                    .map(|row| row.start_tick.to_string())
                    .unwrap_or_else(|| "0".to_owned()),
                window,
                cx,
            );
            input
        });
        let end = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("结束（可选） / End");
            input.set_value(
                existing
                    .as_ref()
                    .and_then(|row| row.end_tick)
                    .map(|tick| tick.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let label = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("显示标签 / Label");
            input.set_value(
                existing
                    .as_ref()
                    .map(|row| row.display_label.clone())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let year = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("年 / Year");
            input.set_value(
                parts
                    .map(|parts| parts.year.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let month = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("月 / Month");
            input.set_value(
                parts
                    .map(|parts| parts.month.max(1).to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let day = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("日 / Day");
            input.set_value(
                parts
                    .map(|parts| parts.day.max(1).to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let hour = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("时 / Hour");
            input.set_value(
                parts
                    .map(|parts| parts.hour.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let minute = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("分 / Minute");
            input.set_value(
                parts
                    .map(|parts| parts.minute.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
            input
        });
        let state = cx.new(|_| EventTimeDraft {
            entity_id: entity_id.to_owned(),
            calendar_id: calendar_id.clone(),
            calendar: selected_calendar.clone(),
            hidden: existing.as_ref().is_some_and(|row| row.hidden),
        });
        // The moment loaded from the store, used as the fallback when the
        // typed fields cannot produce a tick on a calendar switch.
        // / 从 store 读到的时刻；切换历法而输入字段无法换算出 tick 时的回落值。
        let existing_start_tick = existing.as_ref().map(|row| row.start_tick);
        let entity = cx.entity();
        let title = event.name.clone();
        window.open_dialog(cx, move |dialog, _window, app_cx| {
            let state_for_content = state.clone();
            let start_for_content = start.clone();
            let end_for_content = end.clone();
            let label_for_content = label.clone();
            let year_for_content = year.clone();
            let month_for_content = month.clone();
            let day_for_content = day.clone();
            let hour_for_content = hour.clone();
            let minute_for_content = minute.clone();
            let entity = entity.clone();
            let title = title.clone();
            let calendars = calendars.clone();
            let state_for_footer = state.clone();
            let start_for_footer = start.clone();
            let end_for_footer = end.clone();
            let label_for_footer = label.clone();
            let year_for_footer = year.clone();
            let month_for_footer = month.clone();
            let day_for_footer = day.clone();
            let hour_for_footer = hour.clone();
            let minute_for_footer = minute.clone();
            let entity_for_footer = entity.clone();
            dialog
                .title(format!("事件时间 · {title}"))
                .w(px(560.))
                .content(move |content, _, cx| {
                    let draft = state_for_content.read(cx).clone();
                    let state = state_for_content.clone();
                    let mut calendar_buttons = div().h_flex().flex_wrap().gap_1();
                    for calendar in &calendars {
                        let selected = draft.calendar_id == calendar.id;
                        let state = state.clone();
                        let calendar = calendar.clone();
                        let start = start_for_content.clone();
                        let year = year_for_content.clone();
                        let month = month_for_content.clone();
                        let day = day_for_content.clone();
                        let hour = hour_for_content.clone();
                        let minute = minute_for_content.clone();
                        calendar_buttons = calendar_buttons.child(
                            Button::new(format!("event-calendar-{}", calendar.id))
                                .ghost()
                                .xsmall()
                                .when(selected, |button| button.primary())
                                .label(calendar.name.clone())
                                .on_click(move |_, window, cx| {
                                    // Recompute the inputs for the picked
                                    // calendar from the tick the dialog
                                    // currently represents: fixed targets get
                                    // calendar_parts, the relative target keeps
                                    // the tick as text. Fields of one calendar
                                    // are never fed to another.
                                    // / 切换历法时按对话框当前表示的 tick 重算
                                    // 输入：固定历用 calendar_parts，相对历保持
                                    // tick 原文；旧历法字段不再直塞新历法。
                                    let old_calendar = state.read(cx).calendar.clone();
                                    let tick = if old_calendar.mode == "Fixed" {
                                        match (
                                            year.read(cx).value().trim().parse::<i64>(),
                                            month.read(cx).value().trim().parse::<u64>(),
                                            day.read(cx).value().trim().parse::<u64>(),
                                            hour.read(cx).value().trim().parse::<u64>(),
                                            minute.read(cx).value().trim().parse::<u64>(),
                                        ) {
                                            (Ok(y), Ok(m), Ok(d), Ok(h), Ok(min)) => {
                                                lorea_store::Store::calendar_ticks_for_row(
                                                    &old_calendar, y, m, d, h, min,
                                                )
                                                .ok()
                                            }
                                            _ => None,
                                        }
                                    } else {
                                        start.read(cx).value().trim().parse::<i64>().ok()
                                    };
                                    let tick = tick.or(existing_start_tick);
                                    state.update(cx, |draft, _| {
                                        draft.calendar_id = calendar.id.clone();
                                        draft.calendar = calendar.clone();
                                    });
                                    if let Some(tick) = tick {
                                        if calendar.mode == "Fixed" {
                                            if let Some(parts) = lorea_store::Store::calendar_parts(
                                                &calendar, tick,
                                            ) {
                                                year.update(cx, |input, cx| {
                                                    input.set_value(
                                                        parts.year.to_string(),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                month.update(cx, |input, cx| {
                                                    input.set_value(
                                                        parts.month.max(1).to_string(),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                day.update(cx, |input, cx| {
                                                    input.set_value(
                                                        parts.day.max(1).to_string(),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                hour.update(cx, |input, cx| {
                                                    input.set_value(
                                                        parts.hour.to_string(),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                                minute.update(cx, |input, cx| {
                                                    input.set_value(
                                                        parts.minute.to_string(),
                                                        window,
                                                        cx,
                                                    )
                                                });
                                            }
                                        } else {
                                            start.update(cx, |input, cx| {
                                                input.set_value(tick.to_string(), window, cx)
                                            });
                                        }
                                    }
                                }),
                        );
                    }
                    let fixed = draft.calendar.mode == "Fixed";
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(
                            div()
                                .rounded(px(4.))
                                .bg(cx.theme().muted)
                                .p_2()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "故事时间与叙事顺序无关；同刻事件只用 tie 排序。未知时间请用“清除时间”。 / \
                                     Story time is independent of narrative order",
                                ),
                        )
                        .child(div().child("历法 / Calendar"))
                        .child(calendar_buttons)
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .when(fixed, |row| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .v_flex()
                                            .gap_1()
                                            .child("年")
                                            .child(Input::new(&year_for_content)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .v_flex()
                                            .gap_1()
                                            .child("月")
                                            .child(Input::new(&month_for_content)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .v_flex()
                                            .gap_1()
                                            .child("日")
                                            .child(Input::new(&day_for_content)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .v_flex()
                                            .gap_1()
                                            .child("时")
                                            .child(Input::new(&hour_for_content)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .v_flex()
                                            .gap_1()
                                            .child("分")
                                            .child(Input::new(&minute_for_content)),
                                    )
                                })
                                .when(!fixed, |row| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .v_flex()
                                            .gap_1()
                                            .child("故事日（负值表示纪元前）")
                                            .child(Input::new(&start_for_content)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .v_flex()
                                        .gap_1()
                                        .child("结束 tick（可选）")
                                        .child(Input::new(&end_for_content)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .v_flex()
                                        .gap_1()
                                        .child("显示标签 / Label")
                                        .child(Input::new(&label_for_content)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(if fixed {
                                    "固定历按均质年/月/日换算；不支持非均质历法。"
                                } else {
                                    "相对历只按故事日；一天内的时刻不制造精度。"
                                }),
                        )
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("event-time-clear")
                                .ghost()
                                .label("清除时间")
                                .on_click({
                                    let entity = entity_for_footer.clone();
                                    let id = state_for_footer
                                        .read_with(app_cx, |draft, _| draft.entity_id.clone());
                                    move |_, window, cx| {
                                        // A failed clear keeps the dialog open
                                        // and says why, like the save path.
                                        // / 清除失败时保持对话框打开并说明原因，
                                        // 与保存路径一致。
                                        let cleared = entity.update(cx, |this, cx| {
                                            match this.project.store.clear_event_time(&id) {
                                                Ok(_) => {
                                                    this.reload_timeline(cx);
                                                    this.refresh_lore_event_time(&id);
                                                    true
                                                }
                                                Err(error) => {
                                                    this.status_message = format!(
                                                        "清除失败 / Clear failed: {error}"
                                                    );
                                                    cx.notify();
                                                    false
                                                }
                                            }
                                        });
                                        if cleared {
                                            window.close_dialog(cx);
                                        }
                                    }
                                }),
                        )
                        .child(
                            Button::new("event-time-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("event-time-save")
                                .primary()
                                .label("保存 / Save")
                                .on_click({
                                    let entity = entity_for_footer.clone();
                                    let state = state_for_footer.clone();
                                    let start = start_for_footer.clone();
                                    let end = end_for_footer.clone();
                                    let label = label_for_footer.clone();
                                    let year = year_for_footer.clone();
                                    let month = month_for_footer.clone();
                                    let day = day_for_footer.clone();
                                    let hour = hour_for_footer.clone();
                                    let minute = minute_for_footer.clone();
                                    move |_, window, cx| {
                                        let draft = state.read(cx).clone();
                                        let start_text =
                                            start.read(cx).value().trim().to_owned();
                                        let end_text = end.read(cx).value().trim().to_owned();
                                        let label_text =
                                            label.read(cx).value().trim().to_owned();
                                        let year_value = year.read(cx).value().trim().to_owned();
                                        let month_value =
                                            month.read(cx).value().trim().to_owned();
                                        let day_value = day.read(cx).value().trim().to_owned();
                                        let hour_value = hour.read(cx).value().trim().to_owned();
                                        let minute_value =
                                            minute.read(cx).value().trim().to_owned();
                                        let saved = entity.update(cx, |this, cx| {
                                            let start_tick = if draft.calendar.mode == "Fixed" {
                                                // Empty or non-numeric fields must
                                                // block the save like the relative
                                                // path; a silent epoch fallback
                                                // pins the event at tick 0.
                                                // / 空或非数字字段必须像相对历一样
                                                // 拦下保存；静默回落纪元会把事件钉在 tick 0。
                                                match (
                                                    year_value.parse::<i64>(),
                                                    month_value.parse::<u64>(),
                                                    day_value.parse::<u64>(),
                                                    hour_value.parse::<u64>(),
                                                    minute_value.parse::<u64>(),
                                                ) {
                                                    (
                                                        Ok(year),
                                                        Ok(month),
                                                        Ok(day),
                                                        Ok(hour),
                                                        Ok(minute),
                                                    ) => {
                                                        match lorea_store::Store::calendar_ticks_for_row(
                                                            &draft.calendar,
                                                            year,
                                                            month,
                                                            day,
                                                            hour,
                                                            minute,
                                                        ) {
                                                            Ok(tick) => tick,
                                                            Err(error) => {
                                                                this.status_message = format!(
                                                                    "时间无效 / Invalid time: {error}"
                                                                );
                                                                cx.notify();
                                                                return false;
                                                            }
                                                        }
                                                    }
                                                    _ => {
                                                        this.status_message =
                                                            "年/月/日/时/分必须是整数 / Year, month, day, hour and minute must be integers"
                                                                .to_owned();
                                                        cx.notify();
                                                        return false;
                                                    }
                                                }
                                            } else {
                                                match start_text.parse::<i64>() {
                                                    Ok(tick) => tick,
                                                    Err(_) => {
                                                        this.status_message =
                                                            "故事日必须是整数 / Story day must be an integer"
                                                                .to_owned();
                                                        cx.notify();
                                                        return false;
                                                    }
                                                }
                                            };
                                            let end_tick = if end_text.is_empty() {
                                                None
                                            } else {
                                                match end_text.parse::<i64>() {
                                                    Ok(tick) => Some(tick),
                                                    Err(_) => {
                                                        this.status_message =
                                                            "结束 tick 必须是整数".to_owned();
                                                        cx.notify();
                                                        return false;
                                                    }
                                                }
                                            };
                                            let precision = if draft.calendar.mode == "Fixed" {
                                                "Minute"
                                            } else {
                                                "Day"
                                            };
                                            match this.project.store.set_event_time(
                                                &draft.entity_id,
                                                &draft.calendar_id,
                                                start_tick,
                                                end_tick,
                                                precision,
                                                &label_text,
                                                0,
                                                draft.hidden,
                                                now_seconds(),
                                            ) {
                                                Ok(()) => {
                                                    this.status_message =
                                                        "事件时间已保存 / Event time saved".to_owned();
                                                    this.reload_timeline(cx);
                                                    this.refresh_lore_event_time(&draft.entity_id);
                                                    true
                                                }
                                                Err(error) => {
                                                    this.status_message = format!(
                                                        "保存失败 / Save failed: {error}"
                                                    );
                                                    cx.notify();
                                                    false
                                                }
                                            }
                                        });
                                        if saved {
                                            window.close_dialog(cx);
                                        }
                                    }
                                }),
                        ),
                )
        });
    }

    /// Creates an Event entity through the same dialog as the lore library.
    /// / 通过与设定库相同的入口创建事件实体。
    pub fn open_new_event_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("事件名称 / Event name"));
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let name = name.clone();
            let entity = entity.clone();
            let footer_name = name.clone();
            let footer_entity = entity.clone();
            dialog
                .title("新建事件 / New event")
                .w(px(460.))
                .child(Input::new(&name))
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("event-new-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("event-new-ok")
                                .primary()
                                .label("创建 / Create")
                                .on_click(move |_, window, cx| {
                                    let title = footer_name.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    let id = uuid::Uuid::new_v4().to_string();
                                    let document = uuid::Uuid::new_v4().to_string();
                                    let created = footer_entity.update(cx, |this, cx| {
                                        match this.project.store.create_entity(
                                            &id,
                                            EntityKind::Event,
                                            &title,
                                            &document,
                                            now_seconds(),
                                        ) {
                                            Ok(()) => {
                                                this.reload_timeline(cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "创建事件失败 / Create failed: {error}"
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

    pub fn open_new_calendar_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("历法名称 / Name"));
        let months = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("每年月数");
            input.set_value("12", window, cx);
            input
        });
        let days = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("每月天数");
            input.set_value("30", window, cx);
            input
        });
        let entity = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let name = name.clone();
            let months = months.clone();
            let days = days.clone();
            let entity = entity.clone();
            let footer_name = name.clone();
            let footer_months = months.clone();
            let footer_days = days.clone();
            let footer_entity = entity.clone();
            dialog
                .title("新建历法 / New calendar")
                .w(px(460.))
                .content(move |content, _, content_cx| {
                    content
                        .v_flex()
                        .gap_2()
                        .text_size(px(12.))
                        .child(div().child("名称 / Name"))
                        .child(Input::new(&name))
                        .child(div().child("每年月数 / Months per year"))
                        .child(Input::new(&months))
                        .child(div().child("每月天数 / Days per month"))
                        .child(Input::new(&days))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(content_cx.theme().muted_foreground)
                                .child("均质固定历；非均质历法暂不支持。"),
                        )
                })
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("calendar-new-cancel")
                                .label("取消 / Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("calendar-new-ok")
                                .primary()
                                .label("创建 / Create")
                                .on_click(move |_, window, cx| {
                                    let title = footer_name.read(cx).value().trim().to_owned();
                                    let months_value =
                                        footer_months.read(cx).value().trim().to_owned();
                                    let days_value = footer_days.read(cx).value().trim().to_owned();
                                    if title.is_empty() {
                                        return;
                                    }
                                    let months = months_value.parse::<u64>().unwrap_or(12);
                                    let days = days_value.parse::<u64>().unwrap_or(30);
                                    let id = format!("cal:{}", uuid::Uuid::new_v4());
                                    let created = footer_entity.update(cx, |this, cx| {
                                        match this.project.store.create_calendar(
                                            &id,
                                            &title,
                                            "Fixed",
                                            months,
                                            days,
                                            1440,
                                            "",
                                            now_seconds(),
                                        ) {
                                            Ok(()) => {
                                                this.reload_timeline(cx);
                                                true
                                            }
                                            Err(error) => {
                                                this.status_message = format!(
                                                    "创建历法失败 / Create failed: {error}"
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

    /// Opens the event in the lore workspace, so one entity serves both places.
    /// / 在设定工作区打开同一事件，两处共用同一实体。
    pub fn open_event_in_lore(
        &mut self,
        entity_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace = crate::workspace::WorkspaceKind::Lore;
        self.lore_kind = EntityKind::Event;
        self.reload_lore(cx);
        self.select_lore_entity(entity_id, window, cx);
    }

    /// Refreshes the detail pane's cached time when the edited event is the
    /// selected lore entity. / 编辑的事件正是选中词条时刷新详情页缓存。
    fn refresh_lore_event_time(&mut self, entity_id: &str) {
        if self.lore_selected.as_deref() == Some(entity_id) {
            self.lore_event_time = self.project.store.event_time(entity_id).ok().flatten();
        }
    }

    pub fn toggle_event_hidden(&mut self, entity_id: &str, cx: &mut Context<Self>) {
        let current = self
            .timeline_rows
            .iter()
            .find(|row| row.entity.id == entity_id)
            .and_then(|row| row.time.as_ref())
            .map(|time| time.hidden)
            .unwrap_or(false);
        match self
            .project
            .store
            .set_event_time_hidden(entity_id, !current, now_seconds())
        {
            Ok(true) => self.reload_timeline(cx),
            // Ok(false) means no stored row: an unknown-time event has
            // nothing to hide, so say so instead of staying silent.
            // / Ok(false) 表示没有存储行：未知时间的事件无可隐藏的时间行，
            // 明确提示而不是静默。
            Ok(false) => {
                self.status_message =
                    "未知时间的事件没有可隐藏的时间行 / Unknown-time events have no time row to hide"
                        .to_owned();
                cx.notify();
            }
            Err(error) => {
                self.status_message = format!("切换失败 / Toggle failed: {error}");
                cx.notify();
            }
        }
    }
}

/// Calendar parts for dialog defaults, loaded from a stored tick.
/// / 对话框默认值用的历法字段，由已存 tick 拆出。
#[derive(Clone, Copy)]
struct StoreCalendarParts {
    year: i64,
    month: u64,
    day: u64,
    hour: u64,
    minute: u64,
}

impl StoreCalendarParts {
    fn for_row(calendar: &CalendarRow, tick: i64) -> Option<Self> {
        lorea_store::Store::calendar_parts(calendar, tick).map(|parts| Self {
            year: parts.year,
            month: parts.month,
            day: parts.day,
            hour: parts.hour,
            minute: parts.minute,
        })
    }
}

/// Dialog draft: the selected calendar and its row move together so the
/// closure cannot observe one without the other; `hidden` is the flag as
/// loaded from the store at open time, never re-derived from visible rows.
/// / 对话框草稿：所选历法与其行同步，闭包不会看到二者不一致；hidden 为打开时
/// 从 store 读到的标志，保存时不从可见行反推。
#[derive(Clone)]
pub struct EventTimeDraft {
    pub entity_id: String,
    pub calendar_id: String,
    pub calendar: CalendarRow,
    pub hidden: bool,
}

fn calendar_group_label(time: &EventTimeRow) -> String {
    match time.precision.as_str() {
        "Year" => "年精度".to_owned(),
        "Month" => "月精度".to_owned(),
        "Day" => "日精度".to_owned(),
        _ => "分钟精度".to_owned(),
    }
}

/// Settings are stored through the workbench, but this module owns the event
/// list math; the entity row type is re-exported for the workspace fields.
/// / 设置经工作台保存；本模块拥有事件列表计算，工作台字段复用实体类型。
pub fn _event_row_marker(_: EntityRow) {}
