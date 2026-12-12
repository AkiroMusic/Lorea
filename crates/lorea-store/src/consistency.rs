//! Deterministic consistency checks over structured data only. Every finding
//! names the row it came from; anything that would require guessing from free
//! prose is reported as unknown instead of being invented.
//! / 只针对结构化数据的确定性一致性检查。每条结果指向来源行；需要从自由文本
//! 猜测的内容一律报告为“未知”，不编造结论。

use rusqlite::OptionalExtension;

use crate::Result;

/// Severity of one finding. / 一条结果的程度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    /// Data is definitely inconsistent. / 确定不一致。
    Error,
    /// Data may be stale; the author should confirm. / 可能过期，需作者确认。
    Warning,
}

/// One deterministic finding with enough context to navigate to it.
/// / 一条确定性结果，带有可导航的上下文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsistencyIssue {
    pub severity: IssueSeverity,
    /// Stable machine code (tests and docs depend on it). / 稳定机器码。
    pub code: &'static str,
    /// Human description (bilingual). / 人类可读说明（双语）。
    pub message: String,
    /// Entity the issue belongs to, when one exists. / 关联词条（若有）。
    pub entity_id: Option<String>,
    /// Relation the issue belongs to, when one exists. / 关联关系（若有）。
    pub relation_id: Option<String>,
}

/// Check outcomes, including the checks that cannot be decided.
/// / 检查结果，含无法判定的检查说明。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConsistencyReport {
    pub issues: Vec<ConsistencyIssue>,
    /// Checks that intentionally report “unknown” because the data is not
    /// structured enough. / 因数据不够结构化而明确报告“未知”的检查。
    pub unknown: Vec<&'static str>,
}

