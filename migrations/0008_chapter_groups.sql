-- Step 2 polish: macOS-style chapter outline. Volumes (chapter groups) own
-- chapters; existing chapters stay valid as ungrouped rows. / Step 2 打磨：
-- macOS 式章节大纲。卷（章节组）容纳章节；既有章节作为未分卷行继续有效。

CREATE TABLE chapter_groups (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    title TEXT NOT NULL CHECK (length(title) > 0),
    sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;

ALTER TABLE chapters ADD COLUMN group_id TEXT REFERENCES chapter_groups(id) ON DELETE SET NULL;

CREATE INDEX idx_chapters_group ON chapters(group_id, sort_order);
CREATE INDEX idx_chapter_groups_order ON chapter_groups(sort_order, id);
