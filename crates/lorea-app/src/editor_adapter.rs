//! Editor adapter per `docs/EDITOR-ADAPTER.md`: folds gpui-kit `InputEditsEvent`
//! batches into `lorea_core::Document` edits, gates on composition state, and
//! persists through `lorea_store::Store` with exact-revision checks.
//!
//! One [`ChapterAdapter`] mirrors one chapter: the editor's Rope is the only
//! live text source, the core document replays every committed edit (history
//! and anchor authority), and the store receives merged snapshots under the
//! autosave protocol (500 ms debounce / 2 s force, single writer path).
//!
//! / 按 EDITOR-ADAPTER.md 实现：把 gpui-kit 的编辑事件折算进 lorea-core 文档事务，
//! 以组合态门控，经 lorea-store 以精确 revision 持久化；自动保存 500ms 去抖 / 2s 强制。

use std::ops::Range;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui_kit::App;
use gpui_kit::AppContext as _;
use gpui_kit::base::input::EditKind;
use gpui_kit::component::input::{
    Editor as EditorElement, EditorState, InputEditsEvent, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle,
};
use gpui_kit::{Entity, EntityInputHandler as _, Hsla, Window};
use lorea_core::{
    Anchor, AnchorId, AnchorPurpose, AnchorState, AnchorStatus, Document, DocumentId, EditOrigin,
    TextEdit, UndoGroupId,
};
use lorea_store::{ExpectedRevision, PersistedDocument, Store, StoredAnchor};

use crate::store_worker::{SaveFailure, SaveFailureKind, SaveWorker};

/// Autosave debounce target per plan §7.1.
/// / 计划 §7.1 的保存去抖目标。
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

/// Force cap: when typing never pauses this long, save anyway.
/// / 强制上限：持续输入达到该时长也提交最新 revision。
pub const SAVE_FORCE: Duration = Duration::from_millis(2_000);

// ---------------------------------------------------------------------------
// Autosave policy (pure, unit-testable)
// ---------------------------------------------------------------------------

/// Debounce/force decision state for one dirty document.
/// / 单个脏文档的去抖/强制判定状态。
#[derive(Debug, Clone, Default)]
pub struct AutosavePolicy {
    /// Instant of the most recent edit that has not been flushed yet.
    last_edit: Option<Instant>,
    /// Instant the current pending series began.
    first_pending: Option<Instant>,
}

impl AutosavePolicy {
    /// Records an edit at `now`; keeps the series start when already pending.
    /// 在 now 记录一次编辑；已在等待时保留序列起点。
    pub fn record_edit(&mut self, now: Instant) {
        if self.first_pending.is_none() {
            self.first_pending = Some(now);
        }
        self.last_edit = Some(now);
    }

    /// Called when autosave stops tracking the pending series: after a
    /// successful flush, once a snapshot is owned by the save worker, when a
    /// non-retryable failure consumed the attempt, or on a lifecycle flush
    /// (close / quit / switch).
    /// 自动保存停止跟踪待保存序列时调用：刷新成功、快照已交由保存 worker、
    /// 不可重试失败已消费本次尝试，或生命周期冲刷（关窗 / 退出 / 切换）。
    pub fn on_flushed(&mut self) {
        self.last_edit = None;
        self.first_pending = None;
    }

    /// Called when a flush failed with a retryable error: re-arms the pending
    /// series so the autosave tick retries after the debounce window instead
    /// of silently dropping the pending edits.
    /// 刷新因可重试错误失败时调用：重新武装待保存序列，让自动保存在去抖窗口
    /// 后重试，而不是静默丢弃待存内容。
    pub fn on_save_failed(&mut self, now: Instant) {
        self.first_pending = Some(now);
        self.last_edit = Some(now);
    }

    /// Whether a flush is due: the editor has been idle for the debounce
    /// window, or the force cap has elapsed since the first pending edit.
    /// 是否到达保存时机：静默满去抖窗口，或距首个待保存编辑满强制上限。
    pub fn due(&self, now: Instant) -> bool {
        let Some(last_edit) = self.last_edit else {
            return false;
        };
        let first = self.first_pending.unwrap_or(last_edit);
        now.duration_since(last_edit) >= SAVE_DEBOUNCE || now.duration_since(first) >= SAVE_FORCE
    }

    /// Whether anything is waiting to be saved.
    /// / 是否有待保存内容。
    pub fn is_pending(&self) -> bool {
        self.last_edit.is_some()
    }

    /// Time until the next automatic save: the smaller of the debounce window
    /// and the force cap. `None` when nothing is pending. The status bar shows
    /// this as a quiet countdown instead of a popup.
    /// / 距下一次自动保存的时间：去抖窗口与强制上限取较小者；无待保存内容时
    /// 为 None。状态栏以安静倒计时展示，不弹窗。
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        let last_edit = self.last_edit?;
        let first_pending = self.first_pending.unwrap_or(last_edit);
        let debounce_left = SAVE_DEBOUNCE.saturating_sub(now.duration_since(last_edit));
        let force_left = SAVE_FORCE.saturating_sub(now.duration_since(first_pending));
        Some(debounce_left.min(force_left))
    }
}

// ---------------------------------------------------------------------------
// Adapter failure and save status
// ---------------------------------------------------------------------------

/// Why the adapter stopped. Desync means the editor and core text disagree:
/// persistence must not continue on guesses (plan §7.2 error stance).
/// `/ 适配器停止原因。Desync 表示编辑器与 core 正文不一致：不得猜测重建。
/// Store is a retryable write failure (disk full, busy, IO): edits stay
/// coherent and folding continues, so a later retry can commit them.
/// Conflict is a revision disagreement with the stored document: folding
/// continues for rescue, but saving stays blocked until explicitly resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterFailure {
    /// Persisted anchors could not be restored safely.
    Load(String),
    /// Core rejected an edit: the replay chain diverged from the editor.
    Desync(String),
    /// The store's persisted revision no longer matches ours.
    Conflict(String),
    /// A retryable store write failure (IO, busy, disk full).
    Store(String),
}

impl AdapterFailure {
    /// Errors that make further editor-to-core folding unsafe. Store and
    /// conflict failures keep the in-memory editor usable.
    /// 使编辑器到 core 折算不再安全的错误；存储与冲突失败仍可继续编辑。
    pub fn blocks_editing(&self) -> bool {
        matches!(self, Self::Load(_) | Self::Desync(_))
    }

