//! Immutable sources/extractions and editable excerpts (plan §3.5/§8).
//! / 不可变来源/提取版本与可编辑摘录（计划 §3.5/§8）。

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{Result, Store, StoreError, read_u64};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRow {
    pub id: String,
    pub sha256: String,
    pub relative_path: String,
    pub mime: String,
    pub bytes: u64,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRow {
    pub id: String,
    pub asset_id: String,
    pub title: String,
    pub author: String,
    pub source_url: String,
    pub original_filename: String,
    pub sha256: String,
    pub parser_version: String,
    pub extraction_status: String,
    pub active_extraction_id: Option<String>,
    pub imported_at: u64,
    pub chunk_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceChunkRow {
    pub id: String,
    pub source_id: String,
    pub extraction_id: String,
    pub locator: String,
    pub text: String,
    pub ordinal: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcerptRow {
    pub id: String,
    pub source_id: Option<String>,
    pub source_chunk_id: Option<String>,
    pub title: String,
    pub text: String,
    pub note: String,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcerptInsertionRow {
    pub id: String,
    pub excerpt_id: String,
    pub document_id: String,
    pub anchor_id: String,
    pub inserted_quote: String,
    pub created_at: u64,
}

impl Store {
    pub fn upsert_asset(&mut self, asset: &AssetRow) -> Result<()> {
        self.connection.execute(
            "INSERT OR IGNORE INTO assets
             (id, sha256, relative_path, mime, bytes, width, height, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                asset.id,
                asset.sha256,
                asset.relative_path,
                asset.mime,
                asset.bytes as i64,
                asset.width.map(|value| value as i64),
                asset.height.map(|value| value as i64),
                asset.created_at as i64,
            ],
        )?;
        Ok(())
    }

    pub fn asset(&mut self, id: &str) -> Result<Option<AssetRow>> {
        let asset = self
            .connection
            .query_row(
                "SELECT id, sha256, relative_path, mime, bytes, width, height, created_at
                 FROM assets WHERE id = ?1",
                [id],
                asset_from_row,
            )
            .optional()?;
        Ok(asset)
    }

    pub fn asset_by_sha(&mut self, sha256: &str) -> Result<Option<AssetRow>> {
        let asset = self
            .connection
            .query_row(
                "SELECT id, sha256, relative_path, mime, bytes, width, height, created_at
                 FROM assets WHERE sha256 = ?1",
                [sha256],
                asset_from_row,
            )
            .optional()?;
        Ok(asset)
    }

    /// Commits one immutable source + extraction + ordered chunks atomically.
    /// / 单事务提交不可变来源、提取版本与有序块。
    pub fn create_source(
        &mut self,
        source: &SourceRow,
        extraction_id: &str,
        warnings_json: &str,
        chunks: &[(String, String)],
    ) -> Result<()> {
        if chunks.is_empty() {
            return Err(StoreError::InvalidDocument(
                "a source must have at least one chunk".into(),
            ));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO source_documents
             (id, asset_id, title, author, source_url, original_filename, sha256,
              parser_version, extraction_status, active_extraction_id, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'committed', ?9, ?10)",
            params![
                source.id,
                source.asset_id,
                source.title,
                source.author,
                source.source_url,
                source.original_filename,
                source.sha256,
                source.parser_version,
                extraction_id,
                source.imported_at as i64,
            ],
        )?;
        transaction.execute(
            "INSERT INTO source_extractions
             (id, source_id, parser_version, status, warnings_json, created_at)
             VALUES (?1, ?2, ?3, 'committed', ?4, ?5)",
            params![
                extraction_id,
                source.id,
                source.parser_version,
                warnings_json,
                source.imported_at as i64,
            ],
        )?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO source_chunks
                 (id, source_id, extraction_id, locator, text, ordinal)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (ordinal, (locator, text)) in chunks.iter().enumerate() {
                statement.execute(params![
                    format!("{}:chunk:{ordinal}", source.id),
                    source.id,
                    extraction_id,
                    locator,
                    text,
                    ordinal as i64,
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn sources(&mut self) -> Result<Vec<SourceRow>> {
        let mut statement = self.connection.prepare(
            "SELECT s.id, s.asset_id, s.title, s.author, s.source_url,
                    s.original_filename, s.sha256, s.parser_version,
                    s.extraction_status, s.active_extraction_id, s.imported_at,
                    (SELECT count(*) FROM source_chunks c WHERE c.source_id = s.id)
             FROM source_documents s
             ORDER BY s.imported_at DESC, s.id",
        )?;
        let rows = statement
            .query_map([], source_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn source(&mut self, id: &str) -> Result<Option<SourceRow>> {
        let source = self
            .connection
            .query_row(
                "SELECT s.id, s.asset_id, s.title, s.author, s.source_url,
                        s.original_filename, s.sha256, s.parser_version,
                        s.extraction_status, s.active_extraction_id, s.imported_at,
                        (SELECT count(*) FROM source_chunks c WHERE c.source_id = s.id)
                 FROM source_documents s WHERE s.id = ?1",
                [id],
                source_from_row,
            )
            .optional()?;
        Ok(source)
    }

    pub fn source_chunks(&mut self, source_id: &str) -> Result<Vec<SourceChunkRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, source_id, extraction_id, locator, text, ordinal
             FROM source_chunks WHERE source_id = ?1 ORDER BY ordinal",
        )?;
        let rows = statement
            .query_map([source_id], |row| {
                Ok(SourceChunkRow {
                    id: row.get(0)?,
                    source_id: row.get(1)?,
                    extraction_id: row.get(2)?,
                    locator: row.get(3)?,
                    text: row.get(4)?,
                    ordinal: read_u64(row, 5, "chunk ordinal")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn insert_excerpt(&mut self, excerpt: &ExcerptRow) -> Result<()> {
        self.connection.execute(
            "INSERT INTO excerpts
             (id, source_id, source_chunk_id, title, text, note, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                excerpt.id,
                excerpt.source_id,
                excerpt.source_chunk_id,
                excerpt.title,
                excerpt.text,
                excerpt.note,
                excerpt.created_at as i64,
                excerpt.updated_at as i64,
            ],
        )?;
        Ok(())
    }

    pub fn excerpts(&mut self) -> Result<Vec<ExcerptRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, source_id, source_chunk_id, title, text, note, created_at, updated_at
             FROM excerpts ORDER BY created_at DESC, id",
        )?;
        let rows = statement
            .query_map([], excerpt_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn excerpt(&mut self, id: &str) -> Result<Option<ExcerptRow>> {
        let excerpt = self
            .connection
            .query_row(
                "SELECT id, source_id, source_chunk_id, title, text, note, created_at, updated_at
                 FROM excerpts WHERE id = ?1",
                [id],
                excerpt_from_row,
            )
            .optional()?;
        Ok(excerpt)
    }

    pub fn update_excerpt(
        &mut self,
        id: &str,
        title: &str,
        text: &str,
        note: &str,
        now: u64,
    ) -> Result<bool> {
        if text.trim().is_empty() {
            return Err(StoreError::InvalidDocument(
                "excerpt text must be nonempty".into(),
            ));
        }
        let changed = self.connection.execute(
            "UPDATE excerpts SET title = ?2, text = ?3, note = ?4, updated_at = ?5 WHERE id = ?1",
            params![id, title, text, note, now as i64],
        )?;
        Ok(changed == 1)
    }

    pub fn delete_excerpt(&mut self, id: &str) -> Result<bool> {
        let changed = self
            .connection
            .execute("DELETE FROM excerpts WHERE id = ?1", [id])?;
        Ok(changed == 1)
    }

    pub fn set_excerpt_tags(&mut self, excerpt_id: &str, tags: &[String], now: u64) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM excerpt_tags WHERE excerpt_id = ?1",
            [excerpt_id],
        )?;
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
                "INSERT OR IGNORE INTO excerpt_tags (excerpt_id, tag_id) VALUES (?1, ?2)",
                params![excerpt_id, tag_id],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn excerpt_tags(&mut self, excerpt_id: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT tags.name FROM excerpt_tags
             JOIN tags ON tags.id = excerpt_tags.tag_id
             WHERE excerpt_tags.excerpt_id = ?1 ORDER BY tags.name",
        )?;
        let tags = statement
            .query_map([excerpt_id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(tags)
    }

    /// Replaces all tags of one source in a single transaction. Source rows
    /// and extracted chunks stay immutable; only the tag links change.
    /// / 单事务替换一个来源的全部标签；来源行与提取块保持不可变，仅标签关系变化。
    pub fn set_source_tags(&mut self, source_id: &str, tags: &[String], now: u64) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM source_tags WHERE source_id = ?1", [source_id])?;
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
                "INSERT OR IGNORE INTO source_tags (source_id, tag_id) VALUES (?1, ?2)",
                params![source_id, tag_id],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Tags of one source, alphabetically. / 某来源的标签，按名称排序。
    pub fn source_tags(&mut self, source_id: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT tags.name FROM source_tags
             JOIN tags ON tags.id = source_tags.tag_id
             WHERE source_tags.source_id = ?1 ORDER BY tags.name",
        )?;
        let tags = statement
            .query_map([source_id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(tags)
    }

    pub fn record_excerpt_insertion(&mut self, insertion: &ExcerptInsertionRow) -> Result<()> {
        self.connection.execute(
            "INSERT INTO excerpt_insertions
             (id, excerpt_id, document_id, anchor_id, inserted_quote, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                insertion.id,
                insertion.excerpt_id,
                insertion.document_id,
                insertion.anchor_id,
                insertion.inserted_quote,
                insertion.created_at as i64,
            ],
        )?;
        Ok(())
    }

    pub fn excerpt_insertions(&mut self, excerpt_id: &str) -> Result<Vec<ExcerptInsertionRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, excerpt_id, document_id, anchor_id, inserted_quote, created_at
             FROM excerpt_insertions WHERE excerpt_id = ?1 ORDER BY created_at DESC, id",
        )?;
        let rows = statement
            .query_map([excerpt_id], |row| {
                Ok(ExcerptInsertionRow {
                    id: row.get(0)?,
                    excerpt_id: row.get(1)?,
                    document_id: row.get(2)?,
                    anchor_id: row.get(3)?,
                    inserted_quote: row.get(4)?,
                    created_at: read_u64(row, 5, "insertion created_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

fn asset_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetRow> {
    Ok(AssetRow {
        id: row.get(0)?,
        sha256: row.get(1)?,
        relative_path: row.get(2)?,
        mime: row.get(3)?,
        bytes: read_u64(row, 4, "asset bytes")?,
        width: row
            .get::<_, Option<i64>>(5)?
            .map(|value| value.max(0) as u64),
        height: row
            .get::<_, Option<i64>>(6)?
            .map(|value| value.max(0) as u64),
        created_at: read_u64(row, 7, "asset created_at")?,
    })
}

fn source_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SourceRow> {
    Ok(SourceRow {
        id: row.get(0)?,
        asset_id: row.get(1)?,
        title: row.get(2)?,
        author: row.get(3)?,
        source_url: row.get(4)?,
        original_filename: row.get(5)?,
        sha256: row.get(6)?,
        parser_version: row.get(7)?,
        extraction_status: row.get(8)?,
        active_extraction_id: row.get(9)?,
        imported_at: read_u64(row, 10, "source imported_at")?,
        chunk_count: read_u64(row, 11, "source chunk count")?,
    })
}

fn excerpt_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExcerptRow> {
    Ok(ExcerptRow {
        id: row.get(0)?,
        source_id: row.get(1)?,
        source_chunk_id: row.get(2)?,
        title: row.get(3)?,
        text: row.get(4)?,
        note: row.get(5)?,
        created_at: read_u64(row, 6, "excerpt created_at")?,
        updated_at: read_u64(row, 7, "excerpt updated_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "lorea-materials-{tag}-{}-{}",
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
    fn source_chunks_excerpts_tags_and_insertion_roundtrip() {
        let (dir, mut store) = temp_store("roundtrip");
        store
            .upsert_asset(&AssetRow {
                id: "asset-1".into(),
                sha256: "a".repeat(64),
                relative_path: "assets/aa/a".into(),
                mime: "text/plain".into(),
                bytes: 12,
                width: None,
                height: None,
                created_at: 1,
            })
            .unwrap();
        store
            .create_source(
                &SourceRow {
                    id: "source-1".into(),
                    asset_id: "asset-1".into(),
                    title: "素材书".into(),
                    author: "作者".into(),
                    source_url: String::new(),
                    original_filename: "book.txt".into(),
                    sha256: "a".repeat(64),
                    parser_version: "lorea-import/1".into(),
                    extraction_status: "committed".into(),
                    active_extraction_id: Some("ex-1".into()),
                    imported_at: 2,
                    chunk_count: 0,
                },
                "ex-1",
                "[]",
                &[
                    ("char:0".into(), "第一段".into()),
                    ("char:4".into(), "第二段".into()),
                ],
            )
            .unwrap();
        let sources = store.sources().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].title, "素材书");
        assert_eq!(sources[0].chunk_count, 2);
        let chunks = store.source_chunks("source-1").unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].text, "第二段");
        assert_eq!(chunks[0].id, "source-1:chunk:0");

        store
            .insert_excerpt(&ExcerptRow {
                id: "excerpt-1".into(),
                source_id: Some("source-1".into()),
                source_chunk_id: Some("source-1:chunk:0".into()),
                title: "卡片".into(),
                text: "第一段".into(),
                note: "备注".into(),
                created_at: 3,
                updated_at: 3,
            })
            .unwrap();
        store
            .set_excerpt_tags("excerpt-1", &["氛围".into()], 4)
            .unwrap();
        assert_eq!(store.excerpt_tags("excerpt-1").unwrap(), vec!["氛围"]);
        assert!(
            store
                .update_excerpt("excerpt-1", "卡片", "改写", "", 5)
                .unwrap()
        );
        assert_eq!(store.excerpt("excerpt-1").unwrap().unwrap().text, "改写");

        // Source tags are separate from excerpt tags and replace atomically.
        // / 来源标签与摘录标签分离，并以单事务替换。
        store
            .set_source_tags("source-1", &["氛围".into(), "参考".into()], 7)
            .unwrap();
        assert_eq!(
            store.source_tags("source-1").unwrap(),
            vec!["参考".to_owned(), "氛围".to_owned()]
        );
        store
            .set_source_tags("source-1", &["参考".into()], 8)
            .unwrap();
        assert_eq!(store.source_tags("source-1").unwrap(), vec!["参考"]);
        assert_eq!(store.excerpt_tags("excerpt-1").unwrap(), vec!["氛围"]);

        store.create_chapter("c1", "第一章", "d1").unwrap();
        store
            .record_excerpt_insertion(&ExcerptInsertionRow {
                id: "ins-1".into(),
                excerpt_id: "excerpt-1".into(),
                document_id: "d1".into(),
                anchor_id: String::new(),
                inserted_quote: "改写".into(),
                created_at: 6,
            })
            .unwrap();
        assert_eq!(store.excerpt_insertions("excerpt-1").unwrap().len(), 1);
        assert!(store.delete_excerpt("excerpt-1").unwrap());
        assert!(store.excerpt("excerpt-1").unwrap().is_none());
        assert!(store.excerpt_insertions("excerpt-1").unwrap().is_empty());

        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }
}
