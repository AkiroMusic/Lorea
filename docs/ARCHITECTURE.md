# Technical design / 技术设计

This document describes how Lorea is implemented: the process model, storage, the writing pipeline, anchoring, history and backups, and each workspace subsystem, ending with testing, packaging and known limits. The product specification remains [the development plan](../Lorea_Development_Plan.md); per-round verification evidence lives in [ACCEPTANCE.md](ACCEPTANCE.md).

本文描述 Lorea 的实现方式：进程模型、存储、写作管线、锚定、历史与备份，以及各工作区子系统，最后是测试、打包与已知边界。产品规范仍以[开发规划](../Lorea_Development_Plan.md)为准；逐轮验证证据见 [ACCEPTANCE.md](ACCEPTANCE.md)。

## 1. Status / 状态

Lorea ships as **v1.0.0** (2026-12-15): the v1 feature set passed preliminary acceptance on 2026-12-12 and the stability round landed on top. The schema is at version 15 (migrations 0001–0015) and the workspace carries 189 tests; the measured performance baseline lives in [PERFORMANCE.md](PERFORMANCE.md). Final acceptance items remain: real-device physical IME, macOS Apple Silicon, and on-device experience sweeps. Windows 11 x64 is the verified platform.

v1 功能集已完成，2026-12-12 通过初步验收。schema 版本为 15（迁移 0001–0015），工作区共 168 项测试。最终验收项仍为：真机物理输入法、macOS Apple Silicon 与发布性能基线。已验证平台为 Windows 11 x64。

## 2. Process and threading model / 进程与线程模型

Lorea runs as one GPUI process with one window. A project is opened under an OS-level exclusive lock (`fs4`), so two instances cannot write the same project concurrently. The SQLite write connection is owned by a serial save worker: the UI enqueues document snapshots and receives receipts only after commit. Offline import runs in a bounded `--import-worker` subprocess speaking JSON over stdin/stdout, so a hostile or corrupt file cannot crash the editor. The daily backup runs on the background executor with its own SQLite connection (online snapshot API), so large projects do not freeze the UI.

Lorea 以单一 GPUI 进程、单窗口运行。项目打开时获取 OS 级独占锁（`fs4`），两个实例不能并发写同一项目。SQLite 写连接由串行保存 worker 独占：UI 只入队文档快照，收到提交回执才算保存完成。离线导入运行在受限的 `--import-worker` 子进程中，以 JSON 经 stdin/stdout 通信，恶意或损坏文件无法拖垮编辑器。每日备份在后台执行器用独立 SQLite 连接（在线快照 API）执行，大项目备份不冻结界面。

## 3. Crates and modules / crate 与模块划分

Dependency direction is `lorea-core ← lorea-store ← lorea-app` and `lorea-import ← lorea-app`; core has no dependency on GPUI or SQLite, and store has no dependency on GPUI.

依赖方向为 `lorea-core ← lorea-store ← lorea-app` 与 `lorea-import ← lorea-app`；core 不依赖 GPUI 或 SQLite，store 不依赖 GPUI。

- `lorea-core` — immutable text edits (`TextEdit` with a base revision and UTF-8 byte range), transaction application, anchor state mapping, undo/redo groups. It knows nothing about disks or widgets. / 不可变文本编辑（带基础版本与 UTF-8 字节范围的 `TextEdit`）、事务应用、锚点状态映射、撤销分组；不感知磁盘与控件。
- `lorea-store` — SQLite schema and migrations, document/anchor persistence, finite history, materials, literal search, relations, story time and the consistency report. / SQLite schema 与迁移、正文/锚点持久化、有限历史、素材、字面搜索、关系、故事时间与一致性报告。
- `lorea-import` — pure extraction for TXT/DOCX/EPUB/PDF/HTML with explicit limits; run only inside the worker subprocess. / TXT/DOCX/EPUB/PDF/HTML 的纯提取，带显式限额；只在 worker 子进程中运行。
- `lorea-app` — GPUI workbench and all presentation: editor adapter, save/import workers, writing area, lore, materials, relations, timeline, export. Graph layout (`src/graph.rs`) is a pure deterministic projection; story time is never derived from prose. / GPUI 工作台与全部呈现：编辑器适配、保存/导入 worker、写作区、设定、素材、关系、时间线、导出。关系图布局（`src/graph.rs`）是纯确定性投影；故事时间从不由正文推导。

