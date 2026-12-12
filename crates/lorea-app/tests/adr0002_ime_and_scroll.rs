//! ADR-0002 verification: precise IME delta and scroll patches on the vendored
//! gpui-base 0.9.1 (`InputBaseState`).
//!
//! The harness drives the real `InputHandler` protocol through gpui-kit's
//! `TestInput` (`compose_text` / `unmark_text` / `commit_text`) against a
//! rendered `Textarea`, mirroring the kit integration tests
//! (`crates/kit/tests/integration/input/composition.rs`). Real system IME
//! behavior (candidate window placement, per-IME quirks) is explicitly out of
//! scope and remains manual final acceptance.
//!
//! / ADR-0002 验证：vendored gpui-base 的精确 IME 增量与滚动补丁。通过 gpui-kit
//! 的 TestInput 驱动真实 InputHandler 协议；真实系统输入法行为不在覆盖范围内。

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, ElementId, ElementInputHandler, Entity,
    InputHandler, Point, Render, Subscription, TestAppContext, Window, WindowBounds, WindowHandle,
    WindowOptions,
    base::Root,
    component::input::{InputEditsEvent, Textarea, TextareaState},
    div,
    prelude::*,
    px, size,
    test::{TestInput, TestWindowExt},
};

#[cfg(target_os = "macos")]
const UNDO: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO: &str = "ctrl-z";
#[cfg(target_os = "macos")]
const REDO: &str = "cmd-shift-z";
#[cfg(not(target_os = "macos"))]
const REDO: &str = "ctrl-y";

/// A mounted textarea plus an `InputEditsEvent` recorder.
struct Field {
    textarea: Entity<TextareaState>,
    edits: Rc<RefCell<Vec<InputEditsEvent>>>,
    _sub: Subscription,
}

impl Field {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let textarea = cx.new(|cx| TextareaState::new(window, cx));
        let edits: Rc<RefCell<Vec<InputEditsEvent>>> = Rc::default();
        let sink = edits.clone();
        let sub = cx.subscribe(&textarea, move |_, _, event: &InputEditsEvent, _| {
            sink.borrow_mut().push(event.clone());
        });
        Self {
            textarea,
            edits,
            _sub: sub,
        }
    }

    fn id(&self) -> ElementId {
        ("input", self.textarea.entity_id()).into()
    }

    /// Protocol bridge to the rendered control, mirroring the kit tests.
    fn input<'a>(&self, window: &'a mut Window) -> TestInput<'a> {
        let bounds = window.find(self.id()).bounds();
        TestInput::new(
            ElementInputHandler::new(bounds, self.textarea.clone()),
            window,
        )
    }

    fn recorded_events(&self) -> Vec<InputEditsEvent> {
        self.edits.borrow().clone()
    }

    fn clear_events(&self) {
        self.edits.borrow_mut().clear();
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(Textarea::new(&self.textarea).h(px(160.)).into_any_element())
    }
}

/// Same fixture, but the textarea state is never mounted: it has no layout,
/// exercising the "before first layout" path.
struct Unmounted {
    textarea: Entity<TextareaState>,
}

impl Render for Unmounted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (WindowHandle<Root>, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(480.), px(480.)),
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

fn mount(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Field>) {
    cx.update(gpui_kit::init);
    let (window, field) = open_window(cx, |window, cx| cx.new(|cx| Field::new(window, cx)));
    (window.into(), field)
}

/// Apply an emitted batch as an incremental consumer would, verifying every
/// post-edit snapshot along the way (same contract as the upstream tests).
fn replay(text: &mut String, event: &InputEditsEvent) {
    for (edit, after) in event.edits() {
        let replacement = after.slice(edit.start_byte..edit.new_end_byte).to_string();
        text.replace_range(edit.start_byte..edit.old_end_byte, &replacement);
        assert_eq!(
            *text, *after,
            "replayed edit must reproduce its post-edit snapshot"
        );
    }
}

