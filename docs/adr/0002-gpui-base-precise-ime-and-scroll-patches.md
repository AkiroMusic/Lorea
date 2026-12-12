# ADR 0002: gpui-base precise IME delta and scroll patches / gpui-base 精确 IME 增量与滚动补丁

Date / 日期: 2026-11-14

Status / 状态: Accepted for implementation against gpui-base 0.9.1 (gpui-kit v0.9.1, commit `39ab849a93b5f15507b969164d49891db8d5b470`). / 已批准在 gpui-base 0.9.1 上实施。

## Problem / 问题

Pinned-source review of `InputBaseState` confirmed three capability gaps that block Lorea's anchor contract (plan §6):

1. `emit_change` (state.rs 1684–1706) replaces every IME composition commit with a single full-document edit (`full_input_edit` over `ime_original_text`). Precise per-edit anchoring is impossible; per-keystroke whole-chapter diffs are forbidden by plan §6.3.
2. `unmark_text` (4627–4630) emits no event; composition text kept via unmark (e.g. Escape path 2525–2527) would go unnoticed. Upstream #3965 (commit `000b0a06f662960147b83ce1f5b292766c527ef7`) later added a reporting hook.
3. `scroll_to` (3060) / `scroll_to_with_padding` (3076) are `pub(crate)`; Lorea must not estimate rows by line number times fixed height (plan §2.2).

在锁定源码中确认三处缺口：IME 组合提交被退化为整章替换；unmark-only 不发事件（上游 #3965 已修）；范围滚动未公开。均阻断锚点契约。

## Decision / 决策

Vendor the published `gpui-base 0.9.1` crate into `vendor/gpui-base/` (Apache-2.0, copyright headers preserved) and patch it with `[patch.crates-io]`. No fork of gpui-kit or Zed. The patch adds, all inside `InputBaseState`:

1. New field `ime_composition_edits: Option<Vec<(InputEdit, Rope)>>` — buffered local composition steps, `Some` exactly while a composition is open.
2. `replace_and_mark_text_in_range`: on composition start open the buffer; each preedit step (site that currently calls `last_input_edits.clear()` near 4941) additionally pushes `replacement_input_edit(&old_text, &self.text, &range, new_text)` plus the post-step Rope into the buffer; marked steps still emit no immediate Change.
3. `emit_change`: if a buffer exists and is non-empty, emit its buffered edits (appending any same-tick `last_input_edits`, which covers explicit-range commits at 4843/4846) instead of constructing `full_input_edit`; the single-line mask fallback keeps the old behavior. Empty-buffer / no-composition path unchanged.
4. `unmark_text`: adopt upstream #3965 semantics — if `ime_original_text == current text`, clear silently; otherwise emit one precise change flush. Composition cancel via empty preedit (4989–4992) discards the buffer and clears `ime_original_text` without emitting.
5. New `pub fn is_composing(&self) -> bool { self.ime_marked_range.is_some() }` so the adapter can force commit/cancel before chapter switch and window close (plan §6.3); also lets the adapter block undo during composition (non-token-aware undo does not clear the marked range, 3454–3458).
6. New `pub fn scroll_to_offset(&mut self, offset: usize, cx: &mut Context<Self>)` wrapping `scroll_to_with_padding(offset, None, ScrollPadding::Minimal, cx)`; reuses display-map reveal with fold-safe clamping (3094–3166). No row-height arithmetic.

Each edited site carries a `[Lorea patch gpui-base 0001]` comment; the vendor diff contains hook changes only — no test or cosmetic churn inside the vendor.

## Verification / 验证

Automated, in `lorea-app` tests via gpui-kit `test-support` harness (`TestInput::compose_text` / `unmark_text` / `commit_text` drive the real `InputHandler` protocol path):

1. Commit yields one precise edit whose replay reproduces the final text and whose range is not the whole document.
2. Explicit-range commit during composition keeps the buffered chain continuous.
3. Cancel (empty preedit) then normal typing emits only local edits; no full-document edit.
4. Unmark-only commit emits exactly one change retaining the preedit text (upstream #3965 integration test semantics).
5. Undo/redo across a composition commit restores pre-composition text.
6. `scroll_to_offset` after `render_frame` moves the target offset into `visible_row_range()`; before first layout it must not panic.
7. `is_composing()` reflects open/cancelled composition.

Real system IME behavior (candidate window placement, per-IME quirks) remains manual final acceptance and is not claimed by these tests.

## Known limitations / 已知限制

- `range_to_bounds` returns `None` for off-screen ranges; overlays must re-read after reveal (4251 doc).
- `character_index_for_point` returns UTF-16; adapters convert via `RopeExt::offset_utf16_to_offset` (rope_ext.rs 400).
- After cancel, undo can resurrect preedit text (upstream behavior at 5008); recorded, not fixed in v1 patch.
- Vendored crate version stays `0.9.1`; updating gpui-kit requires re-reviewing all four hook sites and this ADR.
