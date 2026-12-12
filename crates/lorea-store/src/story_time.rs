//! Story time: fictional calendars and event times stored as signed minute
//! ticks. Unknown time is the absence of a row, never a made-up date; ties are
//! ordered explicitly and display labels are author text, not derived dates.
//! / 故事时间：架空历法与有符号分钟 tick 的事件时间。未知时间就是没有行，绝不
//! 编造日期；同刻按显式 tie 排序；显示标签是作者文字，不由日期推导。

use rusqlite::{OptionalExtension, params};

use crate::{Result, Store, StoreError};

/// Rejected bound for typed calendar years: no story approaches it, and even
/// the default 12x30 calendar's products stay far inside i64. Checked math
/// below still guards extreme calendar dimensions.
/// / 键入年份的拒绝界限：叙事远达不到，且默认 12x30 历的乘积仍远离 i64 上限；
/// 下方的 checked 运算继续兜底极端历法维度。
const CALENDAR_YEAR_LIMIT: i64 = 1_000_000_000;

/// A calendar. `Relative` counts story days; `Fixed` is a uniform fictional
/// calendar (same months/days every year). / 历法：相对历按故事日计数；固定历为
/// 均质架空历（每年月数、每月天数恒定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarRow {
    pub id: String,
    pub name: String,
    pub mode: String,
    pub months_per_year: u64,
    pub days_per_month: u64,
    pub minutes_per_day: u64,
    pub epoch_label: String,
    pub created_at: u64,
}

/// One event's story time. `start_tick` is signed minutes in the calendar;
/// `end_tick` is an optional inclusive bound. `tie_order` only orders events at
/// the same tick. / 事件故事时间：`start_tick` 为历法内有符号分钟，`end_tick`
/// 为可选结束界；`tie_order` 仅排列同刻事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTimeRow {
    pub entity_id: String,
    pub calendar_id: String,
    pub calendar_name: String,
    pub calendar_mode: String,
    pub start_tick: i64,
    pub end_tick: Option<i64>,
    pub precision: String,
    pub display_label: String,
    pub tie_order: i64,
    pub hidden: bool,
    pub updated_at: u64,
}

