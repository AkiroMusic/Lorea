//! Editor adapter pipeline (task item 8): drive the real InputHandler protocol
//! through gpui-kit's `TestInput` against a mounted prose editor, with the
//! adapter wired to a real `Store` in a temp directory. Covers typing,
//! composition commits, undo, desync handling and the autosave policy.
//!
//! / 编辑器适配管线：用 TestInput 驱动真实 InputHandler 协议，适配器接真实存储。
//! 覆盖普通输入、组合提交、撤销、desync 与自动保存策略。

use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Bounds, Context, ElementInputHandler, Entity, InputHandler,
    InteractiveElement as _, IntoElement, ParentElement as _, Point, Render, Styled as _,
    Subscription, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions,
    base::Root,
    component::input::InputEditsEvent,
    component::{Sizable as _, StyledExt as _, button::Button},
    div, px, size,
    test::{TestInput, TestWindowExt},
};

use lorea_app::editor_adapter::{AdapterFailure, AutosavePolicy, ChapterAdapter, SaveStatus};
use lorea_core::{AnchorPurpose, AnchorStatus};
use lorea_store::{ExpectedRevision, PersistedDocument, Store, StoredAnchor};
use uuid::Uuid;

/// A mounted prose editor + adapter + store, mirroring the ADR-0002 harness.
/// / 挂载的正文编辑器 + 适配器 + 存储；结构与 ADR-0002 挂具一致。
struct Harness {
    adapter: ChapterAdapter,
    store: Store,
    _sub: Subscription,
}

impl Harness {
    fn new(window: &mut Window, cx: &mut Context<Self>, mut store: Store) -> Self {
        store
            .create_chapter("ch-1", "Chapter One", "doc-1")
            .unwrap();
        Self::attach(window, cx, store)
    }

    /// Wires an adapter + subscription to a store whose `doc-1` row already
    /// exists (used by the anchor round-trip tests that pre-seed anchors).
    /// / 绑定已存在 doc-1 的存储（锚点 roundtrip 测试预先写入锚点）。
    fn attach(window: &mut Window, cx: &mut Context<Self>, mut store: Store) -> Self {
        let persisted = store.load("doc-1").unwrap();
        let adapter = ChapterAdapter::new("ch-1", "doc-1", "Chapter One", persisted, window, cx);
        // Same wiring the workbench uses: every editor batch folds into the
        // core document.
        let sub = cx.subscribe(
            &adapter.editor,
            |this: &mut Self,
             _: Entity<gpui_kit::component::input::EditorState>,
             event: &InputEditsEvent,
             _| {
                // Failures (e.g. the intentional desync test) are stamped on
                // the adapter as an error state and asserted there.
                let _ = this.adapter.handle_edits(event);
            },
        );
        Self {
            adapter,
            store,
            _sub: sub,
        }
    }

    /// Editor event handler used for explicit-range replacements in tests.
    /// / 测试中做显式区间替换的输入处理器。
    fn handler(&self, window: &mut Window) -> Box<dyn InputHandler> {
        Box::new(ElementInputHandler::new(
            window.find(self.id()).bounds(),
            self.adapter.editor.clone(),
        ))
    }

    /// Builds an adapter directly from a `persisted` snapshot without loading
    /// it back (used to feed the adapter a store would reject).
    /// / 直接用给定快照建适配器（喂给适配器一份 store 会拒绝的数据）。
    fn from_persisted(
        window: &mut Window,
        cx: &mut Context<Self>,
        store: Store,
        persisted: PersistedDocument,
    ) -> Self {
        let adapter =
            ChapterAdapter::new("ch-1", "doc-1", "Chapter One", Some(persisted), window, cx);
        let sub = cx.subscribe(
            &adapter.editor,
            |this: &mut Self,
             _: Entity<gpui_kit::component::input::EditorState>,
             event: &InputEditsEvent,
             _| {
                let _ = this.adapter.handle_edits(event);
            },
        );
        Self {
            adapter,
            store,
            _sub: sub,
        }
    }

    /// Flushes pending edits through the real store path.
    /// / 通过真实存储路径 flush。
    fn flush(&mut self) {
        self.adapter
            .persist(&mut self.store)
            .expect("flush must succeed");
    }

