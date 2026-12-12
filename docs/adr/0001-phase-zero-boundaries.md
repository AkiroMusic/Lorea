# ADR 0001: Phase 0 boundaries / 阶段 0 边界

Date / 日期: 2026-11-14

Status / 状态: Accepted for the approved engineering spike; dependency selection remains pending source verification. / 已批准风险原型采用；依赖选择仍待源码核实。

## Decision / 决策

Use Rust + GPUI, a pure domain crate and a SQLite adapter. First evaluate the official component text engine through a Lorea adapter. Do not build custom shaping, IME or selection mechanics. Persist UTF-8 half-open ranges with explicit document revision. Preserve quote/context evidence and detached annotations rather than guessing a new attachment.

采用 Rust + GPUI、纯领域 crate 与 SQLite 适配层。先通过 Lorea 适配器评估官方组件文本引擎，不自建 shaping、IME 或选区。以文档版本加 UTF-8 半开范围持久化位置；保留引文、上下文与失联批注，不猜测重绑。

The prototype database is a phase 0 fixture, not a final `.lorea` project. Later adoption into the project format requires a migration or explicit import path before any real project data is created. Full project locking, auto-save scheduling, history retention and backup packaging remain in their planned phases.

原型数据库属于阶段 0 fixture，尚非最终 `.lorea` 项目。进入正式项目格式前须提供迁移或显式导入路径，然后才允许创建真实项目数据。完整项目锁、自动保存调度、历史保留和备份归档仍按原计划所在阶段实现。

## Evidence and consequences / 依据与影响

The product plan prioritizes data integrity and native Chinese input over breadth. A pure core enables deterministic boundary tests. SQLite transactions enable body/anchor rollback tests independent of GPU and system IME. GUI success alone cannot establish storage reliability, and passing core tests cannot establish native editing quality.

产品规划优先保障数据一致性与原生中文输入。纯核心便于确定性边界测试；SQLite 事务使正文／锚点回滚测试独立于 GPU 和系统输入法。GUI 可用不能证明存储可靠，核心测试通过也不能证明真实编辑体验。

No Git commit, push or CI action is authorized. New files are prepared locally for review. / 当前未获 Git commit、推送或 CI 授权，新增内容仅在本地供检查。
