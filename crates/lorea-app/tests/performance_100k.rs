//! Indicative performance probe for a 100k Chinese character chapter
//! (plan §14.3). Numbers are printed for the record; the final acceptance
//! measurement requires a release build on target hardware with real
//! scrolling and a real system IME.
//!
//! / 阶段 14.3 性能探针：10 万中文字符章节的加载与提交耗时。数字仅作记录，
//! 最终验收需在目标硬件上以 release 构建配合真实滚动与系统输入法测量。

use std::time::Instant;

use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Context, ElementId, ElementInputHandler, Entity, Point,
    Render, TestAppContext, Window, WindowBounds, WindowOptions,
    base::Root,
    component::input::{Editor, EditorState},
    div,
    prelude::*,
    px, size,
    test::{TestInput, TestWindowExt},
};

const TARGET_CHARS: usize = 100_000;

fn document() -> String {
    let paragraph = "雪落在黄昏时分落下来，落在旧城的青瓦上。林舟站在檐下，听着更夫敲梆，三更了。\
                     他想起云城学院的灯，想起师父说过的话，想起那年冬天埋下的剑。\
                     城南的桥断了三年，没有人修，也没有人再提起。🎵";
    let unit = paragraph.chars().count();
    let repeats = TARGET_CHARS.div_ceil(unit);
    paragraph.repeat(repeats)
}

struct Chapter {
    editor: Entity<EditorState>,
}

impl Chapter {
    fn new(text: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .soft_wrap(true)
                .auto_close(false)
                .smart_indent(false)
                .indent_guides(false)
                .line_number(false)
                .folding(false)
                .searchable(true)
                .default_value(text)
        });
        Self { editor }
    }

    fn id(&self) -> ElementId {
        // The Editor element registers its inner input state under "input".
        ("input", self.editor.entity_id()).into()
    }

    /// Protocol bridge to the rendered control, mirroring the ADR tests.
    fn input<'a>(&self, window: &'a mut Window) -> TestInput<'a> {
        let bounds = window.find(self.id()).bounds();
        TestInput::new(
            ElementInputHandler::new(bounds, self.editor.clone()),
            window,
        )
    }
}

impl Render for Chapter {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(Editor::new(&self.editor).h(px(600.)).into_any_element())
    }
}

fn mount(cx: &mut TestAppContext, text: String) -> (AnyWindowHandle, Entity<Chapter>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(900.), px(700.)),
        };
        let load_start = Instant::now();
        let (window, chapter) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| Chapter::new(text, window, cx)),
        )
        .expect("open test window");
        let load_elapsed = load_start.elapsed();
        println!("load incl. EditorState::new with 100k chars: {load_elapsed:?}");
        (
            window.downcast::<Root>().expect("Base Root").into(),
            chapter,
        )
    })
}

#[gpui_kit::test]
fn load_and_commit_latency_on_100k_chapter(cx: &mut TestAppContext) {
    let (handle, chapter) = mount(cx, document());

    cx.update_window(handle, |_, window, cx| {
        let first_frame = Instant::now();
        window.render_frame(cx);
        println!(
            "first rendered frame after load: {:?}",
            first_frame.elapsed()
        );
        window.click(chapter.read(cx).id(), cx);

        // Sequential short commits, each followed by a rendered frame: the
        // "input commit to next visible update" budget in §14.3.
        let mut durations = Vec::new();
        for round in 0..20 {
            let start = Instant::now();
            chapter
                .read(cx)
                .input(window)
                .commit_text(&format!("林舟写下第{round}行。"), cx);
            durations.push(start.elapsed());
        }
        let mean = durations.iter().sum::<std::time::Duration>() / durations.len() as u32;
        let max = durations.iter().max().expect("nonempty");
        println!("20 short commits on 100k chars: mean {mean:?}, max {max:?}");

        // One large paste near the end of the document (char-safe prefix).
        let paste_text: String = document().chars().take(1365).collect();
        let paste_start = Instant::now();
        chapter.read(cx).input(window).commit_text(&paste_text, cx);
        println!("4 KB paste commit: {:?}", paste_start.elapsed());

        let chars = chapter.read(cx).editor.read(cx).text().chars().count();
        assert!(chars > TARGET_CHARS, "text must remain intact, got {chars}");
    })
    .unwrap();
}