    fn stored_text(&mut self) -> Option<String> {
        self.store.load("doc-1").unwrap().map(|doc| doc.text)
    }

    fn id(&self) -> gpui_kit::ElementId {
        ("input", self.adapter.editor.entity_id()).into()
    }

    fn input<'a>(&self, window: &'a mut Window) -> TestInput<'a> {
        let bounds = window.find(self.id()).bounds();
        TestInput::new(
            ElementInputHandler::new(bounds, self.adapter.editor.clone()),
            window,
        )
    }
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // A mounted prose editor plus a decoy button; the harness addresses
        // the editor by its element id, proving it is the mounted one.
        div()
            .size_full()
            .v_flex()
            .child(Button::new("decoy").small().label("decoy"))
            .child(
                div()
                    .id("editor-slot")
                    .flex_1()
                    .child(self.adapter.editor_element().h(px(160.))),
            )
    }
}

fn open_store(tag: &str) -> (PathBuf, Store) {
    let dir = std::env::temp_dir().join(format!("lorea-app-adapter-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("data.sqlite3");
    let mut store = Store::open(&db).unwrap();
    store.create_project("proj-1", "Adapter Tests").unwrap();
    (dir, store)
}

fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (WindowHandle<Root>, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(800.), px(600.)),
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

/// Typed text folds into the core document (revision increases) and, after a
/// flush, the store returns the same text at an increasing persisted revision.
/// / 输入文本折算进 core（revision 递增），flush 后存储读回一致。
#[gpui_kit::test]
fn typed_text_reaches_core_and_store(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, store) = open_store("typed");
    let (handle, harness) = open_window(cx, |window, cx| {
        cx.new(|cx| Harness::new(window, cx, store))
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        harness.read(cx).input(window).commit_text("Hello 世界", cx);
        assert_eq!(
            window.find(harness.read(cx).id()).value(),
            Some("Hello 世界")
        );
    })
    .unwrap();

    // Core-side assertions after the event flush.
    let (revision, text, dirty) = harness.read_with(cx, |harness, _| {
        (
            harness.adapter.session_revision(),
            harness.adapter.text().to_owned(),
            harness.adapter.is_dirty(),
        )
    });
    assert_eq!(revision, 1, "one committed edit");
    assert_eq!(text, "Hello 世界");
    assert!(dirty, "unflushed edit leaves the adapter dirty");

    // Flush: store now holds the text; persisted revision advanced.
    harness.update(cx, |harness, _| harness.flush());
    harness.read_with(cx, |harness, _| {
        assert!(!harness.adapter.is_dirty());
        assert!(
            matches!(harness.adapter.save_status, SaveStatus::Saved),
            "acknowledged save shows Saved"
        );
    });

    // Store round-trip: the loaded text matches, revision 1 (0 + 1).
    let stored = harness.update(cx, |harness, _| harness.stored_text());
    assert_eq!(stored, Some("Hello 世界".to_owned()));
    let persisted_revision = harness.update(cx, |harness, _| {
        harness.store.load("doc-1").unwrap().unwrap().revision
    });
    assert_eq!(
        persisted_revision, 1,
        "store revision = persisted base + session"
    );

    // A second edit continues from the acknowledged revision.
    cx.update_window(handle.into(), |_, window, cx| {
        harness.read(cx).input(window).commit_text("!", cx);
    })
    .unwrap();
    harness.update(cx, |harness, _| harness.flush());
    let stored = harness.update(cx, |harness, _| harness.stored_text());
    assert_eq!(stored, Some("Hello 世界!".to_owned()));
    let persisted_revision = harness.update(cx, |harness, _| {
        harness.store.load("doc-1").unwrap().unwrap().revision
    });
    // Store revision = acknowledged base (1) + the second edit only (2),
    // not base + both session edits (which would double-count revision 1).
    // / 存储版本 = 已确认基数 1 + 第二次编辑后的增量 2，不重复累加第一次。
    assert_eq!(persisted_revision, 2);
}

/// A retryable store failure (read-only disk) must not stop folding: later
/// typing stays coherent, and a retry with the same expected revision commits
/// the newest text and clears the error.
/// / 可重试存储失败（只读盘）不得阻止折算：后续输入保持连贯，以同一期望版本
/// 重试可提交最新正文并清除错误。
#[gpui_kit::test]
fn retryable_save_failure_keeps_folding_and_recovers(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, store) = open_store("retry");
    let (handle, harness) = open_window(cx, |window, cx| {
        cx.new(|cx| Harness::new(window, cx, store))
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        harness.read(cx).input(window).commit_text("hello", cx);
    })
    .unwrap();

    // Simulate a failing disk: writes are rejected, reads still work.
    // / 模拟写盘失败：写入被拒，读取仍可用。
    harness.update(cx, |harness, _| {
        harness.store.set_query_only(true).unwrap();
        let Harness { adapter, store, .. } = harness;
        let failure = adapter
            .persist(store)
            .expect_err("the read-only store rejects the save");
        assert!(matches!(failure, AdapterFailure::Store(_)));
        assert!(failure.retryable(), "IO failures are retryable");
        assert!(adapter.is_dirty(), "dirty state is kept");
        assert!(matches!(adapter.save_status, SaveStatus::Failed(_)));
    });

    // Typing continues to fold while the adapter is in a retryable failure.
    // / 可重试失败期间输入继续折算。
    cx.update_window(handle.into(), |_, window, cx| {
        harness.read(cx).input(window).commit_text("!", cx);
    })
    .unwrap();
    harness.read_with(cx, |harness, _| {
        assert_eq!(harness.adapter.text(), "hello!");
        assert!(
            matches!(harness.adapter.failure, Some(AdapterFailure::Store(_))),
            "the retryable error is still surfaced"
        );
        assert!(harness.adapter.is_dirty());
    });

    // Cause removed: retry commits the newest text and clears the failure.
    // / 原因排除：重试提交最新正文并清除失败。
    harness.update(cx, |harness, _| {
        harness.store.set_query_only(false).unwrap();
        harness.flush();
        assert!(!harness.adapter.is_dirty());
        assert!(harness.adapter.failure.is_none());
        assert!(matches!(harness.adapter.save_status, SaveStatus::Saved));
    });
    let stored = harness.update(cx, |harness, _| {
        (
            harness.stored_text(),
            harness.store.load("doc-1").unwrap().unwrap().revision,
        )
    });
    assert_eq!(stored.0, Some("hello!".to_owned()));
    assert_eq!(stored.1, 2, "two folded edits, no double counting");
}

