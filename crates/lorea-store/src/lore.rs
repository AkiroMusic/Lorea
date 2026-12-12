//! Lore entities: six built-in kinds, aliases, tags, typed fields, field links
//! and shared gallery references. Entity identity is a UUID row; display names
//! are never used as keys. Introductions are ordinary documents so the prose
//! engine and anchors can serve them. `/ 设定词条：六类内置类型、别名、标签、
//! 类型字段、字段链接与共享图集引用。词条以 UUID 行作身份，显示名绝不作为键；
//! 介绍是普通 documents 行，可复用正文引擎与锚点。

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{Result, Store, StoreError, read_u64, validate_anchors};

/// The six built-in lore entity kinds (plan §3.6). / 六类内置设定词条。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntityKind {
    Person,
    Place,
    Organization,
    Item,
    Event,
    Concept,
}

impl EntityKind {
    pub const ALL: [Self; 6] = [
        Self::Person,
        Self::Place,
        Self::Organization,
        Self::Item,
        Self::Event,
        Self::Concept,
    ];

    /// Canonical database spelling. / 数据库规范拼写。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Place => "Place",
            Self::Organization => "Organization",
            Self::Item => "Item",
            Self::Event => "Event",
            Self::Concept => "Concept",
        }
    }

    /// Bilingual display label. / 双语显示标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Person => "人物 / Person",
            Self::Place => "地点 / Place",
            Self::Organization => "组织 / Organization",
            Self::Item => "物品 / Item",
            Self::Event => "事件 / Event",
            Self::Concept => "概念 / Concept",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str().eq_ignore_ascii_case(raw))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityRow {
    pub id: String,
    pub kind: EntityKind,
    pub name: String,
    pub intro_document_id: String,
    pub deleted_at: Option<u64>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDefinitionRow {
    pub id: String,
    pub entity_kind: EntityKind,
    pub key: String,
    pub label: String,
    pub value_type: String,
    pub validation_json: String,
    pub sort_order: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityFieldLinkRow {
    pub field_id: String,
    pub target_id: String,
    pub sort_order: u64,
}

/// One explicit text link (or manual paragraph association) to an entity,
/// with the current anchor evidence for backlinks. `/ 一条指向词条的显式正文
/// 链接（或手工段落关联），带当前锚点证据用于出场回查。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityLinkHit {
    pub id: String,
    pub document_id: String,
    pub anchor_id: String,
    pub target_entity_id: String,
    pub origin: String,
    pub created_at: u64,
    pub chapter_title: String,
    pub quote: String,
    pub range_utf8: std::ops::Range<usize>,
    pub anchor_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityImageRow {
    pub id: String,
    pub entity_id: String,
    pub asset_id: String,
    pub caption: String,
    pub sort_order: u64,
}

impl Store {
    /// Creates an entity and its empty introduction document in one
    /// transaction. / 单事务创建词条与其空介绍文档。
    pub fn create_entity(
        &mut self,
        id: &str,
        kind: EntityKind,
        name: &str,
        intro_document_id: &str,
        now: u64,
    ) -> Result<()> {
        let name = name.trim();
        if id.is_empty() || name.is_empty() || intro_document_id.is_empty() {
            return Err(StoreError::InvalidDocument(
                "entity id, name and intro document id must be nonempty".into(),
            ));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO documents (id, revision, text) VALUES (?1, 0, '')",
            [intro_document_id],
        )?;
        transaction.execute(
            "INSERT INTO entities (id, kind, name, intro_document_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![id, kind.as_str(), name, intro_document_id, now as i64],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Active entities, optionally filtered by kind, ordered by name.
    /// / 活动词条，可按类型筛选，按名称排序。
    pub fn entities(&mut self, kind: Option<EntityKind>) -> Result<Vec<EntityRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, kind, name, intro_document_id, deleted_at, created_at, updated_at
             FROM entities WHERE deleted_at IS NULL
               AND (?1 IS NULL OR kind = ?1)
             ORDER BY name, id",
        )?;
        let kind = kind.map(EntityKind::as_str);
        let rows = statement
            .query_map([kind], |row| {
                let raw: String = row.get(1)?;
                Ok(EntityRow {
                    id: row.get(0)?,
                    kind: EntityKind::parse(&raw).unwrap_or(EntityKind::Concept),
                    name: row.get(2)?,
                    intro_document_id: row.get(3)?,
                    deleted_at: row.get::<_, Option<i64>>(4)?.map(|value| value as u64),
                    created_at: read_u64(row, 5, "entity created_at")?,
                    updated_at: read_u64(row, 6, "entity updated_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn entity(&mut self, id: &str) -> Result<Option<EntityRow>> {
        let entity = self
            .connection
            .query_row(
                "SELECT id, kind, name, intro_document_id, deleted_at, created_at, updated_at
                 FROM entities WHERE id = ?1",
                [id],
                |row| {
                    let raw: String = row.get(1)?;
                    Ok(EntityRow {
                        id: row.get(0)?,
                        kind: EntityKind::parse(&raw).unwrap_or(EntityKind::Concept),
                        name: row.get(2)?,
                        intro_document_id: row.get(3)?,
                        deleted_at: row.get::<_, Option<i64>>(4)?.map(|value| value as u64),
                        created_at: read_u64(row, 5, "entity created_at")?,
                        updated_at: read_u64(row, 6, "entity updated_at")?,
                    })
                },
            )
            .optional()?;
        Ok(entity)
    }

    pub fn rename_entity(&mut self, id: &str, name: &str, now: u64) -> Result<bool> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::InvalidDocument(
                "entity name must be nonempty".into(),
            ));
        }
        let changed = self.connection.execute(
            "UPDATE entities SET name = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, name, now as i64],
        )?;
        Ok(changed == 1)
    }

    pub fn soft_delete_entity(&mut self, id: &str, now: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE entities SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id, now as i64],
        )?;
        Ok(())
    }

    pub fn restore_entity(&mut self, id: &str, now: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE entities SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now as i64],
        )?;
        Ok(())
    }

    /// Replaces an entity's aliases. / 替换词条别名。
    pub fn set_entity_aliases(&mut self, entity_id: &str, aliases: &[String]) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM entity_aliases WHERE entity_id = ?1",
            [entity_id],
        )?;
        for (index, alias) in aliases.iter().enumerate() {
            let alias = alias.trim();
            if alias.is_empty() {
                continue;
            }
            transaction.execute(
                "INSERT INTO entity_aliases (id, entity_id, alias) VALUES (?1, ?2, ?3)",
                params![format!("{entity_id}:alias:{index}"), entity_id, alias],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn entity_aliases(&mut self, entity_id: &str) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT alias FROM entity_aliases WHERE entity_id = ?1 ORDER BY alias")?;
        let aliases = statement
            .query_map([entity_id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(aliases)
    }

    /// Replaces an entity's tag names, creating missing tag rows.
    /// / 替换词条标签名，缺失标签自动创建。
    pub fn set_entity_tags(&mut self, entity_id: &str, tags: &[String], now: u64) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM entity_tags WHERE entity_id = ?1", [entity_id])?;
        for tag in tags {
            let tag = tag.trim();
            if tag.is_empty() {
                continue;
            }
            let tag_id = format!("tag:{tag}");
            transaction.execute(
                "INSERT OR IGNORE INTO tags (id, name, created_at) VALUES (?1, ?2, ?3)",
                params![tag_id, tag, now as i64],
            )?;
            transaction.execute(
                "INSERT OR IGNORE INTO entity_tags (entity_id, tag_id) VALUES (?1, ?2)",
                params![entity_id, tag_id],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn entity_tags(&mut self, entity_id: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT tags.name FROM entity_tags
             JOIN tags ON tags.id = entity_tags.tag_id
             WHERE entity_tags.entity_id = ?1 ORDER BY tags.name",
        )?;
        let tags = statement
            .query_map([entity_id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(tags)
    }

    pub fn field_definitions(&mut self, kind: EntityKind) -> Result<Vec<FieldDefinitionRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, entity_kind, key, label, value_type, validation_json, sort_order
             FROM field_definitions WHERE entity_kind = ?1 ORDER BY sort_order, id",
        )?;
        let rows = statement
            .query_map([kind.as_str()], |row| {
                let raw: String = row.get(1)?;
                Ok(FieldDefinitionRow {
                    id: row.get(0)?,
                    entity_kind: EntityKind::parse(&raw).unwrap_or(EntityKind::Concept),
                    key: row.get(2)?,
                    label: row.get(3)?,
                    value_type: row.get(4)?,
                    validation_json: row.get(5)?,
                    sort_order: read_u64(row, 6, "field sort_order")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_field_value(
        &mut self,
        entity_id: &str,
        field_id: &str,
        value_json: &str,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO entity_field_values (entity_id, field_id, value_json)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(entity_id, field_id) DO UPDATE SET value_json = excluded.value_json",
            params![entity_id, field_id, value_json],
        )?;
        Ok(())
    }

    pub fn delete_field_value(&mut self, entity_id: &str, field_id: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM entity_field_values WHERE entity_id = ?1 AND field_id = ?2",
            params![entity_id, field_id],
        )?;
        Ok(())
    }

    pub fn field_values(&mut self, entity_id: &str) -> Result<Vec<(String, String)>> {
        let mut statement = self
            .connection
            .prepare("SELECT field_id, value_json FROM entity_field_values WHERE entity_id = ?1")?;
        let rows = statement
            .query_map([entity_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_field_links(
        &mut self,
        entity_id: &str,
        field_id: &str,
        targets: &[String],
    ) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM entity_field_links WHERE entity_id = ?1 AND field_id = ?2",
            params![entity_id, field_id],
        )?;
        for (index, target) in targets.iter().enumerate() {
            transaction.execute(
                "INSERT OR IGNORE INTO entity_field_links
                 (entity_id, field_id, target_id, sort_order) VALUES (?1, ?2, ?3, ?4)",
                params![entity_id, field_id, target, index as i64],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn field_links(&mut self, entity_id: &str) -> Result<Vec<EntityFieldLinkRow>> {
        let mut statement = self.connection.prepare(
            "SELECT field_id, target_id, sort_order FROM entity_field_links
             WHERE entity_id = ?1 ORDER BY field_id, sort_order",
        )?;
        let rows = statement
            .query_map([entity_id], |row| {
                Ok(EntityFieldLinkRow {
                    field_id: row.get(0)?,
                    target_id: row.get(1)?,
                    sort_order: read_u64(row, 2, "field link sort_order")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Atomically rewrites anchors plus explicit entity-link upserts/deletes at
    /// `expected_revision`, like the annotation bundle. `/ 与批注包相同，在
    /// expected_revision 上原子重写锚点并应用显式链接增删。
    pub fn save_entity_link_bundle(
        &mut self,
        document_id: &str,
        expected_revision: u64,
        anchors: &[crate::StoredAnchor],
        upserts: &[EntityLinkHit],
        deleted: &[String],
    ) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actual: Option<u64> = transaction
            .query_row(
                "SELECT revision FROM documents WHERE id = ?1",
                [document_id],
                |row| read_u64(row, 0, "revision"),
            )
            .optional()?;
        if actual != Some(expected_revision) {
            return Err(StoreError::RevisionConflict {
                expected: crate::ExpectedRevision::Exact(expected_revision),
                actual,
            });
        }
        // Bundle writes pass the same anchor gate as save()/load(), so a dirty
        // text/anchor window cannot persist rows that load() would refuse.
        // / 包写入通过与 save()/load() 相同的锚点闸：脏的正文/锚点窗口无法落库
        // load() 会拒读的行。
        let text: String = transaction.query_row(
            "SELECT text FROM documents WHERE id = ?1",
            [document_id],
            |row| row.get(0),
        )?;
        validate_anchors(document_id, expected_revision, &text, anchors)?;
        transaction.execute("DELETE FROM anchors WHERE document_id = ?1", [document_id])?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO anchors
                 (id, document_id, revision, start_byte, end_byte, quote, prefix, suffix, state, purpose)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for anchor in anchors {
                statement.execute(params![
                    anchor.id,
                    anchor.document_id,
                    anchor.revision as i64,
                    anchor.start_byte as i64,
                    anchor.end_byte as i64,
                    anchor.quote,
                    anchor.prefix,
                    anchor.suffix,
                    anchor.state,
                    anchor.purpose,
                ])?;
            }
        }
        for link in upserts {
            if link.document_id != document_id {
                return Err(StoreError::InvalidDocument(
                    "link must belong to the bundle document".into(),
                ));
            }
            transaction.execute(
                "INSERT OR IGNORE INTO entity_links
                 (id, document_id, anchor_id, target_entity_id, origin, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    link.id,
                    link.document_id,
                    link.anchor_id,
                    link.target_entity_id,
                    link.origin,
                    link.created_at as i64,
                ],
            )?;
        }
        for id in deleted {
            transaction.execute(
                "DELETE FROM entity_links WHERE id = ?1 AND document_id = ?2",
                params![id, document_id],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Explicit links to one entity, with chapter order and anchor evidence.
    /// / 指向某词条的显式链接，带章节顺序与锚点证据。
    pub fn entity_links_for_target(&mut self, target_id: &str) -> Result<Vec<EntityLinkHit>> {
        let mut statement = self.connection.prepare(
            "SELECT el.id, el.document_id, el.anchor_id, el.target_entity_id, el.origin,
                    el.created_at, COALESCE(c.title, ''), COALESCE(a.quote, ''),
                    COALESCE(a.start_byte, 0), COALESCE(a.end_byte, 0),
                    COALESCE(a.state, 'Detached')
             FROM entity_links el
             LEFT JOIN chapters c ON c.document_id = el.document_id
             LEFT JOIN anchors a ON a.document_id = el.document_id AND a.id = el.anchor_id
             WHERE el.target_entity_id = ?1
             ORDER BY COALESCE(c.sort_order, 0), COALESCE(a.start_byte, 0), el.id",
        )?;
        let rows = statement
            .query_map([target_id], link_hit_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Explicit links inside one document, for painting underlines.
    /// / 某文档内的显式链接，用于绘制下划线/边框。
    pub fn entity_links_for_document(&mut self, document_id: &str) -> Result<Vec<EntityLinkHit>> {
        let mut statement = self.connection.prepare(
            "SELECT el.id, el.document_id, el.anchor_id, el.target_entity_id, el.origin,
                    el.created_at, COALESCE(c.title, ''), COALESCE(a.quote, ''),
                    COALESCE(a.start_byte, 0), COALESCE(a.end_byte, 0),
                    COALESCE(a.state, 'Detached')
             FROM entity_links el
             LEFT JOIN chapters c ON c.document_id = el.document_id
             LEFT JOIN anchors a ON a.document_id = el.document_id AND a.id = el.anchor_id
             WHERE el.document_id = ?1
             ORDER BY COALESCE(a.start_byte, 0), el.id",
        )?;
        let rows = statement
            .query_map([document_id], link_hit_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -----------------------------------------------------------------------
    // Entity images
    // -----------------------------------------------------------------------

    pub fn add_entity_image(&mut self, image: &EntityImageRow) -> Result<()> {
        self.connection.execute(
            "INSERT INTO entity_images (id, entity_id, asset_id, caption, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                image.id,
                image.entity_id,
                image.asset_id,
                image.caption,
                image.sort_order as i64,
            ],
        )?;
        Ok(())
    }

    pub fn entity_images(&mut self, entity_id: &str) -> Result<Vec<EntityImageRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, entity_id, asset_id, caption, sort_order FROM entity_images
             WHERE entity_id = ?1 ORDER BY sort_order, id",
        )?;
        let rows = statement
            .query_map([entity_id], |row| {
                Ok(EntityImageRow {
                    id: row.get(0)?,
                    entity_id: row.get(1)?,
                    asset_id: row.get(2)?,
                    caption: row.get(3)?,
                    sort_order: read_u64(row, 4, "image sort_order")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn update_entity_image_caption(&mut self, id: &str, caption: &str) -> Result<()> {
        self.connection.execute(
            "UPDATE entity_images SET caption = ?2 WHERE id = ?1",
            params![id, caption],
        )?;
        Ok(())
    }

    pub fn remove_entity_image(&mut self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM entity_images WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn link_hit_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EntityLinkHit> {
    Ok(EntityLinkHit {
        id: row.get(0)?,
        document_id: row.get(1)?,
        anchor_id: row.get(2)?,
        target_entity_id: row.get(3)?,
        origin: row.get(4)?,
        created_at: read_u64(row, 5, "link created_at")?,
        chapter_title: row.get(6)?,
        quote: row.get(7)?,
        range_utf8: read_u64(row, 8, "link start")? as usize
            ..read_u64(row, 9, "link end")? as usize,
        anchor_state: row.get(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_store(tag: &str) -> (PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "lorea-lore-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("data.sqlite3")).unwrap();
        (dir, store)
    }

    #[test]
    fn entity_intro_aliases_tags_fields_and_images_roundtrip() {
        let (dir, mut store) = temp_store("roundtrip");
        store
            .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
            .unwrap();
        assert_eq!(
            store.load("intro-1").unwrap().expect("intro document").text,
            "",
            "entity creation seeds an empty introduction document"
        );
        assert_eq!(store.entities(None).unwrap().len(), 1);
        assert_eq!(store.entities(Some(EntityKind::Place)).unwrap().len(), 0);
        assert!(store.rename_entity("e1", "林舟舟", 2).unwrap());
        assert_eq!(store.entity("e1").unwrap().unwrap().name, "林舟舟");

        store
            .set_entity_aliases("e1", &["阿舟".into(), "林先生".into(), "  ".into()])
            .unwrap();
        assert_eq!(
            store.entity_aliases("e1").unwrap(),
            vec!["林先生".to_owned(), "阿舟".to_owned()]
        );

        store
            .set_entity_tags("e1", &["主角".into(), "港口".into()], 3)
            .unwrap();
        assert_eq!(
            store.entity_tags("e1").unwrap(),
            vec!["主角".to_owned(), "港口".to_owned()]
        );

        let definitions = store.field_definitions(EntityKind::Person).unwrap();
        assert_eq!(definitions.len(), 6, "six built-in person fields");
        let identity = definitions
            .iter()
            .find(|field| field.key == "identity")
            .unwrap();
        store
            .set_field_value("e1", &identity.id, "\"船工\"")
            .unwrap();
        assert_eq!(
            store.field_values("e1").unwrap(),
            vec![(identity.id.clone(), "\"船工\"".to_owned())]
        );
        store.delete_field_value("e1", &identity.id).unwrap();
        assert!(store.field_values("e1").unwrap().is_empty());

        store
            .create_entity("e2", EntityKind::Person, "老周", "intro-2", 4)
            .unwrap();
        store
            .set_field_links("e1", &identity.id, &["e2".into()])
            .unwrap();
        let links = store.field_links("e1").unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target_id, "e2");

        store
            .connection
            .execute(
                "INSERT INTO assets (id, sha256, relative_path, mime, bytes, created_at)
                 VALUES ('asset-1', ?1, 'assets/x.png', 'image/png', 12, 5)",
                ["a".repeat(64)],
            )
            .unwrap();
        store
            .add_entity_image(&EntityImageRow {
                id: "image-1".into(),
                entity_id: "e1".into(),
                asset_id: "asset-1".into(),
                caption: "初稿".into(),
                sort_order: 0,
            })
            .unwrap();
        store
            .update_entity_image_caption("image-1", "定稿")
            .unwrap();
        let images = store.entity_images("e1").unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].caption, "定稿");
        store.remove_entity_image("image-1").unwrap();
        assert!(store.entity_images("e1").unwrap().is_empty());

        store.soft_delete_entity("e1", 6).unwrap();
        assert_eq!(store.entities(None).unwrap().len(), 1);
        store.restore_entity("e1", 7).unwrap();
        assert_eq!(store.entities(None).unwrap().len(), 2);

        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// One automatic mention candidate for a document revision.
/// / 某文档版本的一条自动提及候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionCandidateRow {
    pub id: String,
    pub document_id: String,
    pub revision: u64,
    pub start_byte: usize,
    pub end_byte: usize,
    pub entity_id: String,
    pub matcher_version: String,
    pub ignored: bool,
}

impl Store {
    /// Replaces all candidates for one document/matcher atomically; rows from
    /// older revisions are dropped too, so stale byte ranges can never be
    /// confirmed after the text drifts.
    /// / 按文档与匹配器原子替换候选；旧版本的行一并删除，正文漂移后陈旧字节
    /// 范围不再可被确认。
    pub fn replace_mention_candidates(
        &mut self,
        document_id: &str,
        revision: u64,
        matcher_version: &str,
        candidates: &[(String, usize, usize, String)],
    ) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM mention_candidates WHERE document_id = ?1 AND matcher_version = ?2",
            params![document_id, matcher_version],
        )?;
        {
            let mut statement = transaction.prepare(
                "INSERT OR IGNORE INTO mention_candidates
                 (id, document_id, revision, start_byte, end_byte, entity_id, matcher_version, ignored)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
            )?;
            for (id, start, end, entity_id) in candidates {
                statement.execute(params![
                    id,
                    document_id,
                    revision as i64,
                    *start as i64,
                    *end as i64,
                    entity_id,
                    matcher_version,
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn mention_candidates(&mut self, document_id: &str) -> Result<Vec<MentionCandidateRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, document_id, revision, start_byte, end_byte, entity_id, matcher_version, ignored
             FROM mention_candidates WHERE document_id = ?1 ORDER BY start_byte, end_byte, id",
        )?;
        let rows = statement
            .query_map([document_id], |row| {
                Ok(MentionCandidateRow {
                    id: row.get(0)?,
                    document_id: row.get(1)?,
                    revision: read_u64(row, 2, "candidate revision")?,
                    start_byte: read_u64(row, 3, "candidate start")? as usize,
                    end_byte: read_u64(row, 4, "candidate end")? as usize,
                    entity_id: row.get(5)?,
                    matcher_version: row.get(6)?,
                    ignored: row.get::<_, i64>(7)? != 0,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_mention_ignored(&mut self, id: &str, ignored: bool) -> Result<()> {
        self.connection.execute(
            "UPDATE mention_candidates SET ignored = ?2 WHERE id = ?1",
            params![id, if ignored { 1_i64 } else { 0 }],
        )?;
        Ok(())
    }
}
