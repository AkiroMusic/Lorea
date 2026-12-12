//! Timeline workspace state: known/unknown grouping, signed ticks, same-tick
//! ordering, hiding and the shared event entity with the lore workspace.
//! / 时间线工作区状态：已知/未知分组、有符号 tick、同刻排序、隐藏以及和设定
//! 工作区共用的事件实体。

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement as _, Point, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions, base::Root,
    div, px, size, test::TestWindowExt as _,
};
use lorea_store::EntityKind;
use uuid::Uuid;

use lorea_app::project;
use lorea_app::workspace::{TimelineFilter, Workbench, WorkspaceKind};

struct Fixture {
    workbench: Entity<Workbench>,
}

impl Render for Fixture {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.workbench.clone())
    }
}

fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (WindowHandle<Root>, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1100.), px(760.)),
        };
        let (window, content) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            build,
        )
        .expect("open test window");
        (window.downcast::<Root>().expect("Base Root"), content)
    })
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-timeline-ui-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn mount(
    cx: &mut TestAppContext,
    tag: &str,
) -> (
    gpui_kit::AnyWindowHandle,
    Entity<Workbench>,
    PathBuf,
    PathBuf,
) {
    let parent = temp_dir(tag);
    let opened = project::create_project(&parent, "Timeline Novel").expect("create project");
    let root = opened.paths.root.clone();
    let (handle, fixture) = open_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| Fixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    (handle.into(), workbench, root, parent)
}

fn pump(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, _, _| {}).unwrap();
}

/// A28: flashback / unknown / same-day / negative time. Known rows sort by
/// signed tick and tie order; unknown events sit in their own stable group;
/// hiding only changes visibility. / A28：倒叙、未知、同日与负时间。已知行按
/// 有符号 tick 与 tie 排序；未知事件单独稳定成组；隐藏只改可见性。
#[gpui_kit::test]
fn timeline_orders_signed_ticks_and_separates_unknown(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "order");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            for (id, name, document) in [
                ("ev-later", "启程", "doc-ev-later"),
                ("ev-earlier", "回忆", "doc-ev-earlier"),
                ("ev-same-a", "同日甲", "doc-ev-same-a"),
                ("ev-same-b", "同日乙", "doc-ev-same-b"),
                ("ev-unknown", "未定事件", "doc-ev-unknown"),
            ] {
                wb.project
                    .store
                    .create_entity(id, EntityKind::Event, name, document, 1)
                    .unwrap();
            }
            wb.project
                .store
                .set_event_time(
                    "ev-later",
                    "story_days",
                    120,
                    None,
                    "Day",
                    "第120日",
                    0,
                    false,
                    5,
                )
                .unwrap();
            wb.project
                .store
                .set_event_time(
                    "ev-earlier",
                    "story_days",
                    -30,
                    None,
                    "Day",
                    "第-30日",
                    0,
                    false,
                    6,
                )
                .unwrap();
            wb.project
                .store
                .set_event_time(
                    "ev-same-a",
                    "story_days",
                    120,
                    None,
                    "Day",
                    "同日",
                    0,
                    false,
                    7,
                )
                .unwrap();
            wb.project
                .store
                .set_event_time(
                    "ev-same-b",
                    "story_days",
                    120,
                    None,
                    "Day",
                    "同日",
                    0,
                    false,
                    8,
                )
                .unwrap();
            let _ = window;
            wb.select_workspace(WorkspaceKind::Timeline, cx);
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.timeline_rows.len(), 5);
        let ids: Vec<&str> = wb
            .timeline_rows
            .iter()
            .map(|row| row.entity.id.as_str())
            .collect();
        assert_eq!(ids[0], "ev-earlier", "negative tick sorts first");
        let known: Vec<&str> = ids[0..4].to_vec();
        assert!(known.contains(&"ev-later") && known.contains(&"ev-same-a"));
        assert_eq!(ids[4], "ev-unknown", "unknown time is its own group");
        assert!(wb.timeline_rows[4].time.is_none());
        assert_eq!(wb.timeline_rows[0].time.as_ref().unwrap().start_tick, -30);
    });

    // Reordering only the same tick leaves the date untouched.
    // / 只重排同刻事件，日期不变。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .reorder_same_tick(
                    "story_days",
                    120,
                    &[
                        "ev-same-b".to_owned(),
                        "ev-same-a".to_owned(),
                        "ev-later".to_owned(),
                    ],
                )
                .unwrap();
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        let ticks: Vec<i64> = wb
            .timeline_rows
            .iter()
            .filter_map(|row| row.time.as_ref().map(|time| time.start_tick))
            .collect();
        assert_eq!(ticks[0], -30);
        assert!(ticks[1..].iter().all(|tick| *tick == 120));
        assert_eq!(wb.timeline_rows.len(), 5);
    });

    // Filters: known / unknown / hidden. / 筛选：已知 / 未知 / 隐藏。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.timeline_filter = TimelineFilter::Unknown;
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.timeline_rows.len(), 1);
        assert_eq!(wb.timeline_rows[0].entity.id, "ev-unknown");
    });

    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.timeline_filter = TimelineFilter::All;
            wb.project
                .store
                .set_event_time_hidden("ev-later", true, 9)
                .unwrap();
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert!(
            wb.timeline_rows
                .iter()
                .all(|row| row.entity.id != "ev-later"),
            "hidden events leave the default list but keep their entity"
        );
        assert_eq!(wb.timeline_rows.len(), 4);
    });
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.timeline_show_hidden = true;
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.timeline_rows.len(), 5);
        let hidden = wb
            .timeline_rows
            .iter()
            .find(|row| row.entity.id == "ev-later")
            .unwrap();
        assert!(hidden.time.as_ref().unwrap().hidden);
    });

    // The row toggle flips the stored flag both ways: unhide, then hide again.
    // / 行上开关双向翻转存储标志：先取消隐藏，再隐藏回去。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.toggle_event_hidden("ev-later", cx);
            assert!(
                !wb.project
                    .store
                    .event_time("ev-later")
                    .unwrap()
                    .unwrap()
                    .hidden
            );
            wb.toggle_event_hidden("ev-later", cx);
            assert!(
                wb.project
                    .store
                    .event_time("ev-later")
                    .unwrap()
                    .unwrap()
                    .hidden
            );
        });
    })
    .unwrap();

    // The event still exists for the lore workspace. / 事件仍在设定工作区。
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    assert!(store.entity("ev-later").unwrap().is_some());
    assert_eq!(store.entities(Some(EntityKind::Event)).unwrap().len(), 5);

    drop(store);
    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// A27: the same event is edited from the timeline and read from the lore
