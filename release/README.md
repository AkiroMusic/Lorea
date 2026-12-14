# Lorea release artifacts / Lorea 发布产物

This directory holds the current Windows application for direct verification. Refreshed every delivery round.

本目录存放可直接验证的 Windows 应用，每轮交付更新。

## Build / 构建

2026-12-15 · round 17 / v1.0.0 stability round and release. Command: `cargo build -p lorea-app --release --locked`.

2026-12-15 · 第 17 轮 / v1.0.0 稳定轮与发布。构建命令同上。

- `lorea-app.exe`: Windows x64 application, offline at runtime. / Windows x64 应用，运行时离线。
- SHA-256: `2CC6385C2584F96BF987382A66D3AEF8771A831E705C44822EE0F6E74214690A`
- Validation: 189 workspace tests pass; fmt and warning-free Clippy pass; the packaged binary was accepted through an on-screen computer-use session (see docs/ACCEPTANCE.md round 17). / 验证：189 项工作区测试通过，fmt 与禁止警告的 Clippy 通过；打包产物经实屏 computer-use 会话验收（见 docs/ACCEPTANCE.md 第 17 轮）。

## What changed this round / 本轮变化

1. **Anchor rebind versus undo / 重绑与撤销** — undoing an edit that predated an annotation rebind restored the anchor's pre-edit range under its rebound quote, leaving an `Attached` anchor whose quote no longer matched its range and blocking every save. Anchor changes now carry a binding generation; history only restores exact states for its own generation, stale ones keep positional mapping. / 撤销早于批注重绑的编辑会把锚点恢复到旧范围而引文已是新位置，产生阻断保存的 `Attached` 错配。锚点变更现携带绑定代际；历史只在同代际恢复精确状态，过期代际保留位置映射。
2. **Crash-recovery snapshots / 崩溃恢复快照** — dirty buffers are mirrored to `recovery/` at most every 5 s (atomic rename, SHA-256 checksum) and removed after a real commit; on open, newer snapshots surface in a dialog with “Recover as new chapter” (never an overwrite) or discard. The first mirror implementation never wrote a file (document-id lookup into a chapter-id-keyed map) — caught by on-screen acceptance and fixed with a fixture-level integration test. / 脏缓冲最多每 5 秒原子镜像到 `recovery/`（含 SHA-256 校验），提交后删除；打开时更新快照弹窗“恢复为新章节”（绝不覆盖）或丢弃。首版镜像从不写文件（按文档 id 查找章节 id 键控映射）——实屏验收抓出并修复，配挂具级集成测试。
3. **Manuscript import / 旧稿导入** — TXT/Markdown/DOCX novels enter as a volume: worker extraction, heading-based chapter splitting with prose false-positive guards, per-chapter preview, then commit; the original file is untouched. / TXT/Markdown/DOCX 小说导入为卷：worker 提取、按标题行切分（带正文误报防护）、逐章预览后写入；原文件不动。
4. **Search grouping / 搜索分组** — results grouped by kind with total-vs-shown counters; per-chapter prose hits raised 5 → 20. / 结果按类别分组并显示总数/已显示；每章正文命中 5 → 20。
5. **Hardening / 加固** — atomic app-config writes; import-worker output capped (128 MiB response / 4 MiB log, kill on overflow); the day's backup fires ~2 minutes after the first modification; version 1.0.0 with CHANGELOG and THIRD_PARTY_NOTICES. / 配置原子写入；导入 worker 输出上限（128 MiB / 4 MiB，超限终止）；当日备份在首次修改约 2 分钟后触发；版本 1.0.0 附 CHANGELOG 与第三方声明。
6. **Performance baseline / 性能基线** — docs/PERFORMANCE.md records the measured offline baseline (1M chars: open p95 2.6 ms, search p95 4.2 ms, save p95 3.2 ms; 3M chars: search p95 15.9 ms). / docs/PERFORMANCE.md 记录实测离线基线（100 万字：打开 p95 2.6ms、搜索 p95 4.2ms、保存 p95 3.2ms；300 万字：搜索 p95 15.9ms）。

## Verify / 验证

1. 写作中（真实输入法或键盘）约 6 秒后强杀进程：重新打开项目会出现“检测到未保存的恢复快照”弹窗；点“恢复为新章节”得到一个内容与快照一致的新章节，原章节不动。 / Type for a few seconds (real IME or keyboard), force-kill the process: reopening the project shows the recovery dialog; “Recover as new chapter” creates a new chapter with the snapshot text, leaving the original untouched.
2. 章节树“+”菜单 →“导入旧稿…”：选择 TXT/MD/DOCX，预览章节数与字数后确认，出现新卷与章节。 / Chapter tree “+” menu → “导入旧稿…”: pick a TXT/MD/DOCX, confirm the preview, and a new volume with chapters appears.
3. 全书搜索“设定/正文/批注/素材”分组与总数提示。 / Global search shows kind sections with totals.
4. 打开项目约 2 分钟且有修改后，backups/ 出现当日备份。 / About 2 minutes after the first modification, today's backup appears in backups/.

## Evidence and limits / 证据与边界

Automated: 189 workspace tests on the full gate (fmt, Clippy `-D warnings`); round-17 additions include the rebind regression matrix, the fixture-level recovery-mirror test (real InputHandler → tick mirror → clear after commit), manuscript-split and commit tests, search totals tests and atomic-config tests. On-screen: the packaged binary was driven through project create/resume, chapter rename, real-IME prose editing (composition live, commit clean), lore double-click editing, timeline negative story days, grouped search, manuscript import and the full crash-recovery chain (snapshot appeared → force kill → relaunch → dialog → recover as new chapter → snapshot discarded). Limits: physical-IME candidate paging, composition cancel on chapter switch, DPI sweeps and macOS remain real-device final-acceptance items; scrolling and gallery visuals were not exercised on screen. / 自动化：全量门槛 189 项工作区测试（fmt、Clippy `-D warnings`）；第 17 轮新增重绑回归矩阵、挂具级恢复镜像测试（真实 InputHandler → 节拍镜像 → 提交后清除）、旧稿切分与入库、搜索总数与原子配置测试。实屏：打包产物完整走过项目创建/继续、章节重命名、真实输入法正文编辑（组合实时、提交干净）、设定双击编辑、时间线负故事日、分组搜索、旧稿导入与崩溃恢复全链（快照出现 → 强杀 → 重启 → 弹窗 → 恢复为新章节 → 快照丢弃）。边界：真机输入法候选翻页、组合态切章取消、DPI 档位与 macOS 仍属最终验收；本轮实屏未覆盖滚动与图库视觉。
