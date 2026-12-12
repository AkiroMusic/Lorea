//! Relations between lore entities: typed, optionally symmetric, with an
//! optional prose-link evidence row and persistent graph pins. One row is the
//! single authority; the table and the graph are two projections of it.
//! / 词条之间的关系：带类型、可对称、可引用一条正文链接作为证据，并有持久
//! 图钉。关系行是唯一数据源，表格与关系图只是它的两种投影。

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{Result, Store, StoreError};

/// One relation type with both directions. Symmetric types use the same label
/// in both directions and store a single canonical row.
/// / 一个关系类型及两个方向；对称类型双向同称谓且只存一行规范数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationTypeRow {
    pub id: String,
    pub label: String,
    pub inverse_label: String,
    pub symmetric: bool,
    pub builtin: bool,
    pub sort_order: u64,
}

/// One stored relation, including display labels resolved from its type.
/// `from`/`to` are canonical for symmetric types (smaller id first).
/// / 一条已存关系，含由类型解析出的展示称谓；对称类型的起止为规范顺序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationRow {
    pub id: String,
    pub type_id: String,
    pub type_label: String,
    pub inverse_label: String,
    pub symmetric: bool,
    pub from_entity_id: String,
    pub to_entity_id: String,
    pub note: String,
    pub evidence_link_id: Option<String>,
    pub evidence_quote: String,
    pub created_at: u64,
    pub updated_at: u64,
}

/// A persisted node position in the relation graph.
/// / 关系图中持久保存的节点位置。
#[derive(Debug, Clone, PartialEq)]
pub struct GraphPinRow {
    pub entity_id: String,
    pub x: f64,
    pub y: f64,
    pub updated_at: u64,
}