## 4. Storage layer / 存储层

Each project is a `.lorea` folder containing `data.sqlite3`. The connection runs in WAL mode with `synchronous=FULL`, `foreign_keys=ON` and a 5 s busy timeout, so a committed transaction survives a crash and checksums/migrations cannot race. Tables are `STRICT` with CHECK constraints; destructive cascades are declared at the schema level.

每个项目是包含 `data.sqlite3` 的 `.lorea` 文件夹。连接以 WAL、`synchronous=FULL`、`foreign_keys=ON`、5 秒 busy timeout 运行，保证已提交事务在崩溃后存活，校验与迁移不会竞态。表为 `STRICT` 并带 CHECK 约束；破坏性级联在 schema 层声明。

Migrations are embedded in the binary and applied in order, each with an FNV-1a checksum recorded in `lorea_schema_migrations`. A database whose recorded history or checksums differ is refused rather than repaired (fail-closed drift detection), a negative `user_version` returns a typed error instead of panicking, and a full pre-migration snapshot is kept before upgrading (the newest three snapshots are retained). Migration fixtures prove in-place upgrades from v1 and from v11/v12-era projects with linked data up to v15.

迁移内嵌于二进制并按序应用，每条迁移的 FNV-1a 校验和记录在 `lorea_schema_migrations`。记录历史或校验和不符的数据库会被拒绝而非修复（fail-closed 漂移检测）；负 `user_version` 返回类型化错误而非 panic；升级前保留整库快照（只保留最近三份）。迁移样本证明 v1 与 v11/v12 时代的带关联数据项目可原位升级至 v15。

Domain tables, by area / 按领域的表：

| Area / 领域 | Tables / 表 |
| --- | --- |
| Projects and manuscript / 项目与正文 | `projects`, `chapters`, `chapter_groups`, `documents`, `app_state` |
| Anchors and annotations / 锚点与批注 | `anchors`, `annotations`, `entity_links`, `document_versions` |
| Lore / 设定 | `entities`, `aliases`, `tags`, `entity_tags`, `field_definitions`, `entity_field_values`, `entity_field_links`, `mention_candidates`, `assets`, `entity_images` |
| Materials / 素材 | `sources`, `source_tags`, `extractions`, `source_blocks`, `excerpts`, `excerpt_tags`, `excerpt_insertions` |
| Relations / 关系 | `relation_types`, `relations`, `graph_pins` |
| Story time / 故事时间 | `calendars`, `event_times` |

Document saves carry an exact expected revision; text, anchors and revision are committed in one transaction. A stale revision is rejected — the store never silently overwrites newer text. `verify_integrity` and the consistency report cover damaged or orphaned rows.

正文保存携带精确的期望版本；正文、锚点与版本在同一事务提交。版本过期会被拒绝——存储层从不静默覆盖更新的正文。`verify_integrity` 与一致性报告覆盖损坏或孤儿行。

## 5. Writing pipeline / 写作管线

The prose editor is GPUI's `EditorState` configured for writing: soft wrap, no line numbers, folding, auto-close, smart indent, indent guides or syntax highlighting. Plain forms use `InputState`. The editor event stream carries per-edit UTF-8 byte ranges with the post-edit Rope attached; the vendored patch adds the edit kind (`Input`/`Undo`/`Redo`) and a stable transaction id per typing run.

正文编辑器是面向写作配置的 GPUI `EditorState`：软换行，无行号、折叠、自动闭合、智能缩进、缩进参考线与语法高亮。普通表单使用 `InputState`。编辑器事件流携带逐编辑的 UTF-8 字节范围与编辑后 Rope；内置补丁额外提供编辑类型（`Input`/`Undo`/`Redo`）与每次输入过程的稳定事务 id。

