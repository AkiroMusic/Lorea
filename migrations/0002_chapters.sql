-- Phase 1 storage: project metadata and chapter organization.
-- 阶段 1 存储：项目元数据与章节组织。仍是原型格式，正式项目格式另立迁移。
-- Timestamps are Unix seconds in UTC. / 时间戳统一为 UTC Unix 秒。

CREATE TABLE projects (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    title TEXT NOT NULL CHECK (length(title) > 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
) STRICT;

CREATE TABLE chapters (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    title TEXT NOT NULL CHECK (length(title) > 0),
    document_id TEXT NOT NULL UNIQUE REFERENCES documents(id),
    sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    deleted_at INTEGER
) STRICT;

CREATE INDEX idx_chapters_order ON chapters(sort_order, id);