impl Store {
    /// All relation types in display order. / 按展示顺序返回全部关系类型。
    pub fn relation_types(&mut self) -> Result<Vec<RelationTypeRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, label, inverse_label, symmetric, builtin, sort_order
             FROM relation_types ORDER BY sort_order, id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok(RelationTypeRow {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    inverse_label: row.get(2)?,
                    symmetric: row.get::<_, i64>(3)? != 0,
                    builtin: row.get::<_, i64>(4)? != 0,
                    sort_order: read_u64(row, 5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn relation_type(&mut self, id: &str) -> Result<Option<RelationTypeRow>> {
        Ok(self.relation_types()?.into_iter().find(|row| row.id == id))
    }

    /// Creates a relation. Self links are rejected unless a type explicitly
    /// allows them (none do); symmetric types sort their endpoints into the
    /// canonical order and reject a duplicate pair. / 创建关系：默认拒绝自指；
    /// 对称类型把两端排成规范顺序并拒绝重复对。
    #[allow(clippy::too_many_arguments)]
    pub fn create_relation(
        &mut self,
        id: &str,
        type_id: &str,
        from_entity_id: &str,
        to_entity_id: &str,
        note: &str,
        evidence_link_id: Option<&str>,
        evidence_quote: &str,
        now: u64,
    ) -> Result<()> {
        if id.is_empty() || from_entity_id.is_empty() || to_entity_id.is_empty() {
            return Err(StoreError::InvalidDocument(
                "relation id and endpoints must be nonempty".into(),
            ));
        }
        if from_entity_id == to_entity_id {
            return Err(StoreError::InvalidDocument(
                "a relation cannot link an entity to itself".into(),
            ));
        }
        let relation_type = self.relation_type(type_id)?.ok_or_else(|| {
            StoreError::InvalidDocument(format!("unknown relation type {type_id}"))
        })?;
        let (from, to) = if relation_type.symmetric && from_entity_id > to_entity_id {
            (to_entity_id, from_entity_id)
        } else {
            (from_entity_id, to_entity_id)
        };
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Endpoint liveness is checked inside the Immediate transaction, so no
        // soft delete can slip in between the check and the insert.
        // / 端点存活校验放在 Immediate 事务内，软删除无法插进检查与插入之间。
        for endpoint in [from_entity_id, to_entity_id] {
            let active: Option<i64> = transaction
                .query_row(
                    "SELECT 1 FROM entities WHERE id = ?1 AND deleted_at IS NULL",
                    [endpoint],
                    |row| row.get(0),
                )
                .optional()?;
            if active.is_none() {
                return Err(StoreError::InvalidDocument(format!(
                    "relation endpoint {endpoint} is missing or deleted"
                )));
            }
        }
        let inserted = transaction.execute(
            "INSERT INTO relations
                (id, type_id, from_entity_id, to_entity_id, note,
                 evidence_link_id, evidence_quote, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                id,
                type_id,
                from,
                to,
                note.trim(),
                evidence_link_id,
                evidence_quote,
                now as i64
            ],
        );
        match inserted {
            Ok(_) => {}
            // One ErrorCode covers several constraint families; the extended
            // code tells a duplicate id, a duplicate pair and a missing
            // evidence link apart. / 同一 ErrorCode 覆盖多种约束；扩展码区分
            // id 重复、配对重复与证据链接缺失。
            Err(rusqlite::Error::SqliteFailure(error, message))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                let reason = match (error.extended_code, evidence_link_id) {
                    (rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY, _) => {
                        format!("relation id {id} already exists")
                    }
                    (rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE, _) => {
                        "this relation already exists for the pair".to_owned()
                    }
                    (rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY, Some(link)) => {
                        format!("evidence link {link} does not exist")
                    }
                    // Other constraint families (check, trigger, not null) are
                    // not reachable through the pre-checked paths above.
                    // / 其余约束族（CHECK、触发器、非空）不会经上方预检路径产生。
                    _ => {
                        return Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                            error, message,
                        )));
                    }
                };
                return Err(StoreError::InvalidDocument(reason));
            }
            Err(error) => return Err(error.into()),
        }
        transaction.commit()?;
        Ok(())
    }

    /// Replaces the note of one relation; evidence stays untouched.
    /// / 只替换关系备注，证据保持不变。
    pub fn update_relation_note(&mut self, id: &str, note: &str, now: u64) -> Result<bool> {
        let changed = self.connection.execute(
            "UPDATE relations SET note = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, note.trim(), now as i64],
        )?;
        Ok(changed == 1)
    }

    /// Attaches or clears prose evidence for one relation. The link row must
    /// exist; a stale id fails up front instead of surfacing as a bare foreign
    /// key error. / 为一条关系附加或清除正文证据；链接行必须存在，陈旧 id 提前
    /// 报错，而不是冒出裸外键错误。
    pub fn set_relation_evidence(
        &mut self,
        id: &str,
        evidence_link_id: Option<&str>,
        evidence_quote: &str,
        now: u64,
    ) -> Result<bool> {
        if let Some(link_id) = evidence_link_id {
            let exists: Option<i64> = self
                .connection
                .query_row(
                    "SELECT 1 FROM entity_links WHERE id = ?1",
                    [link_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(StoreError::InvalidDocument(format!(
                    "evidence link {link_id} does not exist"
                )));
            }
        }
        let changed = self.connection.execute(
            "UPDATE relations
             SET evidence_link_id = ?2, evidence_quote = ?3, updated_at = ?4
             WHERE id = ?1",
            params![id, evidence_link_id, evidence_quote, now as i64],
        )?;
        Ok(changed == 1)
    }

    pub fn delete_relation(&mut self, id: &str) -> Result<bool> {
        let deleted = self
            .connection
            .execute("DELETE FROM relations WHERE id = ?1", [id])?;
        Ok(deleted == 1)
    }

    /// Every relation whose both endpoints are still active, ordered by type
    /// and then by both entity names. / 两端都仍在活动状态的全部关系，按类型
    /// 与两端名称排序。
    pub fn relations(&mut self) -> Result<Vec<RelationRow>> {
        let mut statement = self.connection.prepare(
            "SELECT r.id, r.type_id, t.label, t.inverse_label, t.symmetric,
                    r.from_entity_id, r.to_entity_id, r.note,
                    r.evidence_link_id, r.evidence_quote, r.created_at, r.updated_at
             FROM relations r
             JOIN relation_types t ON t.id = r.type_id
             JOIN entities f ON f.id = r.from_entity_id AND f.deleted_at IS NULL
             JOIN entities e ON e.id = r.to_entity_id AND e.deleted_at IS NULL
             ORDER BY t.sort_order, f.name, e.name, r.id",
        )?;
        let rows = statement
            .query_map([], relation_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Relations touching one entity, in either direction.
    /// / 涉及某词条的关系，包含两个方向。
    pub fn relations_for_entity(&mut self, entity_id: &str) -> Result<Vec<RelationRow>> {
        Ok(self
            .relations()?
            .into_iter()
            .filter(|row| row.from_entity_id == entity_id || row.to_entity_id == entity_id)
            .collect())
    }

    /// Entity pairs within `hops` of `focus` (0 = focus only, 1 = direct
    /// neighbours, 2 = neighbours of neighbours), capped at `limit` nodes.
    /// Truncation keeps the focus and nearer hops first.
    /// Focused subgraphs avoid an unbounded all-project graph.
    /// / 以 `focus` 为起点 `hops` 跳内的实体与关系（0 仅焦点，1 直接邻居，
    /// 2 邻居的邻居），节点上限 `limit`；截断优先保留焦点与更近的跳数；
    /// 聚焦子图避免无限全项目图。
    pub fn relation_graph(
        &mut self,
        focus: &str,
        hops: u8,
        limit: usize,
    ) -> Result<(Vec<crate::EntityRow>, Vec<RelationRow>)> {
        let mut active: std::collections::HashMap<String, crate::EntityRow> = self
            .entities(None)?
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        let all = self.relations()?;
        // Discover nodes hop by hop, one batch per distance, so the limit can
        // keep the focus and nearer hops before farther ones.
        // / 逐跳发现节点，每个图距单独成批，超限时先保留焦点与更近的节点。
        let mut nodes = std::collections::HashSet::new();
        let mut batches: Vec<Vec<String>> = Vec::new();
        if active.contains_key(focus) {
            nodes.insert(focus.to_owned());
            batches.push(vec![focus.to_owned()]);
        }
        for _ in 0..hops {
            let mut next = nodes.clone();
            let mut batch = Vec::new();
            for relation in &all {
                if nodes.contains(&relation.from_entity_id)
                    && next.insert(relation.to_entity_id.clone())
                {
                    batch.push(relation.to_entity_id.clone());
                }
                if nodes.contains(&relation.to_entity_id)
                    && next.insert(relation.from_entity_id.clone())
                {
                    batch.push(relation.from_entity_id.clone());
                }
            }
            batches.push(batch);
            nodes = next;
        }
        let mut selected: Vec<crate::EntityRow> = Vec::new();
        for batch in &batches {
            let mut rows: Vec<crate::EntityRow> =
                batch.iter().filter_map(|id| active.remove(id)).collect();
            rows.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            selected.extend(rows);
        }
        selected.truncate(limit);
        let keep: std::collections::HashSet<String> =
            selected.iter().map(|row| row.id.clone()).collect();
        let relations = all
            .into_iter()
            .filter(|relation| {
                keep.contains(&relation.from_entity_id) && keep.contains(&relation.to_entity_id)
            })
            .collect();
        Ok((selected, relations))
    }

    /// Graph pins joined with active entities, so a soft-deleted entity's pin
    /// is simply not returned. / 返回活动词条的图钉；软删除词条的图钉不再返回。
    pub fn graph_pins(&mut self) -> Result<Vec<GraphPinRow>> {
        let mut statement = self.connection.prepare(
            "SELECT p.entity_id, p.x, p.y, p.updated_at
             FROM graph_pins p
             JOIN entities e ON e.id = p.entity_id AND e.deleted_at IS NULL
             ORDER BY p.entity_id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok(GraphPinRow {
                    entity_id: row.get(0)?,
                    x: row.get(1)?,
                    y: row.get(2)?,
                    updated_at: read_u64(row, 3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_graph_pin(&mut self, entity_id: &str, x: f64, y: f64, now: u64) -> Result<()> {
        if !x.is_finite() || !y.is_finite() {
            return Err(StoreError::InvalidDocument(
                "graph pin coordinates must be finite".into(),
            ));
        }
        self.connection.execute(
            "INSERT INTO graph_pins (entity_id, x, y, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(entity_id) DO UPDATE SET x = ?2, y = ?3, updated_at = ?4",
            params![entity_id, x, y, now as i64],
        )?;
        Ok(())
    }

    pub fn clear_graph_pin(&mut self, entity_id: &str) -> Result<bool> {
        let deleted = self
            .connection
            .execute("DELETE FROM graph_pins WHERE entity_id = ?1", [entity_id])?;
        Ok(deleted == 1)
    }
}

fn relation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RelationRow> {
    Ok(RelationRow {
        id: row.get(0)?,
        type_id: row.get(1)?,
        type_label: row.get(2)?,
        inverse_label: row.get(3)?,
        symmetric: row.get::<_, i64>(4)? != 0,
        from_entity_id: row.get(5)?,
        to_entity_id: row.get(6)?,
        note: row.get(7)?,
        evidence_link_id: row.get(8)?,
        evidence_quote: row.get(9)?,
        created_at: read_u64(row, 10)?,
        updated_at: read_u64(row, 11)?,
    })
}

fn read_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    use rusqlite::types::Type;
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| {
        rusqlite::Error::InvalidColumnType(index, format!("column {index}"), Type::Integer)
    })
}