/// workspace; both views see the identical entity and its time.
/// / A27：同一事件在时间线编辑、在设定库读取，两处看到同一实体与时间。
#[gpui_kit::test]
fn event_time_is_shared_between_timeline_and_lore(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "shared");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("ev-1", EntityKind::Event, "夜宴", "doc-ev-1", 1)
                .unwrap();
            wb.project
                .store
                .create_calendar("cy", "天元历", "Fixed", 12, 30, 1440, "", 2)
                .unwrap();
            wb.select_workspace(WorkspaceKind::Timeline, cx);
            wb.reload_timeline(cx);
            let calendar = wb
                .project
                .store
                .calendars()
                .unwrap()
                .into_iter()
                .find(|row| row.id == "cy")
                .unwrap();
            let tick =
                lorea_store::Store::calendar_ticks_for_row(&calendar, 7, 3, 15, 20, 0).unwrap();
            wb.project
                .store
                .set_event_time(
                    "ev-1",
                    "cy",
                    tick,
                    None,
                    "Minute",
                    "天元七年三月十五日 20:00",
                    0,
                    false,
                    3,
                )
                .unwrap();
            wb.reload_timeline(cx);
            assert_eq!(wb.timeline_rows.len(), 1);
            // Open the same event in the lore workspace. / 在设定工作区打开同一事件。
            wb.open_event_in_lore("ev-1", window, cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.workspace, WorkspaceKind::Lore);
        let detail = wb.lore_detail.as_ref().expect("event detail");
        assert_eq!(detail.entity.id, "ev-1");
        assert_eq!(detail.entity.kind, EntityKind::Event);
        assert!(detail.entity.name == "夜宴");
        // The detail pane sees the same stored time the timeline wrote.
        // / 详情页看到时间线写入的同一时间。
        let cached = wb.lore_event_time.as_ref().expect("cached time");
        assert_eq!(cached.calendar_id, "cy");
        assert_eq!(cached.display_label, "天元七年三月十五日 20:00");
    });
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let stored = store.event_time("ev-1").unwrap().expect("stored time");
    assert_eq!(stored.calendar_id, "cy");
    assert_eq!(stored.display_label, "天元七年三月十五日 20:00");
    let calendar = store
        .calendars()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "cy")
        .unwrap();
    let parts = lorea_store::Store::calendar_parts(&calendar, stored.start_tick).unwrap();
    assert_eq!(
        (parts.year, parts.month, parts.day, parts.hour, parts.minute),
        (7, 3, 15, 20, 0)
    );

    // Returning to the timeline keeps the same row. / 回到时间线仍是同一行。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.select_workspace(WorkspaceKind::Timeline, cx);
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.timeline_rows.len(), 1);
        assert_eq!(wb.timeline_rows[0].entity.id, "ev-1");
    });

    drop(store);
    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// The hidden filter lists hidden rows without the show-hidden toggle, other
