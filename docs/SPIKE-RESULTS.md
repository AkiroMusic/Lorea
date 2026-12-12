# Phase 0 spike results / 阶段 0 原型结果

Status: in progress. Updated 2026-11-14. This file records real executed evidence only; nothing below is assumed.

状态：进行中，2026-11-14 更新。只记录实际执行的证据；未执行的项目明确标注。

## Round 4 review, 2026-11-15 / 第 4 轮审查

`cargo test --workspace --locked`: 79 passed, zero failures. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed. New regression coverage includes save conflicts blocking navigation/trash/close, invalid snapshot activation refusal, anchor restore/edit/save/reopen, legacy anchor strings, incomplete/mismatched projects and export collisions/missing bodies.

工作区 79 项测试通过，无失败；fmt 与禁止警告的 Clippy 通过。新增覆盖保存冲突阻止导航/回收/关闭、无效快照拒绝激活、锚点恢复编辑保存重开、旧字符串兼容、不完整或身份不一致项目，以及导出碰撞和缺失正文。

Computer-use on-screen evidence: redesigned launcher and project creation, chapter creation, 20dp serif body, reopening persisted text, Chinese search match highlighting and replace-all, chapter dropdown mouse event and move-to-trash. Native menu AXPress sometimes had no effect; explicit mouse-event dispatch worked. Native directory-picker interaction, permanent-delete confirmation mouse click and minimum-size layout remain unverified this round. Real IME/macOS remain separate acceptance items.

Computer-use 实屏证据：首页与新建项目、新建章节、20dp 宋体正文、重开正文保留、中文查找高亮与全部替换、章节菜单鼠标展开及回收。部分菜单 AXPress 未触发，明确的鼠标事件可用。本轮目录选择交互、永久删除确认按钮鼠标点击和最小窗口布局未完成实证。真实输入法与 macOS 仍单独验收。

## Round 5 phase-1 closeout, 2026-11-18 / 第 5 轮 阶段 1 收尾

93 workspace tests green; `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` pass. Landed: verbatim-root path hardening (display-only stripping), session restore via migration 0003 (`app_state`), A07 rescue copy export, typography settings with clamped §3.2 ranges, paper light/dark themes, immersive mode, and acceptance stress (A02/A04/A08 + load budget). New tests: app_state roundtrip/migration, session restore + stale-id fallback, immersive roundtrip, rescue export (memory text, disk failure), typography clamp/config roundtrip, A02 (10 chapters × 100 switches, exact per-chapter markers), A04 (emoji ZWJ, extension-B, combining, CRLF through the pipeline), A08 first-instance-keeps-writing, and the 100-chapter/1M-character load budget (under 2 s on a debug build; release numbers recorded below after the on-screen pass).

工作区 93 项测试通过；fmt 与禁止警告的 Clippy 通过。落地：verbatim 工作根加固（仅显示剥离）、迁移 0003 `app_state` 会话恢复、A07 恢复副本导出、clamp 到 §3.2 区间的排版设置、浅/深纸张主题、沉浸模式、A02/A04/A08 压测与加载预算。新增测试覆盖见英文行。

## Round 6 real-device fixes, 2026-11-28 / 第 6 轮 真机修复

Real-device acceptance closed A03 (real IME) and exposed the top-toolbar dead-click defect. Root cause verified in kit and platform sources: the kit `TitleBar` marks its whole content strip `WindowControlArea::Drag` and gpui-fast-windows maps that to HTCAPTION, so the OS consumes physical clicks as caption drags; UIA Invoke (used by prior automation) bypasses WM_NCHITTEST entirely, which is why screenshots and automation looked correct. Fix: custom workbench top bar (buttons in client areas, filler-only drag region, native window-control areas). Evidence: real-coordinate mouse-event clicks on 设置 open/close, 深色纸张 theme switch, 沉浸 entry, 退出沉浸 exit, and 保存 — all reacted on screen. 95 tests green (adds motion bezier unit tests); fmt/Clippy clean; release rebuilt, package hash matches.

真机验收关闭 A03 并暴露顶栏点击失效缺陷。根因在 kit 与平台源码中核实：kit `TitleBar` 将整条内容区标记为 `Drag`，gpui-fast-windows 将其映射为 HTCAPTION，系统把物理点击当标题栏拖拽消费；此前自动化使用的 UIA Invoke 完全绕过 WM_NCHITTEST，因此截图与自动化均正常。修复：工作台自绘顶栏（按钮客户区、仅填充区可拖拽、原生命中区）。证据：真实坐标鼠标事件点击设置开合、深色切换、沉浸进出与保存，界面均有反应。95 项测试通过（新增动效贝塞尔单测）；fmt/Clippy 干净；release 重建且包哈希一致。