/// A composition commit folds the buffered preedit chain plus the commit edit;
/// the flush persists the composed text.
/// / 组合提交折算缓冲链与提交编辑；flush 后组合文本入库。
#[gpui_kit::test]
fn composition_commit_text_reaches_store(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, store) = open_store("composition");
    let (handle, harness) = open_window(cx, |window, cx| {
        cx.new(|cx| Harness::new(window, cx, store))
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        {
            let mut input = harness.read(cx).input(window);
            input.compose_text(None, "ni", None, cx);
            input.compose_text(None, "nihao", None, cx);
        }
        harness.read(cx).input(window).commit_text("你好", cx);
        assert_eq!(window.find(harness.read(cx).id()).value(), Some("你好"));
    })
    .unwrap();

    let (revision, text) = harness.read_with(cx, |harness, _| {
        (
            harness.adapter.session_revision(),
            harness.adapter.text().to_owned(),
        )
    });
    assert!(revision >= 1, "composition chain committed to core");
    assert_eq!(text, "你好", "composed text, not preedit");

    harness.update(cx, |harness, _| harness.flush());
    let stored = harness.update(cx, |harness, _| harness.stored_text());
    assert_eq!(stored, Some("你好".to_owned()));
}

/// Editor undo folds into the adapter (the undo edit is emitted like any
/// other), so the store converges to the undone text.
/// / 编辑器撤销同样折算进适配器，存储最终与撤销后的正文一致。
#[gpui_kit::test]
fn editor_undo_folds_into_core_and_store(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, store) = open_store("undo");
    let (handle, harness) = open_window(cx, |window, cx| {
        cx.new(|cx| Harness::new(window, cx, store))
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        harness.read(cx).input(window).commit_text("keep", cx);
    })
    .unwrap();
    harness.update(cx, |harness, _| harness.flush());

    cx.update_window(handle.into(), |_, window, cx| {
        harness.read(cx).input(window).commit_text(" goodbye", cx);
        assert_eq!(
            window.find(harness.read(cx).id()).value(),
            Some("keep goodbye")
        );
        // Consecutive typing commits coalesce into one undo transaction, so
        // a single undo reverts both inserts (kit undo semantics).
        window.press("ctrl-z", cx);
        assert_eq!(
            window.find(harness.read(cx).id()).value(),
            Some(""),
            "one undo reverts the coalesced typing transaction"
        );
    })
    .unwrap();

    // The undo reached the core document as a committed edit and the store
    // converges to the undone state after a flush.
    let text = harness.read_with(cx, |harness, _| harness.adapter.text().to_owned());
    assert_eq!(text, "", "undo folded into core");
    harness.update(cx, |harness, _| harness.flush());
    let stored = harness.update(cx, |harness, _| harness.stored_text());
    assert_eq!(stored, Some("".to_owned()));
}

