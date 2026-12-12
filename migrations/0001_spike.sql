-- Phase 0 spike schema only; not the final project file format.
-- 仅用于 Phase 0 spike；不代表最终项目文件格式。
CREATE TABLE lorea_schema_migrations (
    version INTEGER PRIMARY KEY CHECK (version > 0),
    checksum TEXT NOT NULL
) STRICT;

CREATE TABLE documents (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    text TEXT NOT NULL
) STRICT;

CREATE TABLE anchors (
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    id TEXT NOT NULL CHECK (length(id) > 0),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    start_byte INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte INTEGER NOT NULL CHECK (end_byte >= start_byte),
    quote TEXT NOT NULL,
    prefix TEXT NOT NULL,
    suffix TEXT NOT NULL,
    state TEXT NOT NULL,
    purpose TEXT NOT NULL,
    PRIMARY KEY (document_id, id)
) STRICT;
