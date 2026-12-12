-- Step 2 polish: source-level tags. Excerpt tags already share `tags`; this
-- adds the missing source side without touching immutable source rows.
-- / Step 2 打磨：来源级标签。摘录标签已复用 `tags`，这里补上来源侧且不修改
-- 不可变来源行。

CREATE TABLE source_tags (
    source_id TEXT NOT NULL REFERENCES source_documents(id) ON DELETE CASCADE,
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (source_id, tag_id)
) STRICT;

CREATE INDEX idx_source_tags_tag ON source_tags(tag_id);