## Round 7 export options, 2026-11-28 / 第 7 轮 导出选项

User feedback: the export path was invisible and the export lacked options. Implemented: parameterized export core (`ExportRequest`: format TXT/Markdown, scope all/active-chapter by document id, target directory), `render_markdown` (document heading + `##` sections, verbatim body), an options dialog with a native folder picker, and folder auto-reveal via `open_with_system` after success. Evidence: physical-click dialog flow on screen; disk `.md` verified (`# 导出验证`, `## 第二章 · 夜航`, verbatim body, active-chapter scope correct). 97 tests green; fmt/Clippy clean; release rebuilt, hash matches.

用户反馈导出路径不可见且缺选项。实现：导出核心参数化（`ExportRequest`：格式 TXT/Markdown、范围全部/按文档 ID 匹配的当前章、目标目录）、`render_markdown`（文档标题 + `##` 节、正文原样）、带原生目录选择的选项对话框、成功后 `open_with_system` 自动打开文件夹。证据：实屏物理点击对话框全流程；磁盘 `.md` 核验正确。97 项测试通过；fmt/Clippy 干净；release 重建且哈希一致。

## Environment / 环境

| Item | Value |
| --- | --- |
| OS | Windows 10.0.26200 x64 (Windows 11 grade host) |
| Toolchain | Rust 1.96.1, `rust-toolchain.toml` pinned, MSVC x64 |
| Build tools | VS Build Tools 2026 (18.9.12105.275), CMake 3.x present |
| GPUI stack | gpui-kit 0.9.1 + gpui-pre 0.3.12 family (exact pins) |
| SQLite | rusqlite 0.42.0 bundled + backup |
| Network | Cargo runs used `CARGO_HTTP_PROXY=http://127.0.0.1:7897` (user-provided proxy) |

## Executed commands and results / 已执行命令与结果

| Command | Result |
| --- | --- |
| `cargo check --workspace --all-targets --locked` | PASS (27.5s first full pass, includes official hello example against gpui-kit) |
| `cargo test --workspace --locked` | PASS: 55 tests (lorea-core 14, lorea-store 11, lorea-app 30 incl. 8 ADR-0002 harness tests) |
| `cargo test -p lorea-store --locked` (after phase 1 storage) | PASS: 11 tests |
| `cargo fmt --all --check` | PASS after `cargo fmt --all` |
| `cargo clippy --workspace --all-targets --locked` | PASS after fixing one test-only `reversed_empty_ranges` allow |
| Store crash-consistency probes | TEMP-trigger failure injection: body+anchor rollback verified; reopen consistency verified |
| Workbench GUI verification (computer-use) | Home screen, project creation, workspace layout, chapter dialog, status bar all screenshot-verified; chapter + project rows found in SQLite WAL; forced process kill preserved committed data (WAL recovery) |
| `cargo test -p lorea-app --release --locked load_and_commit_latency -- --nocapture` (100k Chinese chars, prose EditorState) | load incl. EditorState::new: 11.4 ms; first rendered frame: 4.7 ms; 20 short commits incl. rendered frames: mean 9.35 ms, max 9.8 ms; 4 KB paste commit: 9.8 ms — well inside §14.3 budgets (indicative, single host) |
| `cargo test --workspace --locked` (final) | PASS: 57 tests total (incl. export pipeline: active chapters in order, trash excluded) |

## Verified findings / 已验证发现

1. Official `hello_world` example **launched on screen on Windows MSVC**: process `official-hello.exe` stayed alive (PID 35512, ~166 MB working set) and rendered its window (screenshot: `.local/window-proof.png`, gitignored). Compile alone is not launch proof; both are now recorded.
2. `lorea-core` anchor mapping implements plan §6.2 with pure functions and 14 unit tests (boundary exclusion, coverage precedence, entity-name needs_review, undo preserving later annotation edits).
3. `lorea-store` enforces WAL + `synchronous=FULL`, body/anchor same-transaction persistence, stale-revision rejection, checksum-verified migrations, and in-place v1→v2 upgrade (chapter/project storage landed in phase 1 work ahead of the UI).
4. Pinned-source review (cached checkout `39ab849a93b5f15507b969164d49891db8d5b470`) confirmed the three adapter gaps documented in ADR-0002; the vendored patch is being implemented with harness tests.

## Unverified / pending / 未验证

