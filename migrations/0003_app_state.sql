-- Session state per opened project: the active chapter and per-document
-- cursor offsets, so reopening resumes where the author left off (plan §3.3).
-- / 每个项目的会话状态：活动章节与逐文档光标偏移，重开时回到离开处（计划 §3.3）。

CREATE TABLE app_state (
    key TEXT PRIMARY KEY NOT NULL CHECK (length(key) > 0),
    value TEXT NOT NULL
) WITHOUT ROWID, STRICT;