/// A10: deleting the annotated text detaches the anchor; one editor undo
/// restores the text AND the pre-delete anchor state through the core history
/// transaction, not by guessing a new binding.
/// / A10：删除被批注正文使锚点失联；一次编辑器撤销经 core 历史事务同时恢复正文
/// 与删除前锚点状态，而不是猜测新绑定。
#[gpui_kit::test]
fn editor_undo_restores_detached_anchor_state(cx: &mut TestAppContext) {
    use lorea_core::AnchorId;

    cx.update(gpui_kit::init);
    let (_dir, store) = open_store("undo-anchor");
    let (handle, harness) = open_window(cx, |window, cx| {
        cx.new(|cx| Harness::new(window, cx, store))
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        harness
            .read(cx)
            .input(window)
            .commit_text("hello world", cx);
    })
    .unwrap();
    harness.update(cx, |harness, _| harness.flush());

    // Add an annotation anchor over "hello" at the current revision.
    // / 在当前版本为 "hello" 添加批注锚点。
    harness.update(cx, |harness, _| {
        let document = harness.adapter.core_document_mut();
        let revision = document.revision();
        document
            .add_anchor(
                AnchorId("annotation-1".into()),
                revision,
                AnchorPurpose::Annotation,
                0..5,
                0..document.text().len(),
            )
            .unwrap();
    });

    // Select all and delete: the anchor must become Detached (A10 setup).
    // / 全选删除：锚点失联（A10 准备）。
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    harness.read_with(cx, |harness, _| {
        let anchor = harness.adapter.anchors().next().expect("anchor kept");
        assert_eq!(anchor.state.status, AnchorStatus::Detached);
        assert_eq!(harness.adapter.text(), "");
    });

    // One editor undo restores text and the exact pre-delete anchor.
    // / 一次编辑器撤销恢复正文与删除前锚点。
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("ctrl-z", cx);
    })
    .unwrap();
    harness.read_with(cx, |harness, _| {
        assert!(
            harness.adapter.failure.is_none(),
            "undo replay failed: {:?}",
            harness.adapter.failure
        );
        assert_eq!(harness.adapter.text(), "hello world");
        assert!(
            harness.adapter.failure.is_none(),
            "history replay stays coherent: {:?}",
            harness.adapter.failure
        );
        let anchor = harness.adapter.anchors().next().expect("anchor kept");
        assert_eq!(
            anchor.state.status,
            AnchorStatus::Attached,
            "undo restored the attached anchor"
        );
        assert_eq!(anchor.state.range_utf8, 0..5);
        assert_eq!(anchor.quote, "hello");
    });

    // Redo detaches it again, and a second undo restores it: the mirror
    // tracks both stacks. / 重做再次失联，再次撤销又恢复：镜像双向跟踪。
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("ctrl-y", cx);
    })
    .unwrap();
    harness.read_with(cx, |harness, _| {
        assert_eq!(harness.adapter.text(), "");
        let anchor = harness.adapter.anchors().next().expect("anchor kept");
        assert_eq!(anchor.state.status, AnchorStatus::Detached);
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("ctrl-z", cx);
    })
    .unwrap();
    harness.read_with(cx, |harness, _| {
        assert_eq!(harness.adapter.text(), "hello world");
        let anchor = harness.adapter.anchors().next().expect("anchor kept");
        assert_eq!(anchor.state.status, AnchorStatus::Attached);
    });

    // The committed state persists with the anchor state restored.
    // / 提交后存储中的锚点状态同样恢复。
    harness.update(cx, |harness, _| harness.flush());
    let persisted = harness.update(cx, |harness, _| {
        harness.store.load("doc-1").unwrap().unwrap()
    });
    assert_eq!(persisted.text, "hello world");
    assert_eq!(persisted.anchors.len(), 1);
    assert_eq!(persisted.anchors[0].state, "Attached");
}

