-- Phase 2 storage: annotations, finite document history and the immutable
-- asset registry used by backup. Annotations reference (document_id,
-- anchor_id) without a foreign key: anchors are rewritten on every document
-- save, while annotation content and its identity must survive that rewrite.
-- / 阶段 2 存储：批注、有限正文历史与备份所需的不可变资源登记。批注以
-- (document_id, anchor_id) 引用锚点但不加外键：锚点行在每次正文保存时重写，
-- 而批注内容与身份必须跨这种重写保留。

CREATE TABLE annotations (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    anchor_id TEXT NOT NULL CHECK (length(anchor_id) > 0),
    body TEXT NOT NULL,
    resolved_at INTEGER CHECK (resolved_at IS NULL OR resolved_at >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    UNIQUE (document_id, anchor_id)
) STRICT;

CREATE INDEX idx_annotations_document ON annotations(document_id, created_at, id);

CREATE TABLE document_versions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    text TEXT NOT NULL,
    anchors_json TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (length(reason) > 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    UNIQUE (document_id, revision)
) STRICT;

CREATE INDEX idx_document_versions_document
    ON document_versions(document_id, created_at DESC);

CREATE TABLE assets (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    sha256 TEXT NOT NULL UNIQUE CHECK (length(sha256) = 64),
    relative_path TEXT NOT NULL UNIQUE CHECK (length(relative_path) > 0),
    mime TEXT NOT NULL CHECK (length(mime) > 0),
    bytes INTEGER NOT NULL CHECK (bytes >= 0),
    width INTEGER CHECK (width IS NULL OR width >= 0),
    height INTEGER CHECK (height IS NULL OR height >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;
