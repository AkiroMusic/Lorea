-- Step 2 materials: immutable source documents/extractions/chunks, editable
-- excerpt cards, tags and insertion provenance. Original files and extraction
-- versions are never overwritten. / Step 2 素材：不可变来源文档/提取版本/块、
-- 可编辑摘录卡、标签与插入来源记录；原文件与提取版本永不就地覆盖。

CREATE TABLE source_documents (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    asset_id TEXT NOT NULL REFERENCES assets(id),
    title TEXT NOT NULL CHECK (length(title) > 0),
    author TEXT NOT NULL DEFAULT '',
    source_url TEXT NOT NULL DEFAULT '',
    original_filename TEXT NOT NULL CHECK (length(original_filename) > 0),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    parser_version TEXT NOT NULL CHECK (length(parser_version) > 0),
    extraction_status TEXT NOT NULL CHECK (extraction_status IN ('queued', 'extracting', 'preview_ready', 'committed', 'failed', 'cancelled')),
    active_extraction_id TEXT,
    imported_at INTEGER NOT NULL CHECK (imported_at >= 0)
) STRICT;

CREATE INDEX idx_source_documents_imported ON source_documents(imported_at DESC, id);

CREATE TABLE source_extractions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    source_id TEXT NOT NULL REFERENCES source_documents(id) ON DELETE CASCADE,
    parser_version TEXT NOT NULL CHECK (length(parser_version) > 0),
    status TEXT NOT NULL CHECK (status IN ('preview_ready', 'committed', 'failed', 'cancelled')),
    warnings_json TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;

CREATE TABLE source_chunks (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    source_id TEXT NOT NULL REFERENCES source_documents(id) ON DELETE CASCADE,
    extraction_id TEXT NOT NULL REFERENCES source_extractions(id) ON DELETE CASCADE,
    locator TEXT NOT NULL CHECK (length(locator) > 0),
    text TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0)
) STRICT;

CREATE INDEX idx_source_chunks_source ON source_chunks(source_id, ordinal);

CREATE TABLE excerpts (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    source_id TEXT REFERENCES source_documents(id) ON DELETE SET NULL,
    source_chunk_id TEXT REFERENCES source_chunks(id) ON DELETE SET NULL,
    title TEXT NOT NULL DEFAULT '',
    text TEXT NOT NULL CHECK (length(text) > 0),
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
) STRICT;

CREATE INDEX idx_excerpts_created ON excerpts(created_at DESC, id);
CREATE INDEX idx_excerpts_source ON excerpts(source_id);

CREATE TABLE excerpt_tags (
    excerpt_id TEXT NOT NULL REFERENCES excerpts(id) ON DELETE CASCADE,
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (excerpt_id, tag_id)
) STRICT;

CREATE TABLE excerpt_insertions (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    excerpt_id TEXT NOT NULL REFERENCES excerpts(id) ON DELETE CASCADE,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    anchor_id TEXT NOT NULL DEFAULT '',
    inserted_quote TEXT NOT NULL,
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;