    /// Whether a later `persist` may retry without changing the expected
    /// revision. Conflicts are never retried silently.
    /// 是否允许之后以同一期望版本重试；冲突绝不静默重试。
    pub fn retryable(&self) -> bool {
        matches!(self, Self::Store(_))
    }

    /// Classifies a store error: revision disagreements become `Conflict`,
    /// everything else stays retryable.
    /// 将存储错误分类：版本不一致为 Conflict，其余可重试。
    pub fn classify_store(error: &lorea_store::StoreError) -> Self {
        match error {
            lorea_store::StoreError::RevisionConflict { .. } => Self::Conflict(error.to_string()),
            _ => Self::Store(error.to_string()),
        }
    }
}

impl std::fmt::Display for AdapterFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(reason) => write!(f, "load failed: {reason}"),
            Self::Desync(reason) => write!(f, "editor desync: {reason}"),
            Self::Conflict(reason) => write!(f, "save blocked: {reason}"),
            Self::Store(reason) => write!(f, "save failed: {reason}"),
        }
    }
}

/// Status bar save states per plan §7.1.
/// / 计划 §7.1 的状态栏保存状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStatus {
    /// Edits exist that the store has not acknowledged.
    Unsaved,
    /// A save transaction is in progress (no worker thread in v1, transient).
    Saving,
    /// The store committed the transaction (acknowledged).
    Saved,
    /// The last save failed; dirty state is kept for recovery.
    Failed(String),
}

// ---------------------------------------------------------------------------
// Chapter adapter
// ---------------------------------------------------------------------------

/// One save currently owned by the storage worker. The snapshot revision is
/// the core revision the payload was built from; the store revision is the
/// strictly increasing target it will commit as.
/// / 存储 worker 正在处理的一次保存：快照版本为构建载荷时的 core 版本，存储版本
/// 为将提交的严格递增目标。
struct InFlightSave {
    reply: Receiver<Result<(), SaveFailure>>,
    snapshot_revision: u64,
    new_revision: u64,
}

/// Per-chapter cached adapter state: editor entity, core document and the
/// persisted revision the store last acknowledged.
/// / 每章缓存的适配状态：编辑器实体、core 文档与最近持久化的 revision。
pub struct ChapterAdapter {
    /// Owning chapter row ID (UUID string).
    pub chapter_id: String,
    /// The chapter's body document ID.
    pub document_id: String,
    /// Title mirror for the UI; the database row stays authoritative.
    pub title: String,
    /// The prose editor state; its Rope is the only live text source.
    pub editor: Entity<EditorState>,
    /// Core-side replay of every committed edit (history + anchor authority).
    document: Document,
    /// Revision the store last acknowledged (`Exact` precondition base).
    persisted_revision: u64,
    /// Core session revision at the last acknowledged save; the next store
    /// revision is `persisted_revision + (current - this)`, so successive
    /// saves in one session never re-count already acknowledged edits.
    /// / 最近一次确认保存时的 core 会话版本；下一次存储版本按增量计算，
    /// 同一会话多次保存不会重复累加已确认的编辑。
    session_saved_revision: u64,
    /// Whether the core document holds unacknowledged edits.
    dirty: bool,
    /// Save pipeline status surfaced to the status bar.
    pub save_status: SaveStatus,
    /// Once set, the adapter stops folding and persisting (error state).
    pub failure: Option<AdapterFailure>,
    /// Save currently owned by the storage worker, if any.
    in_flight: Option<InFlightSave>,
    /// Origin to attach to the next event batch (paste hook, unmark flush).
    pending_origin: Option<EditOrigin>,
    /// Sequence counter for core undo-group IDs.
    undo_group_seq: u64,
    /// Core undo group currently owned by one engine undo transaction. A
    /// coalesced typing run keeps its transaction id across event batches, so
    /// every batch appends to the same core group and one editor undo pops
    /// exactly one core group. `/ 当前归属某个引擎撤销事务的 core 撤销组。
    /// 连续输入合并期间事务 ID 跨批稳定，因此同一组累积多批，单次编辑器撤销
    /// 恰好弹出对应的一组。
    current_group: Option<(u64, UndoGroupId)>,
    /// Engine transaction ids mirroring core's undo and redo stacks in order.
    /// `/ 与 core 撤销/重做栈顺序一致的引擎事务 ID 镜像。
    engine_undo_order: Vec<u64>,
    engine_redo_order: Vec<u64>,
    /// Annotation highlight collection owned by this adapter. Its ranges track
    /// edits automatically; the workbench replaces the set when annotations
    /// change. / 本适配器的批注高亮集合；范围随编辑自动跟踪，批注变化时由
    /// 工作台整体替换。
    highlight_collection: Option<RangeDecorationCollection>,
    /// Explicit entity-link frames, tracked separately from note fills.
    /// / 显式实体链接边框，与批注填充分开跟踪。
    link_collection: Option<RangeDecorationCollection>,
}