/// Desync: when the core document is mutated behind the adapter's back, the
/// next editor event produces a replay mismatch. The adapter must stop (error
/// state), keep the dirty flag, refuse further persistence and never rebuild.
/// / Desync：core 被绕过适配器修改后，适配器停止、保留脏状态并拒绝继续持久化。
#[gpui_kit::test]
fn desync_stops_persistence_and_surfaces_error(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, store) = open_store("desync");
    let (handle, harness) = open_window(cx, |window, cx| {
        cx.new(|cx| Harness::new(window, cx, store))
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        harness.read(cx).input(window).commit_text("abc", cx);
    })
    .unwrap();
    harness.update(cx, |harness, _| harness.flush());

    // Mutate the core document behind the adapter (test hook).
    harness.update(cx, |harness, _| {
        let document = harness.adapter.core_document_mut();
        document
            .apply_edit(lorea_core::TextEdit {
                document_id: lorea_core::DocumentId("doc-1".into()),
                base_revision: document.revision(),
                range_utf8: 3..3,
                inserted: "ZZZ".to_owned(),
                origin: lorea_core::EditOrigin::Input,
                undo_group: lorea_core::UndoGroupId("test-hook".into()),
            })
            .unwrap();
    });

    // The next editor event must trip the desync check (post-text mismatch).
    cx.update_window(handle.into(), |_, window, cx| {
        harness.read(cx).input(window).commit_text("d", cx);
        assert_eq!(window.find(harness.read(cx).id()).value(), Some("abcd"));
    })
    .unwrap();

    harness.read_with(cx, |harness, _| {
        assert!(
            matches!(
                harness.adapter.failure,
                Some(lorea_app::editor_adapter::AdapterFailure::Desync(_))
            ),
            "adapter recorded the desync"
        );
        assert!(
            matches!(
                harness.adapter.save_status,
                lorea_app::editor_adapter::SaveStatus::Failed(_)
            ),
            "status bar shows the failure"
        );
        // Note: on desync the adapter stops folding and refuses to persist
        // (the diverged edit is never saved); recovery is a user action, not
        // an automatic retry, per plan §7.2 / EDITOR-ADAPTER.md.
    });

    // Persistence is refused; the store keeps the last acknowledged text.
    let result = harness.update(cx, |harness, _| {
        harness.adapter.persist(&mut harness.store).is_err()
    });
    assert!(result, "persist must fail after desync");
    let stored = harness.update(cx, |harness, _| harness.stored_text());
    assert_eq!(stored, Some("abc".to_owned()), "no silent overwrite");
}

