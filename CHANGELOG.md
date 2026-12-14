# Changelog / 更新日志

All notable changes to Lorea are documented here. Versions follow [Semantic Versioning](https://semver.org/); releases target Windows x64 first. Per-round engineering evidence lives in [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md).

本文件记录 Lorea 的全部显著变更。版本遵循[语义化版本](https://semver.org/)；发布以 Windows x64 优先。逐轮工程证据见 [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md)。

## [1.0.0] - 2026-12-15

First stable release of the v1 feature set. / v1 功能集的首个稳定版。

### Added / 新增

- **Crash-recovery snapshots / 崩溃恢复快照** — dirty buffers are mirrored into `recovery/` at most every 5 s via atomic writes and removed after a real commit; on open, newer snapshots surface in a dialog to preview, restore or discard instead of being silently dropped. / 脏缓冲最多每 5 秒原子镜像到 `recovery/`，真正提交后删除；打开项目时发现更新的快照会弹窗预览/恢复/丢弃，绝不静默丢弃。
- **Manuscript import / 旧稿导入** — bring an existing TXT / Markdown / DOCX novel into a project as a volume with chapters: worker-subprocess extraction, heading-based chapter splitting (第 N 章/回/节/卷/部/篇, 序章/楔子/尾声/番外, Markdown headings, English “Chapter N”), preview with per-chapter counts, and the original file is never modified. / 将已有 TXT / Markdown / DOCX 小说导入为卷与章节：worker 子进程提取、按标题行切分、逐章字数预览，原文件不动。
- **Search improvements / 搜索改进** — per-chapter prose hits raised from 5 to 20, results grouped by kind (prose / annotations / lore / materials), and total-vs-shown counters so truncation is visible. / 每章正文命中由 5 提至 20，结果按类别分组，并显示“总数/已显示”计数。
- **Performance baseline / 性能基线** — an offline harness (`cargo run -p lorea-app --release --example perf_baseline`) measuring store open, chapter list/load, save commit, full-book search and core edit/undo, recorded in `docs/PERFORMANCE.md`. / 离线基线挂具，测量存储打开、章节列表/载入、保存提交、全书搜索与 core 编辑/撤销，记录于 `docs/PERFORMANCE.md`。

### Fixed / 修复

- **Anchor rebind versus undo history / 锚点重绑与撤销历史的冲突** — undoing an edit that predates an annotation rebind used to restore the anchor's pre-edit range while its quote was already rebound, leaving an `Attached` anchor whose quote no longer matched its range and making every subsequent save fail. Anchor changes now carry a binding generation, and history records only restore exact states for the generation they were recorded in; stale generations keep plain positional mapping. / 撤销早于批注重绑的编辑会把锚点恢复到旧范围而引文已是新位置的，产生引文与范围不符的 `Attached` 锚点并导致后续保存全部失败。锚点变更现携带绑定代际，历史记录只在代际匹配时恢复精确状态，过期代际保留普通位置映射。
- **Backup scheduling / 备份时机** — the day's backup now fires about 2 minutes after the session's first modification (previously the first check came ~1 hour after opening, so short sessions could end with no backup). / 当日备份改为会话首次修改约 2 分钟后触发（此前首次检查在打开约一小时后，短会话可能没有备份）。
- **Config durability / 配置持久化** — the app config is now written atomically (temp file + rename), so an interrupted write can no longer corrupt recents or window settings. / 应用配置改为原子写入（临时文件加重命名），中断的写入不再损坏最近项目或窗口设置。
- **Import worker output caps / 导入 worker 输出上限** — the parent bounds the worker's stdout/stderr reads (128 MiB / 4 MiB) and terminates an overflowing worker with a clear error instead of ballooning memory. / 父进程对 worker stdout/stderr 设置上限（128 MiB / 4 MiB），超限终止并以明确错误返回，而非内存膨胀。

### Changed / 变更

- Workspace version bumped to 1.0.0. / 工作区版本升至 1.0.0。

## [0.1.0] - 2026-12-05

Development releases through the v1 feature set (rounds 1–15): writing workbench with autosave/history/backups, annotations and anchored lore links, six-kind lore with fields/galleries/mention candidates, offline materials pipeline, typed relations with a focused deterministic graph, story time with fictional calendars and a deterministic consistency report. Round-by-round evidence in [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md).

/v1 功能集的开发期交付（第 1–15 轮）：写作工作台与自动保存/历史/备份、批注与锚定设定链接、六类设定库与字段/图集/候选提及、离线素材管线、类型化关系与聚焦确定性关系图、架空历法故事时间与确定性一致性报告。逐轮证据见 [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md)。