impl ChapterAdapter {
    /// Builds the prose editor configuration required by EDITOR-ADAPTER.md:
    /// no line numbers / folding / auto-close / smart indent / indent guides,
    /// soft wrap on, no language, searchable on.
    /// 按 EDITOR-ADAPTER.md 配置正文编辑器；表单类输入使用普通 InputState。
    pub fn create_editor_state(window: &mut Window, cx: &mut App) -> Entity<EditorState> {
        cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .auto_close(false)
                .smart_indent(false)
                .indent_guides(false)
                .soft_wrap(true)
                .searchable(true)
        })
    }

    /// Creates an adapter for `row`. `persisted` is the store snapshot (or
    /// `None` for a document row the store has not yet written — the store
    /// seeds revision 0 rows, so `None` still means persisted revision 0).
    /// 为章节行创建适配器；persisted 为库内快照。
    pub fn new(
        chapter_id: &str,
        document_id: &str,
        title: &str,
        persisted: Option<PersistedDocument>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let editor = Self::create_editor_state(window, cx);
        let (text, persisted_revision) = match &persisted {
            Some(document) => (document.text.clone(), document.revision),
            None => (String::new(), 0),
        };
        // Loading text is not a user edit: `set_value` emits no events.
        editor.update(cx, |state, cx| {
            state.set_value(text.as_str(), window, cx);
        });
        let mut document = Document::new(DocumentId(document_id.to_owned()), text);
        let failure = persisted
            .as_ref()
            .and_then(|persisted| restore_anchors(&mut document, persisted).err());
        let save_status = match &failure {
            Some(failure) => SaveStatus::Failed(failure.to_string()),
            None => SaveStatus::Saved,
        };
        Self {
            chapter_id: chapter_id.to_owned(),
            document_id: document_id.to_owned(),
            title: title.to_owned(),
            editor,
            document,
            persisted_revision,
            session_saved_revision: 0,
            dirty: false,
            save_status,
            failure,
            in_flight: None,
            pending_origin: None,
            undo_group_seq: 0,
            current_group: None,
            engine_undo_order: Vec::new(),
            engine_redo_order: Vec::new(),
            highlight_collection: None,
            link_collection: None,
        }
    }

    /// The core document text after every folded edit so far.
    /// / 已折算全部编辑后的 core 正文。
    pub fn text(&self) -> &str {
        self.document.text()
    }

    /// The core session revision (resets per session; undo stack is
    /// session-local by plan §3.3).
    /// / core 会话 revision（按计划 §3.3 撤销栈仅本次会话有效）。
    pub fn session_revision(&self) -> u64 {
        self.document.revision()
    }

    /// Whether any edit has not been acknowledged by the store.
    /// / 是否存在未被存储层确认的编辑。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Non-whitespace character count (plan §3.3 word-count rule).
    /// / 非空白字符数（计划 §3.3 的字数口径）。
    pub fn word_count(&self) -> usize {
        word_count(self.document.text())
    }

    /// Sets the origin attached to the next event batch. Used by the paste
    /// hook (`Paste`) and the chapter-switch unmark flush (`ImeCommit`).
    /// 为下一个事件批次设置来源；粘贴钩子与切章 unmark 刷新使用。
    pub fn set_pending_origin(&mut self, origin: EditOrigin) {
        self.pending_origin = Some(origin);
    }

    /// Test hook: direct access to the core document, e.g. to force a desync.
    /// / 测试钩子：直接访问 core 文档（例如人为制造 desync）。
    #[doc(hidden)]
    pub fn core_document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// Test hook: read the core document's live anchors (round-trip checks).
    /// / 测试钩子：读取 core 文档当前锚点（roundtrip 校验）。
    #[doc(hidden)]
    pub fn anchors(&self) -> impl Iterator<Item = &lorea_core::Anchor> {
        self.document.anchors()
    }

    /// Folds one `InputEditsEvent` batch into the core document. Each
    /// `(InputEdit, Rope)` entry describes a replacement relative to the
    /// previous entry's pre-text; the attached Rope is the post-text, which
    /// the adapter verifies after replaying (desync check). Undo/redo batches
    /// are applied as core history transactions (anchor states restored), not
    /// as brand-new forward edits. `/ 将一个事件批次折算进 core 文档并逐条校验
    /// post-text；撤销/重做批次按 core 历史事务处理（恢复锚点状态），不再当作
    /// 新的正向编辑。
    pub fn handle_edits(&mut self, event: &InputEditsEvent) -> Result<(), AdapterFailure> {
        if let Some(failure) = &self.failure
            && failure.blocks_editing()
        {
            return Err(failure.clone());
        }
        if event.edits().is_empty() {
            return Ok(());
        }
        if event.kind() != EditKind::Input {
            return self.handle_history_edit(event);
        }
        let undo_group = self.core_group_for(event.transaction_id());
        for (edit, after) in event.edits() {
            let inserted = after.slice(edit.start_byte..edit.new_end_byte).to_string();
            let origin = self.pending_origin.take().unwrap_or(EditOrigin::Input);
            let text_edit = TextEdit {
                document_id: DocumentId(self.document_id.clone()),
                base_revision: self.document.revision(),
                range_utf8: edit.start_byte..edit.old_end_byte,
                inserted,
                origin,
                undo_group: undo_group.clone(),
            };
            if let Err(error) = self.document.apply_edit(text_edit) {
                return Err(self.fail_desync(format!(
                    "core rejected an editor edit ({error}); persistence stopped"
                )));
            }
            // The attached Rope is the exact post-edit text; anything else is
            // a replay divergence and must stop persistence (never rebuild).
            let expected = after.to_string();
            if self.document.text() != expected.as_str() {
                return Err(self.fail_desync(
                    "replayed document text diverged from the editor snapshot; \
                     persistence stopped"
                        .to_owned(),
                ));
            }
        }
        self.dirty = true;
        // A retryable failure or a conflict keeps its visible error; a clean
        // session just shows Unsaved. / 可重试失败与冲突保留错误显示。
        if self.failure.is_none() {
            self.save_status = SaveStatus::Unsaved;
        }
        Ok(())
    }

    /// Returns the core undo group for an engine transaction. Consecutive
    /// batches of the same coalesced typing transaction share one group, so a
    /// single editor undo reverses exactly the core group it belongs to.
    /// `/ 返回引擎事务对应的 core 撤销组；连续输入合并的多个批次共用一组，
    /// 单次编辑器撤销恰好回退对应组。
    fn core_group_for(&mut self, transaction_id: u64) -> UndoGroupId {
        if transaction_id != 0
            && let Some((current, group)) = &self.current_group
            && *current == transaction_id
        {
            return group.clone();
        }
        self.undo_group_seq += 1;
        let group = UndoGroupId(format!(
            "editor:{}:{}",
            self.document_id, self.undo_group_seq
        ));
        // A new edit branch clears redo on both the engine and core sides.
        // / 新编辑分支在引擎与 core 两侧都清空重做。
        self.engine_redo_order.clear();
        if transaction_id != 0 {
            self.current_group = Some((transaction_id, group.clone()));
            self.engine_undo_order.push(transaction_id);
        } else {
            self.current_group = None;
        }
        group
    }

    /// Applies an editor undo/redo as the matching core history transaction and
    /// verifies the resulting text. The mirror keeps engine transaction ids in
    /// exactly the order core can pop them; a mismatch is a desync, never a
    /// guess. `/ 把编辑器撤销/重做作为对应的 core 历史事务应用并校验结果正文。
    /// 镜像保持引擎事务 ID 与 core 可弹顺序完全一致；不匹配即失配，绝不猜测。
    fn handle_history_edit(&mut self, event: &InputEditsEvent) -> Result<(), AdapterFailure> {
        let transaction_id = event.transaction_id();
        let undo = event.kind() == EditKind::Undo;
        let expected = if undo {
            self.engine_undo_order.pop()
        } else {
            self.engine_redo_order.pop()
        };
        if expected != Some(transaction_id) {
            if let Some(id) = expected {
                if undo {
                    self.engine_undo_order.push(id);
                } else {
                    self.engine_redo_order.push(id);
                }
            }
            return Err(self.fail_desync(format!(
                "editor {} transaction {transaction_id} does not match the core history mirror",
                if undo { "undo" } else { "redo" }
            )));
        }
        let base_revision = self.document.revision();
        let replayed = if undo {
            self.document.undo(base_revision)
        } else {
            self.document.redo(base_revision)
        };
        match replayed {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(self.fail_desync(format!(
                    "core has no undo group for editor {} transaction {transaction_id}",
                    if undo { "undo" } else { "redo" }
                )));
            }
            Err(error) => {
                return Err(self.fail_desync(format!(
                    "core rejected editor history replay ({error}); persistence stopped"
                )));
            }
        }
        if undo {
            self.engine_redo_order.push(transaction_id);
        } else {
            self.engine_undo_order.push(transaction_id);
        }
        self.current_group = None;
        if let Some((_, after)) = event.edits().last() {
            let expected = after.to_string();
            if self.document.text() != expected.as_str() {
                return Err(self.fail_desync(
                    "history replay text diverged from the editor snapshot; persistence stopped"
                        .to_owned(),
                ));
            }
        }
        self.dirty = true;
        if self.failure.is_none() {
            self.save_status = SaveStatus::Unsaved;
        }
        Ok(())
    }

    fn fail_desync(&mut self, reason: String) -> AdapterFailure {
        let failure = AdapterFailure::Desync(reason);
        self.failure = Some(failure.clone());
        self.save_status = SaveStatus::Failed(failure.to_string());
        failure
    }

    /// Reads the editor cursor as a UTF-8 byte offset into the document text.
    /// / 以 UTF-8 字节偏移读取编辑器光标。
    pub fn cursor_byte_offset(&self, cx: &App) -> Option<usize> {
        let offset = self.editor.read(cx).selected_range().start;
        Some(offset.min(self.document.text().len()))
    }

    /// The author-visible editor text. Unlike [`Self::text`] (the core replay),
    /// this reads the live Rope, so it stays correct after an adapter failure
    /// or desync. Rescue copies and recovery snapshots must use this source.
    /// / 作者可见的编辑器正文。不同于 core 回放，它读取实时 Rope，适配器失败或
    /// 失配后仍然正确；恢复副本与恢复快照必须使用该来源。
    pub fn editor_text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_string()
    }

    /// Captures the recovery snapshot while persistence is unhealthy. Contains
    /// the editor text, the document/revision identity, UTC time and whether
    /// an IME composition is still pending. Reading does not end composition.
    /// / 在持久化异常时捕获恢复快照：编辑器正文、文档与版本身份、UTC 时间及是否
    /// 仍有组合输入；读取本身不结束组合态。
    pub fn recovery_snapshot(&self, cx: &App) -> RecoverySnapshot {
        RecoverySnapshot {
            document_id: self.document_id.clone(),
            title: self.title.clone(),
            persisted_revision: self.persisted_revision,
            session_revision: self.document.revision(),
            captured_at_utc: chrono::Utc::now()
                .format("%Y-%m-%d %H:%M:%S UTC")
                .to_string(),
            editor_text: self.editor_text(cx),
            core_text: self.document.text().to_owned(),
            composition_pending: self.editor.read(cx).is_composing(),
        }
    }

    /// Moves the editor cursor to `offset` (UTF-8 bytes), floored to the
    /// nearest character boundary so a stale saved offset never splits a
    /// character. Does not steal keyboard focus.
    /// / 把编辑器光标移到 offset（UTF-8 字节），下取整到最近字符边界——过期的
    /// 保存偏移绝不劈开字符；不抢占键盘焦点。
    pub fn set_cursor_byte_offset(&self, offset: usize, _window: &mut Window, cx: &mut App) {
        let text = self.document.text();
        let mut target = offset.min(text.len());
        while target > 0 && !text.is_char_boundary(target) {
            target -= 1;
        }
        self.editor
            .update(cx, |state, cx| state.set_selected_range(target..target, cx));
    }

    /// Builds the store payload for `revision`: the merged document snapshot
    /// with all anchor rows stamped at that revision.
    /// 构建指定 revision 的持久化载荷。
    fn build_persisted(&self, revision: u64) -> PersistedDocument {
        PersistedDocument {
            id: self.document_id.clone(),
            revision,
            text: self.document.text().to_owned(),
            anchors: self
                .document
                .anchors()
                .map(|anchor| StoredAnchor {
                    id: anchor.id.0.clone(),
                    document_id: anchor.document_id.0.clone(),
                    revision,
                    start_byte: anchor.state.range_utf8.start,
                    end_byte: anchor.state.range_utf8.end,
                    quote: anchor.quote.clone(),
                    prefix: anchor.prefix.clone(),
                    suffix: anchor.suffix.clone(),
                    state: format!("{:?}", anchor.state.status),
                    purpose: format!("{:?}", anchor.purpose),
                })
                .collect(),
        }
    }

    /// Persists the pending edits: `store.save(payload, Exact(persisted_revision))`,
    /// then advances the acknowledged revision. Transient store failures keep
    /// the dirty state and are retried with the same expected revision; a
    /// revision conflict and a desync stay blocked (plan §7.2).
    /// 持久化待保存编辑；临时存储失败保留脏状态并以同一期望版本重试；版本冲突
    /// 与失配保持阻断（计划 §7.2）。
    pub fn persist(&mut self, store: &mut Store) -> Result<(), AdapterFailure> {
        if let Some(failure) = &self.failure
            && !failure.retryable()
        {
            return Err(failure.clone());
        }
        if !self.dirty {
            return Ok(());
        }
        let snapshot_revision = self.document.revision();
        let new_revision = next_persisted_revision(
            self.persisted_revision,
            snapshot_revision,
            self.session_saved_revision,
        );
        let payload = self.build_persisted(new_revision);
        self.save_status = SaveStatus::Saving;
        match store.save(&payload, ExpectedRevision::Exact(self.persisted_revision)) {
            Ok(()) => {
                self.acknowledge_save(new_revision, snapshot_revision);
                Ok(())
            }
            Err(error) => Err(self.fail_store(error)),
        }
    }

    /// Applies a successful commit: only revisions up to the saved snapshot
    /// are clean; any newer edit keeps the adapter dirty.
    /// 应用成功提交：仅保存快照之前的版本视为干净，更新编辑仍保持脏。
    fn acknowledge_save(&mut self, new_revision: u64, snapshot_revision: u64) {
        self.persisted_revision = new_revision;
        self.session_saved_revision = snapshot_revision;
        self.failure = None;
        if self.document.revision() > snapshot_revision {
            self.dirty = true;
            self.save_status = SaveStatus::Unsaved;
        } else {
            self.dirty = false;
            self.save_status = SaveStatus::Saved;
        }
    }

    fn fail_store(&mut self, error: lorea_store::StoreError) -> AdapterFailure {
        let failure = AdapterFailure::classify_store(&error);
        self.failure = Some(failure.clone());
        self.save_status = SaveStatus::Failed(failure.to_string());
        failure
    }

    /// Whether a save is currently owned by the storage worker. Lifecycle
    /// code must wait for it before releasing the document.
    /// / 是否有保存正由存储 worker 处理；释放文档前生命周期代码必须等待。
    pub fn has_in_flight_save(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Enqueues the current snapshot on the storage worker without blocking.
    /// Autosave uses this; one save per document is in flight at a time, so a
    /// retry always starts from the last acknowledged revision. Returns
    /// whether a snapshot was actually enqueued (`false` when the document is
    /// clean or a save is already in flight).
    /// / 不阻塞地把当前快照入队到存储 worker；自动保存使用；同一文档同时仅有
    /// 一次保存在途，重试始终从最近确认版本出发。返回是否实际入队了快照
    /// （文档干净或已有在途保存时为 false）。
    pub fn begin_save(&mut self, worker: &SaveWorker) -> Result<bool, AdapterFailure> {
        if let Some(failure) = &self.failure
            && !failure.retryable()
        {
            return Err(failure.clone());
        }
        if !self.dirty || self.in_flight.is_some() {
            return Ok(false);
        }
        let snapshot_revision = self.document.revision();
        let new_revision = next_persisted_revision(
            self.persisted_revision,
            snapshot_revision,
            self.session_saved_revision,
        );
        let payload = self.build_persisted(new_revision);
        match worker.enqueue_save(payload, ExpectedRevision::Exact(self.persisted_revision)) {
            Ok(reply) => {
                self.in_flight = Some(InFlightSave {
                    reply,
                    snapshot_revision,
                    new_revision,
                });
                self.save_status = SaveStatus::Saving;
                Ok(true)
            }
            Err(message) => Err(self.fail_worker(SaveFailure {
                kind: SaveFailureKind::Retryable,
                message,
            })),
        }
    }

    /// Applies a completed worker save if one is ready. Returns `true` when
    /// adapter state changed (for UI notification).
    /// / 若 worker 保存已完成则应用结果；状态变化时返回 true（供 UI 通知）。
    pub fn poll_save(&mut self) -> bool {
        let Some(in_flight) = &self.in_flight else {
            return false;
        };
        match in_flight.reply.try_recv() {
            Ok(result) => {
                let in_flight = self.in_flight.take().expect("in-flight checked above");
                self.apply_worker_result(in_flight, result);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                let in_flight = self.in_flight.take().expect("in-flight checked above");
                self.apply_worker_result(
                    in_flight,
                    Err(SaveFailure {
                        kind: SaveFailureKind::Retryable,
                        message: "store worker stopped before replying".to_owned(),
                    }),
                );
                true
            }
        }
    }

    /// Blocking flush through the worker: waits for any in-flight save, then
    /// enqueues the newest snapshot and waits for its commit receipt. Used by
    /// chapter/project switches, close, export and manual save.
    /// / 经 worker 的阻塞刷新：等待在途保存，再入队最新快照并等待提交回执；
    /// 用于切章、切项目、关闭、导出与手动保存。
    pub fn persist_blocking(&mut self, worker: &SaveWorker) -> Result<(), AdapterFailure> {
        if let Some(failure) = &self.failure
            && !failure.retryable()
        {
            return Err(failure.clone());
        }
        loop {
            if let Some(in_flight) = self.in_flight.take() {
                let result = in_flight.reply.recv().unwrap_or_else(|_| {
                    Err(SaveFailure {
                        kind: SaveFailureKind::Retryable,
                        message: "store worker stopped before replying".to_owned(),
                    })
                });
                self.apply_worker_result(in_flight, result);
                if let Some(failure) = &self.failure {
                    return Err(failure.clone());
                }
                continue;
            }
            if !self.dirty {
                return Ok(());
            }
            self.begin_save(worker)?;
        }
    }

    fn apply_worker_result(&mut self, in_flight: InFlightSave, result: Result<(), SaveFailure>) {
        match result {
            Ok(()) => self.acknowledge_save(in_flight.new_revision, in_flight.snapshot_revision),
            Err(failure) => {
                self.fail_worker(failure);
            }
        }
    }

    fn fail_worker(&mut self, failure: SaveFailure) -> AdapterFailure {
        let adapter_failure = match failure.kind {
            SaveFailureKind::Conflict => AdapterFailure::Conflict(failure.message),
            SaveFailureKind::Retryable => AdapterFailure::Store(failure.message),
        };
        self.failure = Some(adapter_failure.clone());
        self.save_status = SaveStatus::Failed(adapter_failure.to_string());
        adapter_failure
    }

    /// The element that renders this chapter's editor.
    /// / 渲染该章编辑器的元素。
    pub fn editor_element(&self) -> EditorElement {
        EditorElement::new(&self.editor)
            .appearance(false)
            .bordered(false)
    }

    // -----------------------------------------------------------------------
    // Annotations: anchors, highlights and navigation
    // -----------------------------------------------------------------------

    /// The store revision the adapter last acknowledged. Annotation bundles
    /// are written at exactly this revision.
    /// / 适配器最近确认的存储版本；批注包按该版本原子写入。
    pub fn persisted_revision(&self) -> u64 {
        self.persisted_revision
    }

    /// The anchors as they would be persisted at the acknowledged revision.
    /// / 按已确认版本构造将持久化的锚点集合。
    pub fn stored_anchors(&self) -> Vec<StoredAnchor> {
        self.build_persisted(self.persisted_revision).anchors
    }

    /// The current non-empty editor selection, clipped to the document.
    /// / 当前非空编辑器选区（限制在正文内）。
    pub fn selection_range(&self, cx: &App) -> Option<Range<usize>> {
        let range = self.editor.read(cx).selected_range();
        let text = self.document.text();
        if range.is_empty() || range.end > text.len() {
            None
        } else {
            Some(range)
        }
    }

    /// One live anchor by ID. / 按 ID 读取活动锚点。
    pub fn annotation_anchor(&self, anchor_id: &str) -> Option<&Anchor> {
        self.document.anchor(&AnchorId(anchor_id.to_owned()))
    }

    /// Creates an annotation anchor over `range`, capturing ~48 characters of
    /// context on each side as evidence. Does not dirty the text: the anchor
    /// is persisted by an annotation bundle at the same revision.
    /// / 在 range 上创建批注锚点，两侧各取约 48 字上下文作证据。不弄脏正文：
    /// 由同版本批注包持久化锚点。
    pub fn add_annotation_anchor(
        &mut self,
        anchor_id: String,
        range: Range<usize>,
    ) -> Result<(), AdapterFailure> {
        let context = context_around(self.document.text(), &range, 48);
        self.document
            .add_anchor(
                AnchorId(anchor_id),
                self.document.revision(),
                AnchorPurpose::Annotation,
                range,
                context,
            )
            .map_err(|error| AdapterFailure::Store(format!("anchor rejected: {error}")))
    }

    /// Removes one annotation anchor, returning it for rollback. / 移除批注锚点
    /// 并返回原对象以供回滚。
    pub fn remove_annotation_anchor(&mut self, anchor_id: &str) -> Option<Anchor> {
        self.document.remove_anchor(&AnchorId(anchor_id.to_owned()))
    }

    /// Re-inserts a removed anchor at the current revision (rollback path).
    /// / 在当前版本重新插入已移除锚点（回滚路径）。
    pub fn restore_annotation_anchor(&mut self, mut anchor: Anchor) -> Result<(), AdapterFailure> {
        anchor.revision = self.document.revision();
        self.document
            .restore_anchor(anchor)
            .map_err(|error| AdapterFailure::Store(format!("anchor restore failed: {error}")))
    }

    /// Replaces an existing anchor in place (rollback after a failed bundle).
    /// / 原地替换已存在锚点（批注包失败后的回滚）。
    pub fn replace_annotation_anchor(&mut self, mut anchor: Anchor) -> Result<(), AdapterFailure> {
        anchor.revision = self.document.revision();
        self.document
            .replace_anchor(anchor)
            .map_err(|error| AdapterFailure::Store(format!("anchor replace failed: {error}")))
    }

    /// Re-anchors an annotation to a new selection and recaptures evidence.
    /// / 把批注重新绑定到新选区并重采证据。
    pub fn rebind_annotation_anchor(
        &mut self,
        anchor_id: &str,
        range: Range<usize>,
    ) -> Result<(), AdapterFailure> {
        let context = context_around(self.document.text(), &range, 48);
        self.document
            .rebind_anchor(&AnchorId(anchor_id.to_owned()), range, context)
            .map_err(|error| AdapterFailure::Store(format!("anchor rebind failed: {error}")))
    }

    /// Replaces the annotation highlight set. Ranges track later edits; the
    /// workbench refreshes the set after annotation changes or history restore.
    /// / 替换批注高亮集合；范围随后续编辑跟踪，批注变化或历史恢复后由工作台
    /// 刷新。
    pub fn set_annotation_highlights(&mut self, highlights: &[(Range<usize>, Hsla)], cx: &mut App) {
        let decorations = highlights
            .iter()
            .map(|(range, color)| {
                RangeDecoration::new(range.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(*color)
            })
            .collect::<Vec<_>>();
        let existing = self.highlight_collection.take();
        // `collection.set` updates the editor itself; calling it inside an
        // `editor.update` would lease the same entity twice.
        // / `collection.set` 自身会更新编辑器；放进 editor.update 会造成同一实体
        // 双重租借。
        let collection = match existing {
            Some(collection) => {
                collection.set(decorations, cx);
                collection
            }
            None => self.editor.update(cx, |state, cx| {
                state.create_range_decorations_collection(decorations, cx)
            }),
        };
        self.highlight_collection = Some(collection);
    }

    /// Creates an explicit entity-name link anchor over `range`.
    /// / 在 range 上创建显式实体名链接锚点。
    pub fn add_entity_link_anchor(
        &mut self,
        anchor_id: String,
        range: Range<usize>,
    ) -> Result<(), AdapterFailure> {
        let context = context_around(self.document.text(), &range, 48);
        self.document
            .add_anchor(
                AnchorId(anchor_id),
                self.document.revision(),
                AnchorPurpose::EntityName,
                range,
                context,
            )
            .map_err(|error| AdapterFailure::Store(format!("link anchor rejected: {error}")))
    }

    /// Replaces the explicit-link frames. / 替换显式链接边框集合。
    pub fn set_link_highlights(&mut self, ranges: &[Range<usize>], color: Hsla, cx: &mut App) {
        let decorations = ranges
            .iter()
            .cloned()
            .map(|range| {
                RangeDecoration::new(range)
                    .with_style(RangeDecorationStyle::Frame)
                    .with_color(color)
            })
            .collect::<Vec<_>>();
        let existing = self.link_collection.take();
        let collection = match existing {
            Some(collection) => {
                collection.set(decorations, cx);
                collection
            }
            None => self.editor.update(cx, |state, cx| {
                state.create_range_decorations_collection(decorations, cx)
            }),
        };
        self.link_collection = Some(collection);
    }

    /// Inserts plain excerpt text at the current selection as one committed
    /// editor edit tagged `ExcerptInsertion`, so a single undo removes it.
    /// / 在当前选区插入纯文本摘录，来源标记为 ExcerptInsertion，一次撤销即可移除。
    pub fn insert_excerpt_text(&mut self, text: &str, window: &mut Window, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        self.pending_origin = Some(EditOrigin::ExcerptInsertion);
        self.editor.update(cx, |state, cx| {
            state.replace_text_in_range(None, text, window, cx);
        });
    }

    /// Selects `range`, scrolls it into view and focuses the editor.
    /// / 选中 range、滚动到可见并让编辑器获焦。
    pub fn navigate_to_range(&self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        let text = self.document.text();
        let start = floor_char_boundary(text, range.start.min(text.len()));
        let end = floor_char_boundary(text, range.end.min(text.len()));
        let range = start..end.max(start);
        self.editor.update(cx, |state, cx| {
            state.set_selected_range(range.clone(), cx);
            state.scroll_to_offset(range.start, cx);
            state.focus(window, cx);
        });
    }

    /// Restores a history checkpoint into the live editor and core. Only
    /// anchors still referenced by the caller (live annotations or explicit
    /// entity links) are restored from the snapshot; anchors created later
    /// stay and become Detached for manual rebind.
    /// The editor's session undo history is cleared by this explicit action.
    /// / 把历史检查点恢复到实时编辑器与 core。仅恢复调用方仍引用的锚点（活动批注
    /// 或显式词条链接）；后来新增的锚点保留并转为失联待重绑。该显式操作清空编辑器
    /// 本次会话撤销历史。
    pub fn restore_history_text(
        &mut self,
        text: String,
        version_anchors: &[StoredAnchor],
        live_anchor_ids: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), AdapterFailure> {
        let live: std::collections::HashSet<&str> =
            live_anchor_ids.iter().map(String::as_str).collect();
        // Validate the snapshot against the target text before mutating.
        // / 在改动任何状态前，用目标正文校验快照锚点。
        let mut staging = Document::new(self.document.id().clone(), text.clone());
        for stored in version_anchors {
            if !live.contains(stored.id.as_str()) {
                continue;
            }
            let anchor = anchor_from_stored(stored, 0).map_err(AdapterFailure::Load)?;
            staging
                .restore_anchor(anchor)
                .map_err(|error| AdapterFailure::Load(format!("history anchors: {error}")))?;
        }
        // Replace the whole text through the normal core transaction, then
        // apply the snapshot states to the live anchors.
        // / 经正常 core 事务替换全文，再把快照状态应用到活动锚点。
        let base_revision = self.document.revision();
        let old_len = self.document.text().len();
        self.undo_group_seq += 1;
        self.document
            .apply_edit(TextEdit {
                document_id: DocumentId(self.document_id.clone()),
                base_revision,
                range_utf8: 0..old_len,
                inserted: text.clone(),
                origin: EditOrigin::Replace,
                undo_group: UndoGroupId(format!(
                    "history:{}:{}",
                    self.document_id, self.undo_group_seq
                )),
            })
            .map_err(|error| AdapterFailure::Desync(format!("history restore edit: {error}")))?;
        let current_revision = self.document.revision();
        let snapshot_ids: std::collections::HashSet<&str> = version_anchors
            .iter()
            .filter(|stored| live.contains(stored.id.as_str()))
            .map(|stored| stored.id.as_str())
            .collect();
        // Restore live anchors found in the snapshot.
        // / 恢复快照中仍存在的活动锚点。
        for stored in version_anchors {
            if !live.contains(stored.id.as_str()) {
                continue;
            }
            let mut anchor =
                anchor_from_stored(stored, current_revision).map_err(AdapterFailure::Load)?;
            anchor.revision = current_revision;
            self.document
                .replace_anchor(anchor)
                .map_err(|error| AdapterFailure::Load(format!("history anchor: {error}")))?;
        }
        // Anchors created after the checkpoint stay, but become Detached.
        // / 检查点之后新增的锚点保留，但转为失联。
        let missing: Vec<Anchor> = self
            .document
            .anchors()
            .filter(|anchor| !snapshot_ids.contains(anchor.id.0.as_str()))
            .map(|anchor| {
                let mut anchor = anchor.clone();
                let offset =
                    floor_char_boundary(&text, anchor.state.range_utf8.start.min(text.len()));
                anchor.revision = current_revision;
                anchor.state = AnchorState {
                    range_utf8: offset..offset,
                    status: AnchorStatus::Detached,
                };
                anchor
            })
            .collect();
        for anchor in missing {
            self.document
                .replace_anchor(anchor)
                .map_err(|error| AdapterFailure::Load(format!("history detach: {error}")))?;
        }
        self.editor
            .update(cx, |state, cx| state.set_value(text.as_str(), window, cx));
        self.current_group = None;
        self.engine_undo_order.clear();
        self.engine_redo_order.clear();
        self.dirty = true;
        if self.failure.is_none() {
            self.save_status = SaveStatus::Unsaved;
        }
        Ok(())
    }
}

/// Validate the entire snapshot before replacing the session's anchors.
/// 先校验完整快照，再恢复会话锚点；失败不保留部分恢复结果。
fn restore_anchors(
    document: &mut Document,
    persisted: &PersistedDocument,
) -> Result<(), AdapterFailure> {
    if persisted.id != document.id().0 {
        return Err(AdapterFailure::Load(
            "persisted document ID mismatch".into(),
        ));
    }
    let mut restored = Document::new(document.id().clone(), document.text().to_owned());
    for stored in &persisted.anchors {
        let invalid =
            |reason: String| AdapterFailure::Load(format!("anchor {:?}: {reason}", stored.id));
        if stored.id.is_empty() || stored.id.contains('\0') {
            return Err(invalid("ID must be nonempty and contain no NUL".into()));
        }
        if stored.revision != persisted.revision {
            return Err(invalid("revision must match the persisted document".into()));
        }
        let anchor = anchor_from_stored(stored, restored.revision()).map_err(invalid)?;
        restored
            .restore_anchor(anchor)
            .map_err(|error| invalid(error.to_string()))?;
    }
    *document = restored;
    Ok(())
}

/// Builds a core anchor from its stored row. Status/purpose parsing mirrors
/// `lorea_store` (case-insensitive, legacy `comment` alias) so spike-era rows
/// load; the next save rewrites canonical PascalCase. `/ 从存储行构造 core
/// 锚点；状态/用途解析与 store 一致（大小写不敏感、兼容 comment 别名）。
fn anchor_from_stored(stored: &StoredAnchor, revision: u64) -> Result<Anchor, String> {
    let status =
        parse_status(&stored.state).ok_or_else(|| format!("unknown status {:?}", stored.state))?;
    let purpose = parse_purpose(&stored.purpose)
        .ok_or_else(|| format!("unknown purpose {:?}", stored.purpose))?;
    Ok(Anchor {
        id: AnchorId(stored.id.clone()),
        document_id: DocumentId(stored.document_id.clone()),
        revision,
        purpose,
        quote: stored.quote.clone(),
        prefix: stored.prefix.clone(),
        suffix: stored.suffix.clone(),
        state: AnchorState {
            range_utf8: stored.start_byte..stored.end_byte,
            status,
        },
    })
}

/// Parses one stored anchor status. / 解析存储的锚点状态。
fn parse_status(raw: &str) -> Option<AnchorStatus> {
    if raw.eq_ignore_ascii_case("Attached") {
        Some(AnchorStatus::Attached)
    } else if raw.eq_ignore_ascii_case("Modified") {
        Some(AnchorStatus::Modified)
    } else if raw.eq_ignore_ascii_case("Detached") {
        Some(AnchorStatus::Detached)
    } else if raw.eq_ignore_ascii_case("NeedsReview") {
        Some(AnchorStatus::NeedsReview)
    } else {
        None
    }
}

/// Parses one stored anchor purpose. / 解析存储的锚点用途。
fn parse_purpose(raw: &str) -> Option<AnchorPurpose> {
    if raw.eq_ignore_ascii_case("Annotation") || raw.eq_ignore_ascii_case("comment") {
        Some(AnchorPurpose::Annotation)
    } else if raw.eq_ignore_ascii_case("ExcerptSource") {
        Some(AnchorPurpose::ExcerptSource)
    } else if raw.eq_ignore_ascii_case("EntityName") {
        Some(AnchorPurpose::EntityName)
    } else if raw.eq_ignore_ascii_case("ParagraphAssociation") {
        Some(AnchorPurpose::ParagraphAssociation)
    } else {
        None
    }
}

/// Context range with up to `radius` characters on each side of `range`,
/// always on UTF-8 boundaries. Selection ranges come from the editor's
/// grapheme-aware selection; this only expands the evidence window.
/// / 在 range 两侧各取至多 radius 个字符的上下文，始终落在 UTF-8 边界上。
fn context_around(text: &str, range: &Range<usize>, radius: usize) -> Range<usize> {
    let mut start = range.start;
    for (index, _) in text[..range.start].char_indices().rev().take(radius) {
        start = index;
    }
    let mut end = range.end;
    for (offset, character) in text[range.end..].char_indices().take(radius) {
        end = range.end + offset + character.len_utf8();
    }
    start..end
}

/// Largest char boundary at or below `offset`. / 不大于 offset 的最近字符边界。
fn floor_char_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// A point-in-time recovery snapshot for the A07 path. `editor_text` is the
/// author-visible Rope; `core_text` is kept only for diagnostics when the two
/// differ (a desync). `/ A07 恢复快照；正文取作者可见的编辑器文本，core 文本仅
/// 在失配时作为诊断保留。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverySnapshot {
    pub document_id: String,
    pub title: String,
    pub persisted_revision: u64,
    pub session_revision: u64,
    pub captured_at_utc: String,
    pub editor_text: String,
    pub core_text: String,
    pub composition_pending: bool,
}