The adapter replays ordinary edits through `Document::apply_edit` against the core revision, mapping all batches of one editor transaction into one core undo group, so one editor undo pops exactly that group. Undo/redo batches are not folded as new edits: the adapter verifies them against its mirror of the engine's undo/redo order and re-executes `Document::undo`/`redo`, checking the result. Any base-revision mismatch is a desync: the adapter stops persistence, surfaces the error state and never guess-rebuilds. Rescue export reads the live editor Rope, not the core replay.

适配器把普通编辑经 `Document::apply_edit` 按 core 版本重放，同一编辑器事务的所有批次映射为同一个 core 撤销组，因此一次编辑器撤销恰好弹出该组。撤销/重做批次不作为新编辑折叠：适配器对照自身维护的引擎撤销/重做顺序验证，调用 `Document::undo`/`redo` 并核对结果。任何基础版本不匹配即视为失同步：适配器停止持久化、上报错误态，绝不猜测重建。救援导出读取实时编辑器 Rope，而非 core 回放。

IME handling is pinned by [ADR-0002](adr/0002-gpui-base-precise-ime-and-scroll-patches.md): the vendored gpui-base emits buffered per-step composition edits instead of one document-wide replacement, reports unmark-only changes, and exposes `scroll_to_offset` for navigation with the display map. Anchor mutation is gated on `is_composing()`. Before a chapter switch, chapter trash, project switch or window close, the app ends the composition (`unmark_text`), drains pending edit events, then flushes saves; a drain timeout or any dirty/failed cached chapter blocks the release instead of losing text.

IME 处理由 [ADR-0002](adr/0002-gpui-base-precise-ime-and-scroll-patches.md) 固定：内置 gpui-base 发出缓冲的逐步组合编辑而非整章替换，上报仅 unmark 的变化，并公开 `scroll_to_offset` 供结合显示映射的导航。锚点变更在 `is_composing()` 期间被门控。切章、回收章节、切项目或关窗前，应用先结束组合（`unmark_text`）、排干待处理编辑事件、再冲刷保存；排干超时或任何缓存章节脏/失败都会阻止释放，而不是丢字。

Saves are debounced 500 ms with a 2 s force cap and run through the serial worker; each save carries `Exact(persisted_revision)`. Retryable failures keep the dirty buffer, re-arm the autosave countdown and retry with the same expected revision, so counted edits are never double-counted. The status bar shows a whole-second countdown; manual save reports “已保存 / Saved” only after a real commit receipt; a failed save keeps both the failure reason and the recovery export entry point; closing the window is blocked while text is unsaved.

保存以 500ms 去抖、2s 强制上限经串行 worker 执行；每次保存携带 `Exact(persisted_revision)`。可重试失败保留脏缓冲、重新武装自动保存倒计时并以同一期望版本重试，已计数编辑不会重复计数。状态栏显示整秒倒计时；手动保存只在真正收到提交回执后报“已保存 / Saved”；保存失败保留失败原因与救援导出入口；有未保存正文时关窗被阻止。

## 6. Anchors, annotations and links / 锚点、批注与链接

An anchor records a purpose (`Annotation`, `EntityName`, `ExcerptSource`, `ParagraphAssociation`), an immutable quote with prefix/suffix evidence, and a state (`Attached`, `Modified`, `Detached`, `NeedsReview`) over a UTF-8 byte range. Every text transaction shifts, narrows or detaches the anchors it touches; an `EntityName` anchor whose text changes becomes `NeedsReview` instead of moving silently.

锚点记录用途（`Annotation`、`EntityName`、`ExcerptSource`、`ParagraphAssociation`）、不可变引文与前缀/后缀证据，以及 UTF-8 字节范围上的状态（`Attached`、`Modified`、`Detached`、`NeedsReview`）。每次文本事务平移、收缩或分离其覆盖的锚点；文字被改写的 `EntityName` 锚点转为 `NeedsReview`，而不是悄悄移动。

