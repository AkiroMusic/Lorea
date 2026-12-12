-- Index the excerpt_id lookup column: the store reads insertions per excerpt
-- (ORDER BY created_at DESC, id) and deleting an excerpt cascades through this
-- foreign key; both plans scanned the whole table.
-- / 为摘录查询列 excerpt_id 建索引：存储层按摘录读取插入记录（ORDER BY
-- created_at DESC, id），删除摘录亦经此外键级联；两者此前都是全表扫描。

CREATE INDEX idx_excerpt_insertions_excerpt_id ON excerpt_insertions(excerpt_id);