/// Next strictly increasing store revision for one save. The delta is the
/// number of folded edits since the last acknowledged snapshot, so repeated
/// saves in one session never re-count acknowledged edits.
/// 单次保存的下一个严格递增存储版本；增量只计上次确认后的折叠编辑，同一会话
/// 多次保存不会重复累加已确认编辑。
fn next_persisted_revision(
    persisted_revision: u64,
    session_revision: u64,
    session_saved_revision: u64,
) -> u64 {
    persisted_revision.saturating_add(session_revision.saturating_sub(session_saved_revision))
}

/// Word count rule from plan §3.3: count of non-whitespace characters, never
/// a byte length. Exposed for the status bar and tests.
/// / 计划 §3.3 的字数口径：非空白字符数，绝不使用字节长度。
pub fn word_count(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

#[cfg(test)]
mod tests {
    use super::{AdapterFailure, next_persisted_revision};
    use lorea_store::{ExpectedRevision, StoreError};

    #[test]
    fn repeated_saves_only_count_new_edits() {
        // Fresh document: edits 1, 2, save -> revision 2.
        assert_eq!(next_persisted_revision(0, 2, 0), 2);
        // Two more edits after that save -> 4, not 2 + 4 = 6.
        assert_eq!(next_persisted_revision(2, 4, 2), 4);
        // Loaded document at revision 10, no new edits: nothing to add.
        assert_eq!(next_persisted_revision(10, 0, 0), 10);
        // Three edits after loading -> 13.
        assert_eq!(next_persisted_revision(10, 3, 0), 13);
        // A stale saved marker can never move the revision backwards.
        assert_eq!(next_persisted_revision(7, 1, 5), 7);
    }

    #[test]
    fn countdown_uses_the_earlier_of_debounce_and_force() {
        use std::time::{Duration, Instant};
        let mut policy = super::AutosavePolicy::default();
        let start = Instant::now();
        policy.record_edit(start);
        assert_eq!(
            policy.remaining(start).unwrap(),
            Duration::from_millis(500),
            "debounce starts at 500 ms"
        );
        assert_eq!(
            policy
                .remaining(start + Duration::from_millis(400))
                .unwrap(),
            Duration::from_millis(100)
        );
        // Once the debounce window elapsed the save is due immediately; the
        // force cap only prevents the window from sliding forever.
        assert_eq!(
            policy
                .remaining(start + Duration::from_millis(1_900))
                .unwrap(),
            Duration::ZERO
        );
        policy.record_edit(start + Duration::from_millis(1_950));
        assert_eq!(
            policy
                .remaining(start + Duration::from_millis(2_000))
                .unwrap(),
            Duration::ZERO
        );
        policy.on_flushed();
        assert!(
            policy
                .remaining(start + Duration::from_millis(2_100))
                .is_none()
        );
    }

    #[test]
    fn store_errors_split_into_conflict_and_retryable() {
        let conflict = AdapterFailure::classify_store(&StoreError::RevisionConflict {
            expected: ExpectedRevision::Exact(3),
            actual: Some(4),
        });
        assert!(matches!(conflict, AdapterFailure::Conflict(_)));
        assert!(!conflict.retryable(), "conflicts are never auto-retried");
        assert!(!conflict.blocks_editing(), "the editor stays usable");

        let io = AdapterFailure::classify_store(&StoreError::InvalidDocument("disk".into()));
        assert!(matches!(io, AdapterFailure::Store(_)));
        assert!(io.retryable(), "transient store errors may retry");
        assert!(!io.blocks_editing());

        let desync = AdapterFailure::Desync("diverged".into());
        assert!(desync.blocks_editing());
        assert!(!desync.retryable());
    }
}