All paths that write anchors share one `validate_anchors` gate: ranges must be ordered, in bounds, on UTF-8 boundaries, and `Attached` anchors must quote exactly their range. The gate runs in the full document save, the annotation bundle save and the entity-link bundle save, so a stale window can never persist an anchor that would make the chapter unreadable later.

所有写锚点的路径共用一道 `validate_anchors` 闸：范围必须有序、在界内、落在 UTF-8 边界上，且 `Attached` 锚点必须精确引用其范围。该闸在整章保存、批注包保存与实体链接包保存三处执行，过期窗口无法写出会让章节日后不可读的锚点。

Annotations carry a color (`yellow`/`green`/`blue`/`pink`), a resolved flag and an annotation history; the panel supports color filtering and rebinding to a new selection. Explicit lore links connect an `EntityName` anchor to an entity through `entity_links`; the lore detail lists appearances and backlinks, and link borders are redrawn immediately after restore or activation.

批注带颜色（`yellow`/`green`/`blue`/`pink`）、已解决标记与批注历史；面板支持颜色筛选与按新选区重绑。显式设定链接通过 `entity_links` 把 `EntityName` 锚点连到词条；设定详情列出出场与回查，恢复或激活后链接边框立即重绘。

## 7. History, backups and crash recovery / 历史、备份与崩溃恢复

Each document keeps up to 50 history checkpoints (`document_versions`: body snapshot plus metadata), created manually, on a background beat, before a restore, and on close. Deduplication is per `(document, revision)` with the first snapshot winning. Restoring a checkpoint first confirms there is nothing unsaved, writes a `before-restore` checkpoint, replaces the body and anchors — including re-mounting the snapshot's `EntityName` link anchors — then marks the document dirty so the restore itself is saved atomically. Undo/redo is cleared for that document after a restore.

每章最多保留 50 个历史检查点（`document_versions`：正文快照加元数据），来源包括手动、后台节拍、恢复前与关窗。去重按 `(document, revision)`，首个快照胜出。恢复检查点前先确认无未保存内容，写入 `before-restore` 检查点，替换正文与锚点（含重挂快照中的 `EntityName` 链接锚点），再把文档标记为脏，使恢复本身原子落库。恢复后该文档的撤销/重做被清空。

Crash recovery snapshots mirror dirty buffers into `<project>/recovery/<document>.json` at most every 5 seconds (temp file + rename), carrying the base revision, an RFC 3339 capture time and a SHA-256 text checksum; the file is removed after a real commit and verified on read. On open, snapshots newer than the stored document surface in a dialog offering “恢复为新章节 / Recover as new chapter” (a brand-new chapter, never an overwrite) or discard. The mirror rides the autosave tick and is best effort — it never blocks saving.

崩溃恢复快照最多每 5 秒把脏缓冲（临时文件加重命名）镜像到 `<project>/recovery/<document>.json`，携带基础版本、RFC 3339 捕获时间与 SHA-256 校验；真正提交后删除，读取时校验。打开项目时比已存正文更新的快照弹窗处置：“恢复为新章节”（全新章节，绝不覆盖）或丢弃。镜像挂在自动保存节拍上，尽力而为，绝不阻塞保存。

Backups are `.lorea-backup` zip archives produced from SQLite's online backup API, with a manifest carrying a SHA-256 per entry. Daily backups run on the background executor (first check about an hour after opening) and retain the newest 7; manual backup and restore verify the manifest and integrity before replacing anything, and the restore path opens the archive through the same `Store::open` checks as a normal project.

备份是由 SQLite 在线备份 API 生成的 `.lorea-backup` zip 归档，清单逐项记录 SHA-256。每日备份在后台执行器运行（打开约一小时后首次检查），保留最新 7 份；手动备份与恢复在替换任何内容前校验清单与完整性，恢复路径通过与非空项目相同的 `Store::open` 检查打开归档。