- On-screen Chinese IME with a real system input method (A03): protocol-level harness tests pass (composition commit/cancel/unmark/undo); candidate-window behavior on real hardware awaits final user acceptance.
- Cross-paragraph selection/geometry and decoration hit-testing after zoom: manual acceptance items.
- 100k-character live editing session (performance budget §14.3): **indicative release-build probe passed with large margin** (load 11.4 ms, commit-to-frame mean 9.35 ms vs 50 ms budget); full acceptance still needs real scrolling and IME on target hardware.
- Workbench text entry via synthetic input: automated tests drive the real InputHandler protocol (30 tests); synthetic typing through the live window was blocked by the automation harness this session, so type-into-window evidence comes from the protocol tests, not a recorded GUI session.
- macOS Apple Silicon: no host available; everything macOS is UNVERIFIED.
- Backup/restore (plan §7.4, §12): not started in this phase window.
- Find/replace: editor search UI enabled; full find/replace flow awaits GUI verification.

## Known defects / 已知缺陷

- None open in core/store as of this update. Patch-implementation issues (if any) will be appended with their blocking level.

## Round 8 / 第 8 轮 — Step 1 safe annotated writing (2026-11-29)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo fmt --all --check` | PASS |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 116 tests (app lib 6, core 15, store 18, plus integration suites) |
| `cargo build -p lorea-app --release --locked` | PASS; package SHA-256 `58BD22368468F8F119299EC6A7B470991097FBC53C9EB5E46EA15558EF689C68` |
| GUI release check (computer-use) | Opened a seeded project; existing annotation highlighted; real mouse drag selected a second paragraph; adding a note produced “已添加批注”, a second card and a new highlight; manual history checkpoint shown; backup menu created daily + manual `.lorea-backup` archives; ZIP entries and manifest verified, `testzip` clean; annotation JSON exported through the dialog and checked on disk |

Recorded evidence: the annotation drawer lists notes with quote/state/actions; the status bar reported the created backup path; the backup directory contained `backup-20261129-072523.lorea-backup` (daily) and `backup-20261129-072609.lorea-backup` (manual); the export file contained two notes with chapter `第一章 · 港口`, quotes `船笛声` and `数着灯，一站一站地离开。`, state `Attached` and their bodies.

Known open items after this round: exact-quote candidate picker for rebinding and highlight-click candidate list; crafted bad-hash restore rejection is code-verified only; macOS remains unverified. The earlier command table above is historical and was not rewritten.

## Round 15 / 第 15 轮 — Step 3 relations and story time (2026-12-05)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo fmt --all --check` | PASS |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 155 tests |
| Schema migration check | PASS: v11 and v12 fixtures with linked data upgrade to v13 preserving chapters/entities/links/annotations, the v12 relation/pin survive, and each pre-migration snapshot keeps its original version; migrations 0012/0013 apply on open; `relations`, `relation_types`, `relational triggers`, `graph_pins`, `calendars` and `event_times` present, `PRAGMA user_version = 13` |
| Store relation matrix (A26) | PASS: inverse labels, symmetric single-row canonical storage, duplicate mirror rejected by trigger, several types per pair, self-link and deleted-endpoint rejection, evidence detach on chapter delete, focused hop/node-limit projection, pin upsert/hide |
| Store story-time matrix (A28) | PASS: negative ticks, fixed-calendar round trip, reversed range rejection, same-tick tie reorder without date change, hidden ≠ deleted, cross-calendar independence, reopen persistence |
| Store consistency checks | PASS: deleted relation endpoint warning, deleted link target warning, invalid field JSON error, unknown checks reported explicitly, repeated runs identical |
| UI state (relations) | PASS: type/name filters, focus and one/two-hop projection, pin survival across relayout and reopen, relation deletion updates table and graph without touching entities |
| UI state (timeline) | PASS: signed/unknown ordering, same-tick reorder, hidden filter, event visible in both timeline and lore detail with one stored time |

Known automation limits: the graph canvas pan/zoom/node-drag uses pure layout/camera tests plus state tests, not physical pointer automation; A26–A28 were verified at store/UI-state level rather than by a full on-screen author session; physical IME and macOS remain final-acceptance items. No release performance numbers are claimed for this round. / 已知自动化边界：关系图画布平移缩放拖动由纯布局/相机测试与状态测试覆盖，未做物理指针自动化；A26–A28 在 store/UI 状态层验证，未做完整实屏作者流程；真实输入法与 macOS 仍属最终验收。本轮不主张 release 性能数值。

## Round 13 / 第 13 轮 — project card and manuscript tree (2026-12-01)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 136 tests |
| Schema migration check | PASS: v10 project opened on the new build, `PRAGMA user_version = 11`, project author/description present, groups/chapters preserved |
| GUI release check (computer-use) | PASS: edited author/description in the project card and saw the card update; verified the bordered project card above the Manuscript root, nested groups with 卷/子卷/章 badges and deeper indentation, and confirmed the annotation card’s status and larger swatches share one row with no composer/list divider |

