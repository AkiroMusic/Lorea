# Lorea

[![Release](https://img.shields.io/github/v/release/AkiroMusic/Lorea)](https://github.com/AkiroMusic/Lorea/releases)
[![License](https://img.shields.io/github/license/AkiroMusic/Lorea?label=License)](LICENSE)

A fully offline, native Chinese-novel writing studio built with Rust and GPUI. Every project is a local `.lorea` folder backed by SQLite, and nothing leaves the machine — no accounts, no cloud, no telemetry, no AI APIs. Data safety is the first priority: exact-revision atomic saves, autosave that retries instead of giving up, finite history checkpoints and verified project backups.

> **Developer**: [Akiro](https://akiromusic.com) (AkiroMusic) · Contact: [akiromusic@qq.com](mailto:akiromusic@qq.com)

> **Status**: the v1 feature set is complete and passed preliminary acceptance on 2026-12-12. Final acceptance remains open for real-device physical IME, a macOS Apple Silicon build and release performance baselines. Windows 11 x64 is the verified platform; per-round evidence lives in [docs/ACCEPTANCE.md](docs/ACCEPTANCE.md).

---

## Features

| Category | Capabilities |
|----------|-------------|
| **Writing** | VS Code/Obsidian-style nested manuscript tree with volumes and drag reordering; focus-first editor with soft wrap and no syntax noise; immersive mode; adjustable typography (font size, line height, content width, CJK serif fallback chain); whole-second autosave countdown in the status bar |
| **Data safety** | Exact-revision atomic saves through a serial save worker; automatic retry after transient failures; crash-recovery snapshots mirrored to the project every 5 s and surfaced on the next open; rescue export from the live editor buffer; up to 50 history checkpoints per chapter with full restore; verified `.lorea-backup` archives with retention and batch cleanup |
| **Annotations & links** | Four-color annotations with live highlights, filters and history; rebinding; explicit lore links anchored to quoted prose that turn “needs review” instead of silently drifting |
| **Lore** | Six entity kinds (person, place, organization, item, event, concept) with aliases, tags, typed fields (text, number, enum, single- and multi-target entity links), introductions, galleries, appearances/backlinks, and mention candidates that require explicit confirmation |
| **Materials & migration** | Offline import of TXT, DOCX, EPUB, text-layer PDF and static HTML into tagged sources; excerpts with AND tag filtering; insertion into prose as a single undoable edit; **manuscript import** that turns an existing TXT/Markdown/DOCX novel into volumes and chapters after a per-chapter preview (the original file is untouched) |
| **Search** | Literal search across the current chapter, all prose, lore, materials or everything, with direct navigation to the matched range |
| **Relations** | Typed relations with forward/inverse labels; symmetric types stored as one canonical row; prose-link evidence; focused deterministic graph (one/two hops, pan, cursor-centered zoom, draggable persistent pins) |
| **Story time** | Relative story-day or fixed fictional calendars; signed minute ticks; same-tick ordering; hiding without deleting; deterministic consistency report that says “unknown” instead of guessing from prose |
| **Export** | TXT, Markdown and annotation exports |

---

## Build and run

Requirements: Windows 10/11 x64 with the MSVC toolchain, and Rust 1.96.1 (edition 2024). Third-party versions are pinned exactly and resolved through the committed `Cargo.lock`; always build with `--locked`.

```sh
# From the repository root
cargo build -p lorea-app --release --locked
target\release\lorea-app.exe
```

## Download / 下载

Grab the latest portable build from the [Releases](https://github.com/AkiroMusic/Lorea/releases) page: `Lorea-v1.0.0-windows-x64.zip` with `SHA256SUMS.txt` and `THIRD_PARTY_NOTICES.txt`. Unzip anywhere and run `lorea-app.exe` — no installer, no admin rights.

从 [Releases](https://github.com/AkiroMusic/Lorea/releases) 页获取最新便携版：`Lorea-v1.0.0-windows-x64.zip` 附 `SHA256SUMS.txt` 与 `THIRD_PARTY_NOTICES.txt`。解压到任意目录运行 `lorea-app.exe`——无需安装器与管理员权限。

The executable is not committed. A fresh clone contains only `release/README.md`; rebuild locally with the command above. Each delivery round refreshes [release/](release/README.md) with the packaged executable, its SHA-256 and verification notes.

Validation gates run before every delivery:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build -p lorea-app --release --locked
```

### Project layout

| Path | Role |
|------|------|
| `crates/lorea-core` | Dependency-free text transactions, UTF-8 anchor mapping and undo history |
| `crates/lorea-store` | SQLite persistence, checksummed migrations, search, relations, story time, materials and the consistency report |
| `crates/lorea-import` | Offline TXT/DOCX/EPUB/PDF/HTML extraction, run as a bounded subprocess |
| `crates/lorea-app` | GPUI application: workbench, editor adapter, save/import workers, all workspaces and export |
| `migrations/` | Embedded SQL migrations 0001–0015 with checksums |
| `vendor/gpui-base` | Pinned upstream with the precise-IME/scroll patches from ADR-0002 |
| `docs/` | Technical design, acceptance evidence, ADRs and dependency inventory |

---

## Documentation

- [Technical design](docs/ARCHITECTURE.md) — process model, storage, writing pipeline, anchors, history/backups, lore, materials, relations, story time, testing.
- [Acceptance](docs/ACCEPTANCE.md) — per-round evidence and exit criteria.
- [Editor adapter contract](docs/EDITOR-ADAPTER.md) — the binding between editor events, core transactions and persistence.
- [Dependencies and licenses](docs/DEPENDENCIES.md) — pinned versions, source review and the offline lockfile note.
- [ADRs](docs/adr/) — phase-zero boundaries and the gpui-base patch decision.
- [Performance baseline](docs/PERFORMANCE.md) — measured open/search/save/edit numbers with the reproducible harness.
- [Runtime evidence](docs/SPIKE-RESULTS.md) — commands and observations from verification runs.
- [Development plan](Lorea_Development_Plan.md) — the complete product specification and task list.

## Offline guarantee

The runtime is offline by construction: no network client is compiled into the Windows binary, and there are no accounts, telemetry, cloud services, AI APIs or remote material fetching. The `gpui-pre-reqwest` stack appears in `Cargo.lock` only because one upstream asset crate declares it under `cfg(target_family = "wasm")`; Windows builds do not compile it. See [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md) for the source-level review.

## Known limitations

- Final acceptance items: real-device physical IME, macOS Apple Silicon build, and release performance baselines (100-chapter/1M-character projects, search P95, large galleries, 200/500-node graphs).
- The relation-graph canvas is covered by deterministic layout/camera unit tests plus UI-state tests, not physical pointer automation.
- On-screen GUI re-verification is performed per release round rather than in the automated gate.

---

## 中文简介

Lorea 是面向长篇中文小说的单用户桌面应用，使用 Rust 与 GPUI 构建。每个项目都是本地 `.lorea` 文件夹加一个 SQLite 数据库，任何数据都不离开本机：无账号、无云、无遥测、无 AI API。最高优先级是数据安全——正文与批注锚点在精确版本校验下原子写入，保存失败自动重试，破坏性操作由有限历史检查点与可校验的项目备份兜底。

当前 v1 功能集已完成，并于 2026-12-12 通过初步验收。最终验收仍待：真机物理输入法、macOS Apple Silicon 构建与发布性能基线。已验证平台为 Windows 11 x64。

### 功能

| 类别 | 能力 |
|------|------|
| **写作** | VS Code/Obsidian 式嵌套正文树（卷分组、拖拽排序）；专注优先编辑器（软换行、无语法噪声）；沉浸模式；可调排版（字号、行距、版心宽度、中文衬线回退链）；状态栏整秒自动保存倒计时 |
| **数据安全** | 经串行保存 worker 的精确版本原子保存；瞬时失败自动重试；崩溃恢复快照每 5 秒镜像到项目内并在下次打开时提示；从实时编辑器缓冲导出救援副本；每章最多 50 个历史检查点可完整恢复；可校验的 `.lorea-backup` 备份含保留轮转与批量清理 |
| **批注与链接** | 四色批注与实时高亮、筛选、历史与重绑；锚定正文引文的显式设定链接，文字被改写时转“待复核”而非悄悄漂移 |
| **设定** | 六类词条（人物、地点、组织、物品、事件、概念）带别名、标签、类型字段（文本、数字、枚举、单/多目标词条链接）、介绍、图集、出场回查，以及需显式确认的候选提及 |
| **素材与迁移** | 离线导入 TXT、DOCX、EPUB、文本层 PDF 与静态 HTML 为带标签来源；摘录支持 AND 标签筛选；插入正文为一次可撤销编辑；**旧稿导入**把已有 TXT/Markdown/DOCX 小说经逐章预览转为卷与章节（原文件不动） |
| **搜索** | 字面搜索覆盖当前章、全部正文、设定、素材或全部，并直接跳转命中范围 |
| **关系** | 类型化关系带正/反称谓；对称类型只存一条规范行；正文链接证据；聚焦确定性关系图（一/两跳、平移、光标中心缩放、可拖动持久图钉） |
| **故事时间** | 相对故事日或均质固定架空历法；有符号分钟 tick；同刻排序；隐藏而不删除；确定性一致性报告，对自由文本明确报“未知”而不猜测 |
| **导出** | TXT、Markdown 与批注导出 |

### 构建与运行

环境要求：Windows 10/11 x64（MSVC 工具链）与 Rust 1.96.1（edition 2024）。第三方版本精确固定并经仓库内 `Cargo.lock` 解析；请始终使用 `--locked` 构建。

```sh
cargo build -p lorea-app --release --locked
target\release\lorea-app.exe
```

可执行文件不入库，新克隆的 `release/` 仅有 `release/README.md`；每轮交付会刷新该目录，附带打包可执行文件、SHA-256 与验证说明。

### 文档

- [技术设计](docs/ARCHITECTURE.md) — 进程模型、存储、写作管线、锚定、历史/备份、设定、素材、关系、故事时间与测试。
- [验收记录](docs/ACCEPTANCE.md) — 逐轮证据与退出条件。
- [编辑器适配契约](docs/EDITOR-ADAPTER.md)、[依赖与许可](docs/DEPENDENCIES.md)、[ADR](docs/adr/)、[运行证据](docs/SPIKE-RESULTS.md)、[开发规划](Lorea_Development_Plan.md)。

### 离线保证

运行时在构建层面即离线：Windows 二进制不编译任何网络客户端，也没有账号、遥测、云服务、AI API 或远程素材抓取。`Cargo.lock` 中的 `gpui-pre-reqwest` 栈仅因某个上游资源 crate 在 `cfg(target_family = "wasm")` 下声明而存在，Windows 构建不编译它。

### 已知边界

最终验收项：真机物理输入法、macOS Apple Silicon 构建与发布性能基线（100 章/百万字项目、搜索 P95、大图库、200/500 节点关系图）。关系图画布由确定性布局/相机单元测试与 UI 状态测试覆盖，未做物理指针自动化；实屏 GUI 复验按每个发布轮次执行。

---

## License / 许可证

Apache License 2.0 — see [LICENSE](LICENSE). Third-party dependency licenses and the packaged notice inventory are tracked in [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md).

Copyright © 2026 [Akiro](https://akiromusic.com) (AkiroMusic).

本项目基于 [Apache License 2.0](LICENSE) 授权发布。第三方依赖许可与打包通告清单见 [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md)。

版权所有 © 2026 [Akiro](https://akiromusic.com)（AkiroMusic）。