## 8. Lore subsystem / 设定子系统

Six entity kinds — person, place, organization, item, event, concept — share aliases, tags, introductions (each an own document with anchors), gallery images and typed fields: `Text`, `Number`, `Enum`, `EntityLink` and ordered `EntityLinks`. Field definitions are seeded per kind; values are JSON with a shared validation gate. Number values are stored as JSON numbers; event entities no longer render the legacy free-text `event.time` row — story time lives in the dedicated structured editor. Gallery images reference content-addressed assets (SHA-256).

六类词条——人物、地点、组织、物品、事件、概念——共享别名、标签、介绍（各自是带锚点的文档）、图集与类型字段：`Text`、`Number`、`Enum`、`EntityLink`、有序 `EntityLinks`。字段定义按类别播种；值为 JSON 并共用校验闸。数字值以 JSON number 保存；事件词条不再渲染遗留的自由文本 `event.time` 行——故事时间由专属结构化编辑器承担。图集图片引用内容寻址资源（SHA-256）。

Mention candidates are produced by scanning prose against names and aliases. Candidate rows are keyed by document, matcher version and byte range; a scan replaces the document's rows wholesale for the current matcher version, so stale revisions cannot survive. Confirming re-validates that the byte range still equals the name or an alias — otherwise “候选已过期，请重新扫描 / Candidate outdated; rescan” appears — and “ignore” is recorded only after the link write succeeds. Double-click editing opens the matching editor for the title, aliases, tags, every field type and gallery captions, behind a one-dialog-at-a-time guard.

候选提及由正文对照词条名与别名扫描产生。候选行以文档、匹配器版本与字节范围为键；一次扫描按当前匹配器版本整体替换该文档的候选行，旧版本行无法残留。确认前重新校验字节范围仍是词条名或别名——否则提示“候选已过期，请重新扫描 / Candidate outdated; rescan”；仅当链接写入成功后才记录“忽略”。标题、别名、标签、所有字段类型与图集说明均可双击进入对应编辑器，并受“一次一弹窗”守卫约束。

## 9. Materials and import / 素材与导入

Manuscript import brings an existing TXT/Markdown/DOCX novel in as a volume: the worker extracts, lines are split by heading markers (第 N 章/回/节/卷/部/篇 with separator guards, 序章/楔子/尾声/番外, Markdown hashes, English “Chapter N”), the plan is previewed per chapter, and commit writes the volume and chapter bodies with the original file untouched.

旧稿导入把已有 TXT/Markdown/DOCX 小说导入为卷：worker 提取、按标题行切分（带分隔符防误报的第 N 章/回/节/卷/部/篇、序章/楔子/尾声/番外、Markdown 标题、英文 Chapter N）、逐章预览后写入卷与正文，原文件不动。

Import is offline and subprocess-isolated: `lorea-app --import-worker` receives a JSON request, extracts TXT, DOCX, EPUB (spine order), text-layer PDF (per-page locators) or static HTML (no scripts executed), and returns JSON with blocks and locators. Stdout/stderr are drained by dedicated threads so responses larger than the pipe buffer cannot deadlock; worker panics and non-zero exits are returned as a real “文件解析失败 / file parse failed” reason. Extraction limits: 100 MiB file, 500 MiB decompressed, 100 MiB per archive entry, 5,000 archive entries, 20 M characters, 100,000 blocks, 2,000 PDF pages. TXT decoding tries UTF-8/UTF-16/GB18030; HTML decoding follows BOM → meta charset → GBK; EPUB hrefs are percent-decoded before path checks; over-limit ZIP entries are capped during extraction.