Additional evidence: store test covers `update_project_info` title/author/description and empty defaults; an integration test covers inline chapter/group rename committing to the store. Known automation limits: the inline editor was not driven through a physical menu click end-to-end, and group drag/splitter drag remain unscripted. Known automation limits: group drag re-parenting and splitter drag are not scripted end-to-end; project title changes update the database display name but not the `.lorea` directory.

## Round 12 / 第 12 轮 — nested outline and VS Code-style layout (2026-12-01)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 135 tests |
| Schema migration check | PASS: v9 project opened on the new build, `PRAGMA user_version = 10`, `chapter_groups.parent_id` present, root/child groups and chapters preserved |
| GUI release check (computer-use) | PASS: created a child group, dragged a chapter into it, saw parent/child total counts, clicked the “项目” text area to return home, and checked the centered search/left immersion/right save/project-folder top bar plus the bottom annotation filter panel |

Additional evidence: store test covers nested group creation, cycle rejection, promotion on delete, cross-group assignment and sibling reorder. Known automation limits: the resizable divider and physical group drag were not scripted; the UI renders the divider and the group drop handler is wired.

## Round 11 / 第 11 轮 — outline, annotation colors and layout (2026-11-30)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 134 tests |
| Schema migration check | PASS: v7 project opened on the new build, `PRAGMA user_version = 9`, `chapter_groups` present, volume/chapter assignment, note and green color preserved |
| GUI release check (computer-use) | PASS: created a volume, dragged a chapter onto it, collapsed/expanded and collapsed/reopened the sidebar; added a mouse-drag-selected note, changed its color to green and filtered by green; history tab at far right with labeled version-text and “说明 / Note” blocks |

Additional evidence: store test covers group creation, rename, reorder, volume-local chapter reorder, cross-volume assignment, deletion keeping chapters and outline ordering. Annotation bundle test covers color persistence and rejection of an unknown color. Known automation limits: dropdown menu items (volume rename/delete, new chapter inside a volume) were not scripted end-to-end; the history explanation's bilingual text wraps on a narrow dialog.

## Round 10 / 第 10 轮 — Step 2 polish (2026-11-29)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 133 tests |
| `lorea-app.exe --import-worker` with generated DOCX | PASS: title `Word 验证书`; blocks `第一章 Word 素材` at `docx:p:1`, `这是从 DOCX 提取的	纯文本。` at `docx:p:2` |
| Schema migration check | PASS: existing v6 project opened on the new build, `PRAGMA user_version = 7`, `source_tags` present, three chapters and one excerpt preserved |
| GUI release check (computer-use) | PASS: whole-second countdown `1s 后自动保存`; light/dark themes; right-click chapter rename; whole-row drag reorder; `Ctrl+Shift+F` scope dialog; history checkpoint + manager batch delete; pasted-HTML excerpt tagged, inserted and undone with one Ctrl+Z; Esc exits immersive; tag chip row rendered |

Additional evidence: theme tokens are rebuilt from the paper palette (`ThemeTokens::from(&colors)`) and all `button_*` aliases plus danger/warning/success/info hues are assigned, removing the kit's pure black/white hover. The search store has a custom-filter test (lore-only and no-kinds). Backup manager has a unit test for listing, outside-path refusal, batch deletion and retention. Known automation limits: the kit dropdown does not respond to UIA `AXPress`, so the backup manager dialog was not clicked end-to-end; source-tag editing was not exercised on a GUI-imported source (the worker and the store tags were verified separately); AND filtering was checked with one tagged excerpt, not two rows sharing a subset.

## Round 9 / 第 9 轮 — Step 2 batch (2026-11-29)

| Command / 命令 | Result / 结果 |
| --- | --- |
| `cargo check --workspace --all-targets --locked` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo test --workspace --locked` | PASS: 128 tests |
| `lorea-app.exe --import-worker` with generated TXT | PASS: title `sample`, blocks `第一章`/`林舟走过港口。`/`第二段。`, locators `char:0`, `char:5`, `char:14` |
| `lorea-app.exe --import-worker` with generated EPUB | PASS: title `素材书`, block `电子书正文`, locator `epub:1:OEBPS/a.xhtml:0` (spine order) |
| GUI release check | Created a project; lore workspace listed six kinds and created a person with six built-in fields; materials workspace rendered import/source/excerpt panes |

Additional evidence after the first batch: gallery asset resolution test; mention-candidate ambiguity test (two same-name entities, confirm one and ignore the other); materials/source search test; generated text-layer PDF test asserting `Hello PDF` at `pdf:page:1`; clipboard HTML uses the same HTML extractor. Still open for Step 2: multi-target link fields, source-level tags and automatic background candidate indexing.