/// Autosave policy (pure): 500 ms debounce, 2 s force cap, cleared on flush.
/// / 自动保存策略（纯函数）：500ms 去抖、2s 强制上限，flush 后清空。
#[test]
fn autosave_policy_debounce_and_force() {
    use std::time::{Duration, Instant};

    let mut policy = AutosavePolicy::default();
    let start = Instant::now();
    assert!(!policy.due(start), "nothing pending");

    policy.record_edit(start);
    assert!(!policy.due(start + Duration::from_millis(499)));
    assert!(
        policy.due(start + Duration::from_millis(500)),
        "debounce reached"
    );

    policy.on_flushed();
    assert!(!policy.due(start + Duration::from_millis(1_000)), "cleared");

    // Continuous typing: debounce never fires, force cap does.
    let first = Instant::now();
    policy.record_edit(first);
    for ms in [100_u64, 400, 700, 1_000, 1_300, 1_600, 1_900] {
        policy.record_edit(first + Duration::from_millis(ms));
    }
    assert!(
        !policy.due(first + Duration::from_millis(1_900)),
        "no 500 ms idle while typing, under the cap"
    );
    assert!(
        policy.due(first + Duration::from_millis(2_000)),
        "force cap after 2 s of continuous typing"
    );
}

// ---------------------------------------------------------------------------
// Anchor round-trip (restore -> edit -> save -> reopen)
// ---------------------------------------------------------------------------

/// Seeded body text (20 bytes): "Hello " + "世界" + " foo bar".
/// / 种子正文（20 字节）。
const SEED_TEXT: &str = "Hello 世界 foo bar";

fn anchor(
    id: &str,
    start_byte: usize,
    end_byte: usize,
    quote: &str,
    state: &str,
    purpose: &str,
) -> StoredAnchor {
    StoredAnchor {
        id: id.into(),
        document_id: "doc-1".into(),
        revision: 1,
        start_byte,
        end_byte,
        quote: quote.into(),
        prefix: "Hello ".into(),
        suffix: " foo bar".into(),
        state: state.into(),
        purpose: purpose.into(),
    }
}

/// A store whose `doc-1` holds three anchors covering the meaningful states:
/// `Attached` (quote matches its range), `NeedsReview` (stale evidence quote)
/// and `Detached` (zero-width tombstone).
/// / 预置三个锚点的存储：Attached / NeedsReview / Detached。
fn seeded_store(tag: &str) -> (PathBuf, Store) {
    let (dir, mut store) = open_store(tag);
    store
        .create_chapter("ch-1", "Chapter One", "doc-1")
        .unwrap();
    store
        .save(
            &PersistedDocument {
                id: "doc-1".into(),
                revision: 1,
                text: SEED_TEXT.into(),
                anchors: vec![
                    anchor("anchor-A", 0, 5, "Hello", "Attached", "Annotation"),
                    anchor("anchor-B", 6, 12, "旧证据", "NeedsReview", "ExcerptSource"),
                    anchor("anchor-C", 6, 6, "旧", "Detached", "EntityName"),
                ],
            },
            ExpectedRevision::Exact(0),
        )
        .unwrap();
    (dir, store)
}

/// A persisted anchor by ID, for order-independent checks.
/// / 按 ID 取持久化锚点。
fn stored_anchor<'a>(document: &'a PersistedDocument, id: &str) -> &'a StoredAnchor {
    document
        .anchors
        .iter()
        .find(|anchor| anchor.id == id)
        .unwrap_or_else(|| panic!("missing anchor {id}"))
}

/// A mount that only holds a rebuilt adapter, to prove a snapshot reopens.
/// / 仅持有重建适配器的挂具，用于验证快照可重新打开。
struct AnchorView {
    adapter: ChapterAdapter,
}