导入完全离线且子进程隔离：`lorea-app --import-worker` 接收 JSON 请求，提取 TXT、DOCX、EPUB（spine 顺序）、文本层 PDF（按页定位）或静态 HTML（不执行脚本），返回带块与定位的 JSON。stdout/stderr 由专用线程排空，超过管道缓冲的响应不会死锁；worker panic 与非零退出以真实的“文件解析失败 / file parse failed”原因返回。提取限额：100 MiB 文件、500 MiB 解压、单归档条目 100 MiB、5,000 归档条目、2,000 万字符、10 万块、2,000 PDF 页。TXT 解码尝试 UTF-8/UTF-16/GB18030；HTML 按 BOM → meta charset → GBK 解码；EPUB href 在路径检查前先百分号解码；超限 ZIP 条目在解压时封顶。

Imported text becomes a source with tags, split into extractions and blocks. Excerpt cards are editable, carry tags with AND filtering, and insert into prose as one `ExcerptInsertion` edit — a single undo removes the insertion. Assets (gallery images, imported files) are immutable and content-addressed.

导入文本成为带标签的来源，切分为提取与块。摘录卡可编辑、带 AND 筛选标签，并以单次 `ExcerptInsertion` 编辑插入正文——一次撤销即可移除。资源（图集图片、导入文件）不可变且内容寻址。

## 10. Search and export / 搜索与导出

Search is literal and scoped: current chapter, all prose, lore (names/aliases/introductions), materials (sources/excerpts) or everything. Results are grouped by kind with total-versus-shown counters; prose hits are capped at 20 per chapter so one noisy chapter cannot crowd out the rest, and totals are counted up to 10,000 per kind.

搜索为字面搜索并按范围过滤：当前章、全部正文、设定（名称/别名/介绍）、素材（来源/摘录）或全部。结果按类别分组并显示总数/已显示；每章正文命中上限 20，避免单章刷屏；每类总数最多统计 10,000。 Export produces TXT, Markdown or annotation lists; a rescue snapshot can be written from the live editor buffer with document ids, revisions and UTC time.

搜索为字面搜索并按范围过滤：当前章、全部正文、设定（名称/别名/介绍）、素材（来源/摘录）或全部；结果跳转到命中范围或设定详情。导出生成 TXT、Markdown 或批注清单；救援快照可从实时编辑器缓冲写出，携带文档 id、版本与 UTC 时间。

## 11. Relations and graph / 关系与关系图

Relations are typed (`relation_types`, ten built-in categories). Directed types carry forward/inverse labels (师父/徒弟); symmetric types (朋友/配偶) store exactly one canonical row with the smaller entity id first, enforced by database triggers. A relation may reference one prose link as evidence; when that link disappears the reference detaches (`ON DELETE SET NULL`). Relations whose endpoints are soft-deleted are surfaced by the consistency report rather than deleted silently.

关系是类型化的（`relation_types`，十个内置类别）。有向类型带正/反称谓（师父/徒弟）；对称类型（朋友/配偶）只存一条规范行，较小实体 id 在前，由数据库触发器强制。关系可引用一条正文链接作为证据；链接消失时引用自动解除（`ON DELETE SET NULL`）。端点被软删的关系由一致性报告提示，而非静默删除。

The graph shows a focused projection: breadth-first within one or two hops, capped at 200 nodes with the focus always kept first, edges kept only between retained nodes. Layout is a pure function of stored relations and pins, so the same data always produces the same positions. Pins persist per entity; a pin is recorded only after 4 px of drag, offers “取消图钉 / Unpin”, and the canvas reuses one camera transform for painting and hit testing (pan, cursor-centered wheel zoom clamped to 0.35–2.5, node dragging in world units). Drag state is cleaned when the pointer leaves the canvas.

关系图展示聚焦投影：一跳或两跳内广度优先，上限 200 节点且焦点恒在首位，边只保留在保留集之间。布局是已存关系与图钉的纯函数，同一数据总产生相同位置。图钉按词条持久；位移超过 4px 才记录图钉，焦点节点提供“取消图钉 / Unpin”；画布绘制与命中共用同一相机变换（平移、光标中心滚轮缩放到 0.35–2.5、节点按世界坐标拖动）。指针离开画布时清理拖拽状态。