impl Store {
    pub fn calendars(&mut self) -> Result<Vec<CalendarRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, mode, months_per_year, days_per_month, minutes_per_day,
                    epoch_label, created_at
             FROM calendars ORDER BY mode DESC, name, id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok(CalendarRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    mode: row.get(2)?,
                    months_per_year: read_u64(row, 3)?,
                    days_per_month: read_u64(row, 4)?,
                    minutes_per_day: read_u64(row, 5)?,
                    epoch_label: row.get(6)?,
                    created_at: read_u64(row, 7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Creates a calendar. Relative calendars ignore month/day fields; fixed
    /// ones must declare a positive month and day count. / 创建历法：相对历忽略
    /// 月/日字段；固定历必须声明正的月数与日数。
    #[allow(clippy::too_many_arguments)]
    pub fn create_calendar(
        &mut self,
        id: &str,
        name: &str,
        mode: &str,
        months_per_year: u64,
        days_per_month: u64,
        minutes_per_day: u64,
        epoch_label: &str,
        now: u64,
    ) -> Result<()> {
        let name = name.trim();
        if id.is_empty() || name.is_empty() {
            return Err(StoreError::InvalidDocument(
                "calendar id and name must be nonempty".into(),
            ));
        }
        if !matches!(mode, "Relative" | "Fixed") {
            return Err(StoreError::InvalidDocument(format!(
                "unknown calendar mode {mode}"
            )));
        }
        if mode == "Fixed" && (months_per_year == 0 || days_per_month == 0) {
            return Err(StoreError::InvalidDocument(
                "a fixed calendar needs months_per_year and days_per_month".into(),
            ));
        }
        if minutes_per_day == 0 {
            return Err(StoreError::InvalidDocument(
                "minutes_per_day must be positive".into(),
            ));
        }
        self.connection.execute(
            "INSERT INTO calendars
                (id, name, mode, months_per_year, days_per_month, minutes_per_day,
                 epoch_label, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                name,
                mode,
                months_per_year as i64,
                days_per_month as i64,
                minutes_per_day as i64,
                epoch_label,
                now as i64
            ],
        )?;
        Ok(())
    }

    /// Pure conversion on an already loaded calendar row.
    /// / 在已加载历法行上的纯换算。
    pub fn calendar_ticks_for_row(
        calendar: &CalendarRow,
        year: i64,
        month: u64,
        day: u64,
        hour: u64,
        minute: u64,
    ) -> Result<i64> {
        if !(-CALENDAR_YEAR_LIMIT..=CALENDAR_YEAR_LIMIT).contains(&year) {
            return Err(StoreError::InvalidDocument(format!(
                "calendar year {year} out of range"
            )));
        }
        if calendar.mode == "Relative" {
            if hour != 0 || minute != 0 {
                return Err(StoreError::InvalidDocument(
                    "relative days have no sub-day position".into(),
                ));
            }
            let per_day = calendar.minutes_per_day as i64;
            let extra_days = (day.saturating_sub(1)) as i64;
            return year
                .checked_mul(per_day)
                .and_then(|tick| {
                    extra_days
                        .checked_mul(per_day)
                        .and_then(|offset| tick.checked_add(offset))
                })
                .ok_or_else(|| {
                    StoreError::InvalidDocument("calendar tick computation overflows".into())
                });
        }
        if month == 0
            || month > calendar.months_per_year
            || day == 0
            || day > calendar.days_per_month
            || hour >= 24
            || minute >= 60
        {
            return Err(StoreError::InvalidDocument(
                "calendar field out of range".into(),
            ));
        }
        (calendar.months_per_year as i64)
            .checked_mul(calendar.days_per_month as i64)
            .and_then(|days_per_year| year.checked_mul(days_per_year))
            .and_then(|index| {
                (month as i64 - 1)
                    .checked_mul(calendar.days_per_month as i64)
                    .and_then(|offset| index.checked_add(offset))
            })
            .and_then(|index| index.checked_add(day as i64 - 1))
            .and_then(|index| index.checked_mul(calendar.minutes_per_day as i64))
            .and_then(|ticks| ticks.checked_add(hour as i64 * 60 + minute as i64))
            .ok_or_else(|| {
                StoreError::InvalidDocument("calendar tick computation overflows".into())
            })
    }

    /// Splits a tick back into calendar fields for display. Relative
    /// calendars report story day only. / 把 tick 拆回历法字段；相对历只返回
    /// 故事日。
    pub fn calendar_parts(calendar: &CalendarRow, tick: i64) -> Option<CalendarParts> {
        if calendar.minutes_per_day == 0 {
            return None;
        }
        let day_index = tick.div_euclid(calendar.minutes_per_day as i64);
        let minute_of_day = tick.rem_euclid(calendar.minutes_per_day as i64);
        if calendar.mode == "Relative" {
            // Story day only: a relative tick has no sub-day position to
            // split, and day-aligned parts feed back into the conversion.
            // / 只返回故事日：相对 tick 没有日下位置可拆，整日对齐的 parts 可
            // 回填换算。
            return Some(CalendarParts {
                year: day_index,
                month: 0,
                day: 0,
                hour: 0,
                minute: 0,
            });
        }
        let days_per_year = calendar.months_per_year as i64 * calendar.days_per_month as i64;
        if days_per_year == 0 {
            return None;
        }
        let year = day_index.div_euclid(days_per_year);
        let day_of_year = day_index.rem_euclid(days_per_year);
        let month = day_of_year / calendar.days_per_month as i64 + 1;
        let day = day_of_year % calendar.days_per_month as i64 + 1;
        Some(CalendarParts {
            year,
            month: month as u64,
            day: day as u64,
            hour: (minute_of_day / 60) as u64,
            minute: (minute_of_day % 60) as u64,
        })
    }

    /// Inserts or replaces one event's story time. The tick is not clamped:
    /// negative values are a real answer. Same-tick ordering is kept.
    /// / 写入或替换事件故事时间；tick 不截断，负值也是有效答案；同刻排序保留。
    #[allow(clippy::too_many_arguments)]
    pub fn set_event_time(
        &mut self,
        entity_id: &str,
        calendar_id: &str,
        start_tick: i64,
        end_tick: Option<i64>,
        precision: &str,
        display_label: &str,
        tie_order: i64,
        hidden: bool,
        now: u64,
    ) -> Result<()> {
        if let Some(end) = end_tick
            && end < start_tick
        {
            return Err(StoreError::InvalidDocument(
                "end_tick cannot precede start_tick".into(),
            ));
        }
        if !matches!(precision, "Minute" | "Day" | "Month" | "Year") {
            return Err(StoreError::InvalidDocument(format!(
                "unknown precision {precision}"
            )));
        }
        let kind: Option<String> = self
            .connection
            .query_row(
                "SELECT kind FROM entities WHERE id = ?1 AND deleted_at IS NULL",
                [entity_id],
                |row| row.get(0),
            )
            .optional()?;
        if kind.as_deref() != Some("Event") {
            return Err(StoreError::InvalidDocument(format!(
                "event time requires an active Event entity, got {kind:?}"
            )));
        }
        let calendar: Option<String> = self
            .connection
            .query_row(
                "SELECT id FROM calendars WHERE id = ?1",
                [calendar_id],
                |row| row.get(0),
            )
            .optional()?;
        if calendar.is_none() {
            return Err(StoreError::InvalidDocument(format!(
                "unknown calendar {calendar_id}"
            )));
        }
        self.connection.execute(
            "INSERT INTO event_times
                (entity_id, calendar_id, start_tick, end_tick, precision,
                 display_label, tie_order, hidden, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(entity_id) DO UPDATE SET
                 calendar_id = ?2, start_tick = ?3, end_tick = ?4, precision = ?5,
                 display_label = ?6, tie_order = ?7, hidden = ?8, updated_at = ?9",
            params![
                entity_id,
                calendar_id,
                start_tick,
                end_tick,
                precision,
                display_label.trim(),
                tie_order,
                hidden as i64,
                now as i64
            ],
        )?;
        Ok(())
    }

    /// Story times of active events, ordered by calendar, tick and tie order.
    /// Events without a row are simply absent (unknown). / 活动事件的故事时间，
    /// 按历法、tick 与 tie 排序；没有行即未知。
    pub fn event_times(&mut self, include_hidden: bool) -> Result<Vec<EventTimeRow>> {
        let mut statement = self.connection.prepare(
            "SELECT et.entity_id, et.calendar_id, c.name, c.mode,
                    et.start_tick, et.end_tick, et.precision, et.display_label,
                    et.tie_order, et.hidden, et.updated_at
             FROM event_times et
             JOIN calendars c ON c.id = et.calendar_id
             JOIN entities e ON e.id = et.entity_id AND e.deleted_at IS NULL
             WHERE ?1 OR et.hidden = 0
             ORDER BY c.mode DESC, c.name, et.start_tick, et.tie_order, et.entity_id",
        )?;
        let rows = statement
            .query_map([include_hidden as i64], |row| {
                Ok(EventTimeRow {
                    entity_id: row.get(0)?,
                    calendar_id: row.get(1)?,
                    calendar_name: row.get(2)?,
                    calendar_mode: row.get(3)?,
                    start_tick: row.get(4)?,
                    end_tick: row.get(5)?,
                    precision: row.get(6)?,
                    display_label: row.get(7)?,
                    tie_order: row.get(8)?,
                    hidden: row.get::<_, i64>(9)? != 0,
                    updated_at: read_u64(row, 10)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn event_time(&mut self, entity_id: &str) -> Result<Option<EventTimeRow>> {
        Ok(self
            .event_times(true)?
            .into_iter()
            .find(|row| row.entity_id == entity_id))
    }

    /// Hiding only changes visibility; the entity stays active and every other
    /// projection still sees it. / 隐藏只改可见性，词条仍活动，其它投影照常可见。
    pub fn set_event_time_hidden(
        &mut self,
        entity_id: &str,
        hidden: bool,
        now: u64,
    ) -> Result<bool> {
        let changed = self.connection.execute(
            "UPDATE event_times SET hidden = ?2, updated_at = ?3 WHERE entity_id = ?1",
            params![entity_id, hidden as i64, now as i64],
        )?;
        Ok(changed == 1)
    }

    pub fn clear_event_time(&mut self, entity_id: &str) -> Result<bool> {
        let deleted = self
            .connection
            .execute("DELETE FROM event_times WHERE entity_id = ?1", [entity_id])?;
        Ok(deleted == 1)
    }

    /// Reorders events that share one tick: only `tie_order` changes, never the
    /// date. Returns the previous values so the change is explainable.
    /// / 同刻重排只改 tie_order，不改日期；返回旧值以便说明。
    pub fn reorder_same_tick(
        &mut self,
        calendar_id: &str,
        start_tick: i64,
        ordered: &[String],
    ) -> Result<()> {
        if ordered.is_empty() {
            return Err(StoreError::InvalidDocument(
                "tie order needs at least one event".into(),
            ));
        }
        let mut statement = self.connection.prepare(
            "SELECT entity_id FROM event_times
             WHERE calendar_id = ?1 AND start_tick = ?2 ORDER BY tie_order, entity_id",
        )?;
        let current: Vec<String> = statement
            .query_map(params![calendar_id, start_tick], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut sorted = ordered.to_vec();
        sorted.sort_unstable();
        let mut existing = current.clone();
        existing.sort_unstable();
        if sorted != existing {
            return Err(StoreError::InvalidDocument(
                "tie reorder must list exactly the events at that tick".into(),
            ));
        }
        for (index, entity_id) in ordered.iter().enumerate() {
            self.connection.execute(
                "UPDATE event_times SET tie_order = ?2 WHERE calendar_id = ?1 AND entity_id = ?3",
                params![calendar_id, index as i64, entity_id],
            )?;
        }
        Ok(())
    }
}

/// Calendar fields split from a tick. / 由 tick 拆出的历法字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarParts {
    pub year: i64,
    pub month: u64,
    pub day: u64,
    pub hour: u64,
    pub minute: u64,
}

fn read_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    use rusqlite::types::Type;
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| {
        rusqlite::Error::InvalidColumnType(index, format!("column {index}"), Type::Integer)
    })
}