impl crate::Store {
    /// Runs every deterministic check. Reads only; no repair is attempted.
    /// / 运行全部确定性检查。只读，不自动修复。
    pub fn consistency_report(&mut self) -> Result<ConsistencyReport> {
        let mut report = ConsistencyReport::default();

        // 1. Relations whose endpoint was soft-deleted. The row survives, so
        // the table silently hides it; surfacing it lets the author delete it.
        // / 端点被软删的关系：行还在但表格会隐藏，提示作者清理。
        {
            let mut statement = self.connection.prepare(
                "SELECT r.id, r.from_entity_id, r.to_entity_id
                 FROM relations r
                 LEFT JOIN entities f ON f.id = r.from_entity_id
                 LEFT JOIN entities t ON t.id = r.to_entity_id
                 WHERE f.deleted_at IS NOT NULL OR t.deleted_at IS NOT NULL
                    OR f.id IS NULL OR t.id IS NULL
                 ORDER BY r.id",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (id, from, to) in rows {
                report.issues.push(ConsistencyIssue {
                    severity: IssueSeverity::Warning,
                    code: "relation_endpoint_deleted",
                    message: format!(
                        "关系 {id} 的一端词条已删除（{from} → {to}）；删除关系或恢复词条 / \
                         A relation endpoint is deleted"
                    ),
                    entity_id: None,
                    relation_id: Some(id),
                });
            }
        }

        // 2. Explicit prose links whose target is soft-deleted. The link keeps
        // the anchor; the author decides whether to rebind or remove it.
        // / 显式正文链接指向已删词条；锚点保留，由作者决定重绑或移除。
        {
            let mut statement = self.connection.prepare(
                "SELECT el.id, el.target_entity_id
                 FROM entity_links el
                 JOIN entities e ON e.id = el.target_entity_id
                 WHERE e.deleted_at IS NOT NULL
                 ORDER BY el.id",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (id, entity_id) in rows {
                report.issues.push(ConsistencyIssue {
                    severity: IssueSeverity::Warning,
                    code: "link_target_deleted",
                    message: format!(
                        "正文链接 {id} 指向的词条已删除；可重绑或移除 / \
                         A prose link targets a deleted entity"
                    ),
                    entity_id: Some(entity_id),
                    relation_id: None,
                });
            }
        }

        // 3. Scalar field values that are not valid JSON. The write path stores
        // JSON, so this only appears after external damage.
        // / 标量字段不是合法 JSON。写入路径存 JSON，只有外部损坏才会出现。
        {
            let mut statement = self.connection.prepare(
                "SELECT v.entity_id, v.field_id, v.value_json
                 FROM entity_field_values v
                 JOIN entities e ON e.id = v.entity_id AND e.deleted_at IS NULL
                 ORDER BY v.entity_id, v.field_id",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (entity_id, field_id, raw) in rows {
                if serde_json::from_str::<serde_json::Value>(&raw).is_err() {
                    report.issues.push(ConsistencyIssue {
                        severity: IssueSeverity::Error,
                        code: "field_value_invalid_json",
                        message: format!(
                            "字段 {field_id} 的值不是合法 JSON；请重新填写 / \
                             A field value is not valid JSON"
                        ),
                        entity_id: Some(entity_id),
                        relation_id: None,
                    });
                }
            }
        }

        // 4. Event times whose entity is no longer an Event. The schema
        // trigger prevents this; a mismatch means external damage.
        // / 事件时间指向的实体已不是事件。触发器阻止正常出现，不匹配即外部损坏。
        {
            let mut statement = self.connection.prepare(
                "SELECT et.entity_id, e.kind
                 FROM event_times et
                 JOIN entities e ON e.id = et.entity_id
                 WHERE e.kind <> 'Event'
                 ORDER BY et.entity_id",
            )?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for (entity_id, kind) in rows {
                report.issues.push(ConsistencyIssue {
                    severity: IssueSeverity::Error,
                    code: "event_time_non_event",
                    message: format!(
                        "事件时间指向非事件词条（kind={kind}）；请清理 / \
                         Event time points at a non-event entity"
                    ),
                    entity_id: Some(entity_id),
                    relation_id: None,
                });
            }
        }

        // 5. Story times that reference a missing calendar. `RESTRICT` keeps
        // this from happening; report rather than repair. / 引用缺失历法。
        {
            let mut statement = self.connection.prepare(
                "SELECT et.entity_id
                 FROM event_times et
                 LEFT JOIN calendars c ON c.id = et.calendar_id
                 WHERE c.id IS NULL
                 ORDER BY et.entity_id",
            )?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for entity_id in rows {
                report.issues.push(ConsistencyIssue {
                    severity: IssueSeverity::Error,
                    code: "event_time_missing_calendar",
                    message: "事件时间引用的历法不存在 / The referenced calendar is missing"
                        .to_owned(),
                    entity_id: Some(entity_id),
                    relation_id: None,
                });
            }
        }

        // 6. Birth-after-event needs a structured birth value that names the
        // same calendar as the event. The current birth field is free text, so
        // the check honestly reports unknown instead of parsing prose.
        // / 出生晚于事件需要与事件同一历法的结构化出生值；当前出生字段是自由
        // 文本，因此明确报告未知，不解析正文猜测。
        report
            .unknown
            .push("birth_after_event: 出生字段是自由文本，无法确定性比较 / birth is free text");

        // 7. Prose contradictions are never inferred. / 从不推断正文矛盾。
        report
            .unknown
            .push("prose_contradictions: 不解析自由文本 / free prose is never parsed");

        Ok(report)
    }

    /// Number of relations whose endpoints are all active; used by the report
    /// footer so “0 issues” can be read with its coverage.
    /// / 两端都活动的关系数，用于报告页脚说明覆盖面。
    pub fn relation_count(&mut self) -> Result<u64> {
        let count: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM relations r
             JOIN entities f ON f.id = r.from_entity_id AND f.deleted_at IS NULL
             JOIN entities t ON t.id = r.to_entity_id AND t.deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Whether a stored relation still exists. / 关系是否仍然存在。
    pub fn relation_exists(&mut self, id: &str) -> Result<bool> {
        let exists: Option<i64> = self
            .connection
            .query_row("SELECT 1 FROM relations WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(exists.is_some())
    }
}