## 12. Story time, timeline and consistency / 故事时间、时间线与一致性

Story time is stored as a signed minute tick inside a calendar — never derived from prose. Two calendar shapes exist: a relative story-day calendar (day N = N × minutes-per-day at the store contract) and a fixed uniform calendar (months × days, each day equal). Event times carry a precision (`Minute`/`Day`/`Month`/`Year`), an explicit `tie_order` for same-tick ordering, an optional display label and a hidden flag; unknown time is the absence of a row. Hiding never deletes; hidden rows keep participating in storage but are filtered in projections. Database triggers ensure only `Event` entities can have event times.

故事时间以历法内的有符号分钟 tick 保存——绝不由正文推导。历法有两种形态：相对故事日历（按存储层契约，第 N 日 = N × 每日分钟数）与均质固定历（月 × 日，每天等长）。事件时间携带精度（`Minute`/`Day`/`Month`/`Year`）、同刻显式 `tie_order`、可选显示标签与隐藏标记；未知时间即没有行。隐藏从不删除；隐藏行仍参与存储，只在投影中过滤。数据库触发器保证只有 `Event` 词条拥有事件时间。

The timeline lists events by calendar, tick and tie order, with a separate unknown-time group; sorting matches the store order (relative calendars first). The event-time editor is shared between the timeline and the lore detail and preserves the hidden flag as part of the draft. Fixed-calendar saves parse all five fields jointly and reject empty or non-numeric input instead of silently defaulting to the epoch. Calendars are created in-app; a fixed calendar requires months and days per month.

时间线按历法、tick 与同刻顺序列出事件，未知时间单独成组；排序与存储层一致（相对历在前）。事件时间编辑器在时间线与设定详情间共用，并把隐藏标记作为草稿的一部分保留。固定历保存联合解析五个字段，空值或非数字直接报错，而不是静默落到纪元。历法在应用内创建；固定历必须给出月数与每月天数。

The consistency report is deterministic and reads only structured data: deleted relation endpoints, prose links whose target was deleted, invalid field JSON, event times pointing at non-events and event times with a missing calendar. Checks that would require parsing prose — birth-after-event and prose contradictions — are listed explicitly as “unknown” rather than inferred.

一致性报告是确定性的且只读结构化数据：已删关系端点、目标已删的正文链接、非法字段 JSON、指向非事件词条的事件时间、引用缺失历法的事件时间。需要解析自由文本的检查——出生晚于事件与正文矛盾——被明确列为“未知”，绝不推断。

## 13. Testing and quality gates / 测试与质量门槛

The workspace carries 189 tests: core transaction/anchor unit tests; store tests covering saves and stale revisions, annotation/link bundles, history, backups integrity, materials, search, relations semantics (inverse labels, symmetric canonical rows with trigger rejection), story time (signed ticks, fixed-calendar round trips, overflow rejection, hidden round trips), consistency, and migration fixtures (v1 in place; v11/v12 with linked data up to v15); GPUI integration tests for the workbench, lore, annotations, timeline, relations and project switching; and an ADR-0002 harness driving the real `InputHandler` protocol for IME/unmark/scroll patches. All fixtures use generated text only.

工作区共 168 项测试：core 事务/锚点单元测试；store 覆盖保存与旧版本拒绝、批注/链接包、历史、备份完整性、素材、搜索、关系语义（正反称谓、对称规范行与触发器拒绝）、故事时间（有符号 tick、固定历往返、溢出拒绝、隐藏往返）、一致性与迁移样本（v1 原位；v11/v12 带关联数据升到 v15）；GPUI 集成测试覆盖工作台、设定、批注、时间线、关系与项目切换；以及 ADR-0002 挂具驱动真实 `InputHandler` 协议验证 IME/unmark/滚动补丁。全部样本仅使用自造文本。

Every delivery runs: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, then `cargo build -p lorea-app --release --locked`. The packaged executable's SHA-256 is recorded in `release/README.md` each round.