/// filters count the gated rows honestly, and known rows sort calendars
/// Relative-first like the store order. / 已隐藏筛选不依赖「显示隐藏事件」即可
/// 列出隐藏行，其它筛选如实计数被拦下的行，已知行按存储层的相对历在前排序。
#[gpui_kit::test]
fn timeline_hidden_filter_and_calendar_order(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "hidden-filter");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            for (id, name, document) in [
                ("ev-rel", "相对历事件", "doc-ev-rel"),
                ("ev-fixed", "固定历事件", "doc-ev-fixed"),
                ("ev-gone", "已隐藏事件", "doc-ev-gone"),
            ] {
                wb.project
                    .store
                    .create_entity(id, EntityKind::Event, name, document, 1)
                    .unwrap();
            }
            wb.project
                .store
                .create_calendar("cy", "天元历", "Fixed", 12, 30, 1440, "", 2)
                .unwrap();
            wb.project
                .store
                .set_event_time("ev-rel", "story_days", 10, None, "Day", "", 0, false, 3)
                .unwrap();
            wb.project
                .store
                .set_event_time("ev-fixed", "cy", 10, None, "Minute", "", 0, false, 4)
                .unwrap();
            wb.project
                .store
                .set_event_time("ev-gone", "story_days", 5, None, "Day", "", 0, true, 5)
                .unwrap();
            let _ = window;
            wb.select_workspace(WorkspaceKind::Timeline, cx);
            wb.timeline_show_hidden = false;
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    // The hidden filter matches hidden rows on its own, no toggle needed.
    // / 已隐藏筛选独立命中隐藏行，无需先打开开关。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.timeline_filter = TimelineFilter::Hidden;
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.timeline_rows.len(), 1);
        assert_eq!(wb.timeline_rows[0].entity.id, "ev-gone");
        assert!(wb.timeline_rows[0].time.as_ref().unwrap().hidden);
        assert_eq!(wb.timeline_hidden_count, 0);
    });

    // Other filters keep hidden rows off the list but count them.
    // / 其它筛选仍不显示隐藏行，但如实计数。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.timeline_filter = TimelineFilter::All;
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert_eq!(wb.timeline_rows.len(), 2);
        assert_eq!(wb.timeline_hidden_count, 1);
        // Relative calendars come before fixed ones, matching the store.
        // / 相对历排在固定历之前，与存储层一致。
        let ids: Vec<&str> = wb
            .timeline_rows
            .iter()
            .map(|row| row.entity.id.as_str())
            .collect();
        assert_eq!(ids, vec!["ev-rel", "ev-fixed"]);
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}

