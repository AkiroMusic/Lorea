-- Round 12: arbitrary folder-like nesting for the novel outline. Groups may
-- contain child groups and chapters, like a VS Code/Obsidian file tree.
-- / 第 12 轮：小说大纲支持任意层级分组，类似 VS Code/Obsidian 文件树。

ALTER TABLE chapter_groups ADD COLUMN parent_id TEXT REFERENCES chapter_groups(id) ON DELETE CASCADE;

CREATE INDEX idx_chapter_groups_parent ON chapter_groups(parent_id, sort_order);