每次交付执行：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`，然后 `cargo build -p lorea-app --release --locked`。打包可执行文件的 SHA-256 每轮记录在 `release/README.md`。

Limits of automation: the relation-graph canvas is verified through pure layout/camera unit tests and UI-state tests, not physical pointer injection; physical IME must be verified on a real device; macOS requires its own host.

自动化的边界：关系图画布由纯布局/相机单元测试与 UI 状态测试验证，不做物理指针注入；物理输入法须在真机验证；macOS 需要其自身主机。

## 14. Build, packaging and offline guarantee / 构建、打包与离线保证

Toolchain: Rust 1.96.1 MSVC x64, edition 2024. Direct third-party dependencies are pinned exactly; `Cargo.lock` is committed and builds use `--locked`. `vendor/gpui-base` is gpui-base 0.9.1 with the ADR-0002 patches and stays at version 0.9.1. The release profile uses thin LTO with one codegen unit. The executable is not committed; `release/` carries only the per-round README with the checksum and verification steps, and a fresh clone rebuilds with `cargo build -p lorea-app --release --locked`.

工具链：Rust 1.96.1 MSVC x64、edition 2024。直接第三方依赖精确固定；`Cargo.lock` 入库且构建一律 `--locked`。`vendor/gpui-base` 为带 ADR-0002 补丁的 gpui-base 0.9.1，版本号保持 0.9.1。release profile 使用 thin LTO 与单 codegen unit。可执行文件不入库；`release/` 只保留含校验和与验证步骤的每轮 README，新克隆用 `cargo build -p lorea-app --release --locked` 重建。

The runtime is offline by construction: no accounts, telemetry, cloud calls, AI APIs or remote material fetching exist in the code, and no network client is compiled into the Windows binary. The `gpui-pre-reqwest` stack resolved into `Cargo.lock` is declared upstream under `cfg(target_family = "wasm")` only; see [DEPENDENCIES.md](DEPENDENCIES.md) for the source review and the packaged notice inventory.

运行时在构建层面即离线：代码中不存在账号、遥测、云调用、AI API 或远程素材抓取，Windows 二进制不编译任何网络客户端。`Cargo.lock` 中的 `gpui-pre-reqwest` 栈仅因上游在 `cfg(target_family = "wasm")` 下声明而存在；源码审查与打包通告清单见 [DEPENDENCIES.md](DEPENDENCIES.md)。

## 15. Known limits / 已知边界

- Real-device physical IME (including rapid composition cancel and window switching) and macOS Apple Silicon remain final-acceptance items. / 真机物理输入法（含快速取消组合与窗口切换）与 macOS Apple Silicon 仍属最终验收。
- Release performance baselines are not yet measured: 100-chapter/1M-character projects, search P95 at 100k/500k hits, 1,000-image galleries, 200/500-node graphs and maximum autosave latency. / 发布性能基线尚未测量：100 章/百万字项目、10 万/50 万命中搜索 P95、千图图库、200/500 节点关系图与最大自动保存延迟。
- The A01–A35 acceptance matrix has been verified per-step at store/UI-state level; a full on-screen author session is still required by Task 10. / A01–A35 验收矩阵已按步骤在 store/UI 状态层验证；Task 10 仍要求完整实屏作者流程。
- The round-17 crash-recovery acceptance session verified the packaged binary on screen (see [ACCEPTANCE.md](ACCEPTANCE.md) round 17); physical-IME candidate paging, composition cancel on chapter switch, DPI sweeps and macOS remain real-device items.
- Round-16 review deferred 13 items, including one product decision: the relative-calendar “story day” input currently stores the entered number as a raw tick, while the store contract defines day N = N × minutes-per-day; the two scales should be reconciled with a data migration before any relative-calendar conversion is added. / 第 16 轮审读缓办 13 项，其中一项待产品决策：相对历“故事日”输入当前把输入整数原样存为 tick，而存储层契约定义第 N 日 = N × 每日分钟数；在引入任何相对历换算前，应以数据迁移统一两套口径。