/// ADR-0002 verification 1: a composition commit emits one precise, replayable
/// batch whose commit edit is not a whole-document edit.
///
/// Emitted events flush at the end of the window update, so event assertions
/// run after the driving closure returns.
#[gpui_kit::test]
fn composition_commit_emits_one_precise_replayable_edit_batch(cx: &mut TestAppContext) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
        field.read(cx).input(window).commit_text("A🦀Z", cx);
        assert_eq!(window.find(field.read(cx).id()).value(), Some("A🦀Z"));
    })
    .unwrap();
    // The initial commit's event flushed with the window update above; reset
    // the recorder so only the composition commit is observed below.
    field.update(cx, |field, _| field.clear_events());

    cx.update_window(handle, |_, window, cx| {
        // Two preedit steps, then the commit. Preedit steps must not emit.
        {
            let mut input = field.read(cx).input(window);
            input.compose_text(None, "ni", None, cx);
            input.compose_text(None, "nihao", None, cx);
        }
        // Commit replaces the whole preedit with the confirmed candidate.
        field.read(cx).input(window).commit_text("你好", cx);
        assert_eq!(window.find(field.read(cx).id()).value(), Some("A🦀Z你好"));
    })
    .unwrap();

    let events = field.read_with(cx, |field, _| field.recorded_events());
    assert_eq!(
        events.len(),
        1,
        "the commit must emit exactly one edits event; preedit steps must \
         emit none in between"
    );
    let edits = events[0].edits();
    assert_eq!(
        edits.len(),
        3,
        "two buffered preedit steps plus the commit edit"
    );
    let commit_edit = &edits.last().unwrap().0;
    assert_ne!(
        commit_edit.start_byte, 0,
        "commit edit must not be a whole-document edit"
    );
    assert_eq!(
        commit_edit.start_byte, 6,
        "commit edit starts after 'A🦀Z' (6 bytes)"
    );

    // Replay from the pre-composition snapshot reproduces the final text.
    let mut replayed = "A🦀Z".to_string();
    replay(&mut replayed, &events[0]);
    assert_eq!(replayed, "A🦀Z你好");
}

/// ADR-0002 verification 2: an explicit-range commit issued while a
/// composition is open keeps the buffered chain continuous and replayable.
#[gpui_kit::test]
fn explicit_range_commit_during_composition_keeps_buffered_chain_continuous(
    cx: &mut TestAppContext,
) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
        field.read(cx).input(window).commit_text("abcdef", cx);
    })
    .unwrap();
    field.update(cx, |field, _| field.clear_events());

    cx.update_window(handle, |_, window, cx| {
        // Open a composition at the caret (offset 6 bytes / 6 UTF-16).
        {
            let mut input = field.read(cx).input(window);
            input.compose_text(None, "预", None, cx);
            assert_eq!(input.marked_text_range(cx), Some(6..7));
        }

        // Commit an explicit range elsewhere while the composition is open.
        let mut handler: Box<dyn InputHandler> = Box::new(ElementInputHandler::new(
            window.find(field.read(cx).id()).bounds(),
            field.read(cx).textarea.clone(),
        ));
        handler.replace_text_in_range(Some(0..1), "B", window, cx);
        window.render_frame(cx);
        assert_eq!(window.find(field.read(cx).id()).value(), Some("Bbcdef预"));
        assert_eq!(
            handler.marked_text_range(window, cx),
            None,
            "an explicit-range commit ends the composition"
        );
    })
    .unwrap();

    let events = field.read_with(cx, |field, _| field.recorded_events());
    assert_eq!(events.len(), 1);
    let edits = events[0].edits();
    assert_eq!(
        edits.len(),
        2,
        "the buffered preedit step and the explicit-range commit edit"
    );

    let mut replayed = "abcdef".to_string();
    replay(&mut replayed, &events[0]);
    assert_eq!(replayed, "Bbcdef预");
}