/// The shared event-time dialog keeps the hidden flag loaded at open time,
/// re-expresses the current tick when the calendar changes, blocks empty
/// fixed-calendar fields like the relative path, and only closes the dialog
/// when clearing succeeds. / 共用的事件时间对话框保存时保留打开时读到的隐藏位，
/// 切历法按当前 tick 重算输入，固定历空字段与相对历同样拦下，清除仅在成功时
/// 关窗；未知时间事件的隐藏按钮给出明确提示。
#[gpui_kit::test]
fn event_time_dialog_preserves_hidden_and_validates_fields(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;

    cx.update(gpui_kit::init);
    let (handle, workbench, root, parent) = mount(cx, "dialog-hidden");

    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.project
                .store
                .create_entity("ev-hidden", EntityKind::Event, "夜宴", "doc-ev-hidden", 1)
                .unwrap();
            wb.project
                .store
                .create_entity("ev-rel", EntityKind::Event, "归途", "doc-ev-rel", 2)
                .unwrap();
            wb.project
                .store
                .create_entity("ev-none", EntityKind::Event, "未定事件", "doc-ev-none", 3)
                .unwrap();
            wb.project
                .store
                .create_calendar("cy", "天元历", "Fixed", 12, 30, 1440, "", 4)
                .unwrap();
            let calendar = wb
                .project
                .store
                .calendars()
                .unwrap()
                .into_iter()
                .find(|row| row.id == "cy")
                .unwrap();
            let tick =
                lorea_store::Store::calendar_ticks_for_row(&calendar, 7, 3, 15, 20, 0).unwrap();
            wb.project
                .store
                .set_event_time("ev-hidden", "cy", tick, None, "Minute", "", 0, true, 5)
                .unwrap();
            wb.project
                .store
                .set_event_time("ev-rel", "story_days", 518400, None, "Day", "", 0, false, 6)
                .unwrap();
            let _ = window;
            wb.select_workspace(WorkspaceKind::Timeline, cx);
            wb.reload_timeline(cx);
        });
    })
    .unwrap();
    pump(cx, handle);

    // Saving the time of a hidden event from the dialog keeps it hidden even
    // though the row is not in the visible timeline list.
    // / 从对话框保存隐藏事件的时间仍保留隐藏位，尽管该行不在可见列表里。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.open_event_time_dialog("ev-hidden", window, cx);
        });
        assert!(window.has_active_dialog(cx));
        window.click("event-time-save", cx);
    })
    .unwrap();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(1));
    pump(cx, handle);
    workbench.read_with(cx, |wb, _| {
        assert!(
            wb.status_message.contains("已保存"),
            "{}",
            wb.status_message
        );
    });
    cx.update_window(handle, |_, window, cx| {
        assert!(
            !window.has_active_dialog(cx),
            "a valid save closes the dialog"
        );
    })
    .unwrap();
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let saved = store.event_time("ev-hidden").unwrap().expect("row");
    assert!(saved.hidden, "the hidden flag survives the save");
    assert_eq!(saved.calendar_id, "cy");
    drop(store);

    // Switching the relative event to the fixed calendar re-expresses the
    // same tick instead of silently landing on the epoch.
    // / 相对历事件切到固定历后按同一 tick 重算，而不是静默落到纪元。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.open_event_time_dialog("ev-rel", window, cx);
        });
        window.click("event-calendar-cy", cx);
        window.click("event-time-save", cx);
    })
    .unwrap();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(1));
    pump(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(
            !window.has_active_dialog(cx),
            "the re-computed save succeeds"
        );
    })
    .unwrap();
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    let switched = store.event_time("ev-rel").unwrap().expect("row");
    assert_eq!(switched.calendar_id, "cy");
    assert_eq!(
        switched.start_tick, 518400,
        "the tick survives the calendar switch"
    );
    assert_eq!(switched.precision, "Minute");
    drop(store);

    // Clearing a stored time closes the dialog and removes the row.
    // / 清除已存时间会关窗并删除该行。
    cx.update_window(handle, |_, window, cx| {
        workbench.update(cx, |wb, cx| {
            wb.open_event_time_dialog("ev-hidden", window, cx);
        });
        window.click("event-time-clear", cx);
    })
    .unwrap();
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(1));
    pump(cx, handle);
    cx.update_window(handle, |_, window, cx| {
        assert!(!window.has_active_dialog(cx), "a clear closes the dialog");
    })
    .unwrap();
    let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
    assert!(
        store.event_time("ev-hidden").unwrap().is_none(),
        "the cleared row is gone"
    );
    drop(store);

    // Hiding an unknown-time event has no stored row to flip; the workbench
    // says so instead of staying silent.
    // / 隐藏未知时间事件没有存储行可改，工作台明确提示而不是静默。
    cx.update_window(handle, |_, _, cx| {
        workbench.update(cx, |wb, cx| {
            wb.toggle_event_hidden("ev-none", cx);
        });
    })
    .unwrap();
    workbench.read_with(cx, |wb, _| {
        assert!(
            wb.status_message.contains("未知时间"),
            "{}",
            wb.status_message
        );
    });

    drop(root);
    let _ = std::fs::remove_dir_all(parent);
}
