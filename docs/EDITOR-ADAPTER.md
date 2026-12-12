# Editor adapter contract / 编辑器适配层契约

Phase 1 implementation spec binding gpui-kit events to `lorea-core` and `lorea-store`. /
阶段 1 实现规范：把 gpui-kit 事件接到 lorea-core 与 lorea-store。

## Prose editor configuration / 正文编辑配置

`EditorState::new` with: `line_number(false)`, `folding(false)`, `auto_close(false)`, `smart_indent(false)`, `indent_guides(false)`, `soft_wrap(true)`, no `.language(...)` (no syntax highlighting), `searchable(true)`. Forms use plain `InputState`.

## Event pipeline / 事件管线

1. Subscribe `InputEditsEvent` on the `EditorState` entity. Each event carries `&[(InputEdit, Rope)]`; `InputEdit` offsets are **UTF-8 bytes** relative to each edit's own pre-text, with the post-text Rope attached. The vendored patch adds `kind` (`Input`/`Undo`/`Redo`) and a stable `transaction_id`; a coalesced typing run keeps one id across batches.
2. The adapter replays ordinary edits through `Document::apply_edit` (which enforces `base_revision`), converting `EditOrigin` as: `ImeCommit` when the edit list originated from a composition flush, `Paste`/`Replace`/`Input` per call site knowledge, else `Input`. All batches of one editor transaction share one core undo group, so a single editor undo pops exactly that group. Undo/redo batches are not folded as new edits: the adapter verifies the transaction against its mirror of the engine undo/redo order, calls `Document::undo`/`redo`, and checks the resulting text. A mismatch is a desync.
3. Committed core revisions enqueue the document as dirty for autosave. UI text state is never a second editable source: the editor's Rope is the only active text; core holds history/anchors.
4. If the adapter ever receives an edit whose base revision mismatches (desync), it must stop, surface an error state, and disable further text persistence rather than guess-rebuild (plan §7.2 error stance).

## Composition boundaries / 组合态边界

- Gate all anchor mutation on `is_composing()` from the patched state; buffered composition steps are one flushed sequence per commit.
- Before chapter switch, chapter trash or project switch: call `unmark_text` (keeps text, ends composition), drain pending `InputEditsEvent`s, then flush saves. Drain timeout or any cached chapter's dirty/failure state blocks release. Window close during composition commits input and retains the window for another close attempt after saving.
- 切章、回收章节或切项目前先结束组合输入、排干事件，再保存；排干超时或任何缓存章节未保存/失败均阻止释放。组合输入期间关闭窗口先提交输入，窗口保留，保存完成后可再次关闭。
- Undo/redo while composing is blocked by the adapter (upstream non-token-aware undo does not clear the marked range; ADR-0002 limitations).

## Autosave protocol / 自动保存协议

- One serial storage worker owns the write connection. Autosave enqueues one snapshot per document; 500 ms debounce, 2 s force cap. Chapter/project switch, close, export and manual save wait for a real commit receipt.
- Persistence per document: `store.save(PersistedDocument, Exact(persisted_revision))`. The next store revision is `persisted_revision + (session_revision - session_saved_revision)`, so repeated saves never re-count acknowledged edits. Retryable failures keep folding and can retry with the same expectation; revision conflicts and desyncs stay blocked.
- A failed save offers Retry Save. Rescue copies read the live editor Rope (not the core replay), carry document ID, revisions and UTC time, and can be written to a user-chosen folder.
- Status bar states: unsaved → saving → saved only after transaction commit acknowledgement; failed keeps dirty state and offers recovery export (plan §7.1–7.2).

## Current status of Step 1 open items / Step 1 开放项当前状态

Resolved since Step 1:

- Find/replace runs inside the same `EditorState` (Ctrl+F / Ctrl+H), so replacements enter the one transaction pipeline. / 查找/替换在同一 `EditorState` 内运行（Ctrl+F / Ctrl+H），替换经唯一事务管线进入。
- Excerpt insertion enters as a single `ExcerptInsertion` edit; one undo removes the insertion. / 摘录插入以单次 `ExcerptInsertion` 编辑进入；一次撤销即可移除。
- Scroll and annotation navigation use the patched `scroll_to_offset` against the display map; no row-height arithmetic. / 滚动与批注导航使用补丁后的 `scroll_to_offset` 与显示映射，无行高估算。
- Word count reports the non-whitespace character count of the author-visible editor buffer (`editor_text`), never byte length. / 字数统计取作者可见编辑器缓冲（`editor_text`）的非空白字符数，绝不用字节长度。

Still open:

- Annotation rebinding is manual selection only. An exact-quote candidate picker for rebinding, and a candidate list opened by clicking a highlight, are not implemented yet. / 批注重绑仅支持手动选区。精确引文重绑候选选择器，以及点击高亮弹出候选列表，尚未实现。
