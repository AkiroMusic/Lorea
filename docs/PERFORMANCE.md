# Performance baseline / 性能基线

Offline measurements from the release build, taken 2026-12-15 on the development host. Numbers come from the reproducible harness in `crates/lorea-app/examples/perf_baseline.rs` (store/core layers) and `crates/lorea-app/tests/performance_100k.rs` (editor-adapter level with the real GPUI `EditorState`). Re-run either one to reproduce; commands are at the bottom.

/ 来自 release 构建的离线实测，2026-12-15 于开发主机。数字来自可复现挂具 `crates/lorea-app/examples/perf_baseline.rs`（存储/core 层）与 `crates/lorea-app/tests/performance_100k.rs`（挂载真实 GPUI `EditorState` 的编辑器适配层）。两者均可复现，命令见文末。

## Machine / 机器

| Item | Value |
| --- | --- |
| CPU | Intel Core Ultra 9 285H |
| RAM | 31.5 GB |
| OS | Windows 11 x64 (26200) |
| Build | `cargo build --release --locked`, thin LTO, 1 codegen unit |
| Storage | NVMe SSD (development drive) |

## Results / 结果

### Store and core layers / 存储与 core 层

Synthetic project: 100 chapters × 10,000 chars (≈1.0M chars / ≈30 MB UTF-8 body text). "Full-book search" scans every chapter body for a 7-char literal query (limit 60).

合成项目：100 章 × 10,000 字符（约 100 万字 / 正文约 30 MB UTF-8）。“全书搜索”对全部章节正文做 7 字符字面查询（上限 60 条）。

| Operation / 操作 | p50 | p95 | max | n |
| --- | --- | --- | --- | --- |
| Store open (warm) / 项目重开 | 1.67 ms | 2.60 ms | 2.60 ms | 5 |
| Chapters list / 章节列表 | 0.04 ms | 0.09 ms | 0.11 ms | 20 |
| Chapter load (store-level switch) / 逐章载入 | 0.06 ms | 0.09 ms | 0.16 ms | 100 |
| Save commit / 保存提交 | 2.00 ms | 3.15 ms | 15.0 ms | 60 |
| Full-book search / 全书搜索 | 3.50 ms | 4.17 ms | 4.18 ms | 40 |
| core apply_edit (100k-char chapter, 200 anchors, insert at start) / 长章编辑 | 0.03 ms | 0.06 ms | 0.09 ms | 300 |
| core undo / 撤销 | 0.01 ms | 0.01 ms | 0.03 ms | 300 |

### Stress variant / 压力档

100 chapters × 30,000 chars (≈3.0M chars). / 100 章 × 30,000 字符（约 300 万字）。

| Operation / 操作 | p50 | p95 | max | n |
| --- | --- | --- | --- | --- |
| Store open (warm) | 1.46 ms | 1.97 ms | 1.97 ms | 5 |
| Chapter load | 0.24 ms | 0.31 ms | 0.37 ms | 100 |
| Save commit | 1.95 ms | 6.54 ms | 7.41 ms | 30 |
| Full-book search | 12.9 ms | 15.9 ms | 22.0 ms | 40 |

### Editor-adapter level / 编辑器适配层

Real GPUI `EditorState` mounted in the test harness, 100k-char Chinese chapter (`tests/performance_100k.rs`):

真实 GPUI `EditorState` 挂载于测试挂具，10 万字中文单章（`tests/performance_100k.rs`）：

| Operation / 操作 | Value |
| --- | --- |
| Chapter load including `EditorState::new` / 载入含编辑器构建 | 11.3 ms |
| 20 short save commits on 100k chars / 20 次短保存提交（均值/最大） | 8.9 ms / 9.6 ms |

## Against the acceptance targets / 对照验收目标

| Target / 目标 | Measured / 实测 | Margin / 余量 |
| --- | --- | --- |
| 1M-char project open ≤ 2 s | 2.6 ms | ~770× |
| 1M-char full-book search ≤ 300 ms | 4.2 ms (3M-char: 15.9 ms) | ~70× / ~19× |
| 100k-char chapter input P95 ≤ 50 ms (core edit path) | 0.06 ms | ~830× |

## Method and limits / 方法与边界

- All runs are in-process on the store/core API or the test-mounted editor; no GUI frame pipeline, physical keyboard, or IME is involved, so end-to-end input latency is **not** claimed here. The 100k-char editor-adapter probe covers load and commit cost only.
- The full-book search loads every chapter (`Store::load`) per query; with the projection cache disabled in this harness this is the honest cold cost. Chapter loads are cached by the workbench in the real app, so interactive repeat searches are cheaper than shown.
- `save commit` measures one chapter's full text + anchors transaction (SQLite WAL, `synchronous=FULL`); max values include occasional WAL checkpoint work.
- The harness seeds deterministic pseudo-random text; no real manuscript data is used.
- 所有运行都在存储/core API 或测试挂载的编辑器内进行，不含 GUI 帧管线、物理键盘或输入法，因此这里**不**主张端到端输入延迟；10 万字编辑器适配层探针仅覆盖载入与提交成本。
- 全书搜索每次查询都重新载入全部章节（挂具未启用缓存），是诚实的冷成本；真实应用中工作台缓存章节，交互式重复搜索会更快。
- “保存提交”测量单章全文与锚点的事务（SQLite WAL，`synchronous=FULL`）；最大值偶发包含 WAL 检查点。
- 挂具使用确定性伪随机文本，不含任何真实作品数据。

## Reproduce / 复现

```sh
cargo run -p lorea-app --release --example perf_baseline --locked -- \
  --chapters 100 --chars-per-chapter 10000 --search-runs 40 --save-runs 60 --edit-runs 300
cargo run -p lorea-app --release --example perf_baseline --locked -- \
  --chapters 100 --chars-per-chapter 30000 --search-runs 40 --save-runs 30 --edit-runs 200
cargo test -p lorea-app --release --test performance_100k --locked -- --nocapture
```