/// ADR-0002 verification 3: cancel (empty preedit) then normal typing emits
/// only local edits; no full-document edit and no event for the cancellation.
#[gpui_kit::test]
fn cancel_then_typing_emits_only_local_edits(cx: &mut TestAppContext) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
        field.read(cx).input(window).commit_text("start", cx);
    })
    .unwrap();
    field.update(cx, |field, _| field.clear_events());

    cx.update_window(handle, |_, window, cx| {
        {
            let mut input = field.read(cx).input(window);
            input.compose_text(None, "nihao", None, cx);
            // Empty preedit cancels the composition.
            input.compose_text(None, "", None, cx);
            assert_eq!(input.marked_text_range(cx), None);
        }

        // Normal typing after the cancel.
        window.input("x", cx);
        assert_eq!(window.find(field.read(cx).id()).value(), Some("startx"));
    })
    .unwrap();

    let events = field.read_with(cx, |field, _| field.recorded_events());
    assert_eq!(
        events.len(),
        1,
        "only the typed keystroke emits; the cancellation emitted nothing"
    );
    let edits = events[0].edits();
    assert_eq!(edits.len(), 1, "typing emits one local edit");
    let edit = &edits[0].0;
    assert_eq!(
        (edit.start_byte, edit.old_end_byte, edit.new_end_byte),
        (5, 5, 6),
        "typed 'x' must be a pure local insert at the caret, not a \
         whole-document edit"
    );
}

/// ADR-0002 verification 4: an unmark-only commit emits exactly one change
/// retaining the preedit text (upstream #3965 semantics); unmark with no net
/// text change stays silent.
#[gpui_kit::test]
fn unmark_only_commit_emits_one_change_retaining_preedit_text(cx: &mut TestAppContext) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
    })
    .unwrap();
    field.update(cx, |field, _| field.clear_events());

    cx.update_window(handle, |_, window, cx| {
        {
            let mut input = field.read(cx).input(window);
            input.compose_text(None, "日本", None, cx);
            input.compose_text(None, "日本語", None, cx);
        }
        // unmark retains the composition text and reports it once.
        field.read(cx).input(window).unmark_text(cx);
        assert_eq!(window.find(field.read(cx).id()).value(), Some("日本語"));
    })
    .unwrap();

    let events = field.read_with(cx, |field, _| field.recorded_events());
    assert_eq!(events.len(), 1, "unmark emits exactly one change");
    let edits = events[0].edits();
    assert_eq!(edits.len(), 2, "both buffered preedit steps are flushed");

    let mut replayed = String::new();
    replay(&mut replayed, &events[0]);
    assert_eq!(replayed, "日本語");

    // Composing identical text over the same range nets to no change, so its
    // unmark must clear silently and emit nothing further.
    cx.update_window(handle, |_, window, cx| {
        {
            let mut input = field.read(cx).input(window);
            input.compose_text(Some(0..3), "日本語", None, cx);
            input.unmark_text(cx);
        }
        assert_eq!(window.find(field.read(cx).id()).value(), Some("日本語"));
    })
    .unwrap();
    let events_after = field.read_with(cx, |field, _| field.recorded_events());
    assert_eq!(
        events_after.len(),
        events.len(),
        "unmark without a text change emits nothing"
    );
}

/// ADR-0002 verification 5: undo/redo across a composition commit restores
/// the pre-composition text.
#[gpui_kit::test]
fn undo_redo_across_composition_commit_restores_pre_composition_text(cx: &mut TestAppContext) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
        {
            let mut input = field.read(cx).input(window);
            input.commit_text("first", cx);
            input.compose_text(None, "ni", None, cx);
            input.commit_text("你", cx);
        }
        assert_eq!(window.find(field.read(cx).id()).value(), Some("first你"));

        window.press(UNDO, cx);
        assert_eq!(
            window.find(field.read(cx).id()).value(),
            Some("first"),
            "undo must restore the pre-composition text"
        );

        window.press(REDO, cx);
        assert_eq!(
            window.find(field.read(cx).id()).value(),
            Some("first你"),
            "redo must reapply the committed composition"
        );
    })
    .unwrap();
}

