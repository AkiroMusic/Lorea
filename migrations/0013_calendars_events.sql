-- Step 3C: fictional calendars and event times. A tick is a signed minute
-- inside one calendar; negative values are valid (before the epoch). Events
-- without a row here are genuinely unknown, not zero. Narrative order stays in
-- chapters; this table only holds story time.
-- / Step 3C：架空历法与事件时间。tick 是历法内的有符号分钟，负值合法（纪元
-- 之前）。没有本表行的事件就是未知，而不是零。叙事顺序仍由章节决定，本表只
-- 保存故事时间。

CREATE TABLE calendars (
    id TEXT PRIMARY KEY NOT NULL CHECK (length(id) > 0),
    name TEXT NOT NULL UNIQUE CHECK (length(name) > 0),
    mode TEXT NOT NULL CHECK (mode IN ('Relative', 'Fixed')),
    -- Fixed calendars are uniform: every year has the same months and every
    -- month the same days. Non-uniform calendars stay unclaimed.
    -- / 固定历法为均质历：每年月数、每月天数恒定；非均质历法不冒充支持。
    months_per_year INTEGER NOT NULL DEFAULT 0 CHECK (months_per_year >= 0),
    days_per_month INTEGER NOT NULL DEFAULT 0 CHECK (days_per_month >= 0),
    minutes_per_day INTEGER NOT NULL DEFAULT 1440 CHECK (minutes_per_day > 0),
    epoch_label TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;

INSERT INTO calendars
    (id, name, mode, months_per_year, days_per_month, minutes_per_day, epoch_label, created_at)
VALUES
    ('story_days', '故事日 / Story days', 'Relative', 0, 0, 1440, '第 0 日', 0);

CREATE TABLE event_times (
    entity_id TEXT PRIMARY KEY NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    calendar_id TEXT NOT NULL REFERENCES calendars(id) ON DELETE RESTRICT,
    start_tick INTEGER NOT NULL,
    end_tick INTEGER CHECK (end_tick IS NULL OR end_tick >= start_tick),
    precision TEXT NOT NULL CHECK (precision IN ('Minute', 'Day', 'Month', 'Year')),
    display_label TEXT NOT NULL DEFAULT '',
    -- Same-tick ordering only; it never changes the actual time.
    -- / 仅用于同刻排序，不改变实际时间。
    tie_order INTEGER NOT NULL DEFAULT 0,
    hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
) STRICT;

CREATE INDEX idx_event_times_order ON event_times(calendar_id, start_tick, tie_order, entity_id);

CREATE TRIGGER event_times_event_only_insert
BEFORE INSERT ON event_times
WHEN (SELECT kind FROM entities WHERE id = NEW.entity_id) <> 'Event'
BEGIN
    SELECT RAISE(ABORT, 'event_times only accepts Event entities');
END;

CREATE TRIGGER event_times_event_only_update
BEFORE UPDATE OF entity_id ON event_times
WHEN (SELECT kind FROM entities WHERE id = NEW.entity_id) <> 'Event'
BEGIN
    SELECT RAISE(ABORT, 'event_times only accepts Event entities');
END;