impl Render for AnchorView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// Persisted anchors must survive the full loop: the adapter restores them
/// into the core document, an editor edit maps them, autosave writes every row
/// back, and reopening restores IDs, purposes, states, ranges and the immutable
/// evidence quotes. Before the fix, `ChapterAdapter::new` ignored
/// `persisted.anchors` and the next save deleted every anchor row.
/// / 锚点必须走完整闭环；修复前 new 忽略 anchors，下一次保存删除所有锚点。
#[gpui_kit::test]
fn persisted_anchors_survive_edit_save_and_reopen(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, store) = seeded_store("anchor-roundtrip");
    let (handle, harness) = open_window(cx, move |window, cx| {
        cx.new(|cx| Harness::attach(window, cx, store))
    });

    // Restore: all three anchors are live in the core document.
    harness.read_with(cx, |harness, _| {
        assert!(harness.adapter.failure.is_none(), "valid snapshot loads");
        assert_eq!(
            harness.adapter.anchors().count(),
            3,
            "persisted anchors restored"
        );
    });

    // Edit: insert one ASCII byte at the very start; every anchor shifts by one
    // and keeps its status.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        let mut handler = harness.read(cx).handler(window);
        handler.replace_text_in_range(Some(0..0), "X", window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    harness.read_with(cx, |harness, _| {
        assert!(
            harness.adapter.is_dirty(),
            "the edit must be pending a save"
        );
        let anchor = harness
            .adapter
            .anchors()
            .find(|anchor| anchor.id.0 == "anchor-A")
            .unwrap();
        assert_eq!(anchor.state.range_utf8, 1..6);
        assert_eq!(anchor.state.status, AnchorStatus::Attached);
    });

    // Save: the store holds the mapped ranges; the stale-evidence and detached
    // rows are written, not rejected or dropped.
    harness.update(cx, |harness, _| harness.flush());
    let saved = harness.update(cx, |harness, _| {
        harness.store.load("doc-1").unwrap().unwrap()
    });
    assert_eq!(saved.revision, 2, "one session edit on top of base 1");
    assert_eq!(saved.text, format!("X{SEED_TEXT}"));
    assert_eq!(saved.anchors.len(), 3, "every anchor row persisted");
    let a = stored_anchor(&saved, "anchor-A");
    assert_eq!(
        (a.start_byte, a.end_byte, a.quote.as_str()),
        (1, 6, "Hello")
    );
    assert_eq!(a.state, "Attached");
    assert_eq!(a.revision, saved.revision);
    let b = stored_anchor(&saved, "anchor-B");
    assert_eq!(
        (b.start_byte, b.end_byte, b.quote.as_str()),
        (7, 13, "旧证据")
    );
    assert_eq!(b.state, "NeedsReview");
    assert_eq!(b.purpose, "ExcerptSource");
    let c = stored_anchor(&saved, "anchor-C");
    assert_eq!((c.start_byte, c.end_byte, c.quote.as_str()), (7, 7, "旧"));
    assert_eq!(c.state, "Detached");
    assert_eq!(c.purpose, "EntityName");

    // Reopen: a fresh adapter restores all three anchors verbatim.
    let (_handle2, view) = open_window(cx, move |window, cx| {
        cx.new(|cx| AnchorView {
            adapter: ChapterAdapter::new("ch-1", "doc-1", "Chapter One", Some(saved), window, cx),
        })
    });
    view.read_with(cx, |view, _| {
        assert!(view.adapter.failure.is_none(), "reopened snapshot loads");
        let rows: Vec<(String, AnchorPurpose, AnchorStatus, Range<usize>, String)> = view
            .adapter
            .anchors()
            .map(|anchor| {
                (
                    anchor.id.0.clone(),
                    anchor.purpose,
                    anchor.state.status,
                    anchor.state.range_utf8.clone(),
                    anchor.quote.clone(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "anchor-A".into(),
                    AnchorPurpose::Annotation,
                    AnchorStatus::Attached,
                    1..6,
                    "Hello".into()
                ),
                (
                    "anchor-B".into(),
                    AnchorPurpose::ExcerptSource,
                    AnchorStatus::NeedsReview,
                    7..13,
                    "旧证据".into()
                ),
                (
                    "anchor-C".into(),
                    AnchorPurpose::EntityName,
                    AnchorStatus::Detached,
                    7..7,
                    "旧".into()
                ),
            ]
        );
    });
}

/// Invalid persisted anchors must fail loudly, not silently: an unknown enum
/// string or a structurally broken range puts the adapter in a `Load` failure
/// state with no partial restore, and both folding and saving stay blocked.
/// / 无效锚点必须显式失败：未知枚举或破坏性范围使适配器进入 Load 失败态。
#[gpui_kit::test]
fn invalid_persisted_anchor_enters_error_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    type AnchorCorruption = (&'static str, fn(&mut StoredAnchor));
    let breaks: Vec<AnchorCorruption> = vec![
        ("unknown status", |anchor| anchor.state = "Pinned".into()),
        ("unknown purpose", |anchor| {
            anchor.purpose = "Bookmark".into()
        }),
        ("attached quote drift", |anchor| {
            anchor.quote = "different".into()
        }),
        ("empty attached range", |anchor| {
            anchor.end_byte = anchor.start_byte
        }),
        ("nonzero detached range", |anchor| {
            anchor.state = "Detached".into();
            anchor.end_byte = 12;
        }),
    ];
    for (label, apply_break) in breaks {
        let (_dir, mut store) = seeded_store("anchor-invalid");
        let mut broken = store.load("doc-1").unwrap().unwrap();
        {
            let target = broken
                .anchors
                .iter_mut()
                .find(|anchor| anchor.id == "anchor-A")
                .unwrap();
            apply_break(target);
        }
        let (_handle, harness) = open_window(cx, move |window, cx| {
            cx.new(|cx| Harness::from_persisted(window, cx, store, broken))
        });
        harness.read_with(cx, |harness, _| {
            assert!(
                matches!(harness.adapter.failure, Some(AdapterFailure::Load(_))),
                "{label} must be reported as a Load failure"
            );
            assert!(
                matches!(&harness.adapter.save_status, SaveStatus::Failed(_)),
                "{label} must surface as Failed"
            );
            assert_eq!(
                harness.adapter.anchors().count(),
                0,
                "{label} must not partially restore"
            );
        });
        let (refused, after) = harness.update(cx, |harness, _| {
            let refused = harness.adapter.persist(&mut harness.store).is_err();
            (refused, harness.store.load("doc-1").unwrap().unwrap())
        });
        assert!(refused, "{label}: persist must refuse");
        assert_eq!(after.revision, 1, "{label}: store stays untouched");
        assert_eq!(after.anchors.len(), 3, "{label}: no partial overwrite");
    }
}

/// The Phase 0 spike stored lowercase enum strings. Opening such a chapter
/// must succeed (no silent drop), and the first autosave rewrites the rows in
/// the canonical PascalCase form — migration-on-write without data loss.
/// / spike 小写枚举行必须可打开且首次保存写回规范 PascalCase。
#[gpui_kit::test]
fn legacy_lowercase_anchors_migrate_on_write(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, mut store) = open_store("anchor-legacy");
    store
        .create_chapter("ch-1", "Chapter One", "doc-1")
        .unwrap();
    store
        .save(
            &PersistedDocument {
                id: "doc-1".into(),
                revision: 1,
                text: SEED_TEXT.into(),
                anchors: vec![
                    anchor("anchor-A", 0, 5, "Hello", "attached", "comment"),
                    anchor("anchor-C", 6, 6, "旧", "detached", "entityname"),
                ],
            },
            ExpectedRevision::Exact(0),
        )
        .unwrap();
    let (handle, harness) = open_window(cx, move |window, cx| {
        cx.new(|cx| Harness::attach(window, cx, store))
    });

    harness.read_with(cx, |harness, _| {
        assert_eq!(harness.adapter.failure, None, "legacy rows must load");
        let rows: Vec<_> = harness
            .adapter
            .anchors()
            .map(|anchor| (anchor.id.0.clone(), anchor.state.status, anchor.purpose))
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "anchor-A".into(),
                    AnchorStatus::Attached,
                    AnchorPurpose::Annotation
                ),
                (
                    "anchor-C".into(),
                    AnchorStatus::Detached,
                    AnchorPurpose::EntityName
                ),
            ]
        );
    });

    // Fold one edit so autosave has something to rewrite, then save.
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(harness.read(cx).id(), cx);
        let mut handler = harness.read(cx).handler(window);
        handler.replace_text_in_range(Some(0..0), "X", window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    harness.update(cx, |harness, _| harness.flush());
    let saved = harness.update(cx, |harness, _| {
        harness.store.load("doc-1").unwrap().unwrap()
    });
    assert_eq!(stored_anchor(&saved, "anchor-A").state, "Attached");
    assert_eq!(stored_anchor(&saved, "anchor-A").purpose, "Annotation");
    assert_eq!(stored_anchor(&saved, "anchor-C").state, "Detached");
    assert_eq!(stored_anchor(&saved, "anchor-C").purpose, "EntityName");
}