/// ADR-0002 verification 6: `scroll_to_offset` after `render_frame` lands the
/// target offset in `visible_row_range()` without any row-height arithmetic;
/// before first layout it must not panic.
#[gpui_kit::test]
fn scroll_to_offset_after_render_lands_target_in_visible_row_range(cx: &mut TestAppContext) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
        // 200 uniform lines; each "L0000x\n" line is 7 bytes, so the target
        // offset of row 150 is exactly 150 * 7. No line-height arithmetic —
        // the patch delegates to the display-map reveal.
        field.update(cx, |field, cx| {
            field.textarea.update(cx, |state, cx| {
                let text: String = (0..200)
                    .map(|row| format!("L{row:04}x"))
                    .collect::<Vec<_>>()
                    .join("\n");
                state.set_value(text, window, cx);
            });
        });
        window.render_frame(cx);

        let before = field
            .read(cx)
            .textarea
            .read(cx)
            .visible_row_range()
            .unwrap();
        assert!(
            !before.contains(&150),
            "sanity: row 150 must be outside the initial viewport"
        );

        field.update(cx, |field, cx| {
            field
                .textarea
                .update(cx, |state, cx| state.scroll_to_offset(150 * 7, cx));
        });
        window.render_frame(cx);

        let visible = field
            .read(cx)
            .textarea
            .read(cx)
            .visible_row_range()
            .unwrap();
        assert!(
            visible.contains(&150),
            "scroll_to_offset must land row 150 in the visible row range"
        );
    })
    .unwrap();
}

/// ADR-0002 verification 6 (pre-layout half): calling `scroll_to_offset`
/// before any layout must be a no-op, not a panic.
#[gpui_kit::test]
fn scroll_to_offset_before_layout_does_not_panic(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window_handle, view) = open_window(cx, |window, cx| {
        // Created but never mounted, so it is never laid out.
        let textarea = cx.new(|cx| TextareaState::new(window, cx));
        cx.new(|_| Unmounted { textarea })
    });
    cx.update_window(window_handle.into(), |_, _, cx| {
        assert_eq!(view.read(cx).textarea.read(cx).visible_row_range(), None);
        view.update(cx, |view, cx| {
            view.textarea
                .update(cx, |state, cx| state.scroll_to_offset(42, cx));
        });
    })
    .unwrap();
}

/// ADR-0002 verification 7: `is_composing()` reflects open/cancelled
/// compositions across commit, cancel and unmark.
#[gpui_kit::test]
fn is_composing_tracks_open_and_closed_compositions(cx: &mut TestAppContext) {
    let (handle, field) = mount(cx);
    cx.update_window(handle, |_, window, cx| {
        window.click(field.read(cx).id(), cx);
        let composing =
            |field: &Entity<Field>, cx: &mut App| field.read(cx).textarea.read(cx).is_composing();
        assert!(!composing(&field, cx), "no composition at rest");

        {
            let mut input = field.read(cx).input(window);
            input.compose_text(None, "ni", None, cx);
            assert!(composing(&field, cx), "open preedit marks composing");

            // Empty preedit cancels the composition.
            input.compose_text(None, "", None, cx);
            assert!(!composing(&field, cx), "cancel closes the composition");

            input.compose_text(None, "ni", None, cx);
            assert!(composing(&field, cx), "reopened preedit marks composing");

            input.commit_text("你", cx);
            assert!(!composing(&field, cx), "commit closes the composition");

            input.compose_text(None, "ni", None, cx);
            assert!(composing(&field, cx), "third preedit marks composing");

            input.unmark_text(cx);
            assert!(!composing(&field, cx), "unmark closes the composition");
        }
    })
    .unwrap();
}
