//! Phase 0 SQLite persistence spike; not a final project file format.
//! Phase 0 SQLite 持久化原型；不代表最终项目文件格式。
//!
//! A single owner holds `Store` (`Connection` is not `Sync`). The app should
//! route storage work to one worker. / 单一 owner 持有 Store，应用后续通过 worker 调用。

use std::{
    collections::HashSet,
    error::Error,
    fmt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, MAIN_DB, OptionalExtension, TransactionBehavior, params, types::Type};

const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../../../migrations/0001_spike.sql")),
    (2, include_str!("../../../migrations/0002_chapters.sql")),
    (3, include_str!("../../../migrations/0003_app_state.sql")),
    (
        4,
        include_str!("../../../migrations/0004_annotations_history_assets.sql"),
    ),
    (5, include_str!("../../../migrations/0005_entities.sql")),
    (
        6,
        include_str!("../../../migrations/0006_sources_excerpts.sql"),
    ),
    (7, include_str!("../../../migrations/0007_source_tags.sql")),
    (
        8,
        include_str!("../../../migrations/0008_chapter_groups.sql"),
    ),
    (
        9,
        include_str!("../../../migrations/0009_annotation_colors.sql"),
    ),
    (
        10,
        include_str!("../../../migrations/0010_chapter_group_nesting.sql"),
    ),
    (
        11,
        include_str!("../../../migrations/0011_project_metadata.sql"),
    ),
    (12, include_str!("../../../migrations/0012_relations.sql")),
    (
        13,
        include_str!("../../../migrations/0013_calendars_events.sql"),
    ),
    (
        14,
        include_str!("../../../migrations/0014_member_of_inverse_label.sql"),
    ),
    (
        15,
        include_str!("../../../migrations/0015_excerpt_insertions_index.sql"),
    ),
];

mod consistency;
mod lore;
mod materials;
mod relations;
mod search;
mod story_time;
pub use consistency::{ConsistencyIssue, ConsistencyReport, IssueSeverity};
pub use lore::{
    EntityFieldLinkRow, EntityImageRow, EntityKind, EntityLinkHit, EntityRow, FieldDefinitionRow,
    MentionCandidateRow,
};
pub use materials::{AssetRow, ExcerptInsertionRow, ExcerptRow, SourceChunkRow, SourceRow};
pub use relations::{GraphPinRow, RelationRow, RelationTypeRow};
pub use search::{SearchFilter, SearchHit, SearchOutcome, SearchScope, SearchTotals};
pub use story_time::{CalendarParts, CalendarRow, EventTimeRow};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedDocument {
    pub id: String,
    pub revision: u64,
    pub text: String,
    pub anchors: Vec<StoredAnchor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAnchor {
    pub id: String,
    pub document_id: String,
    pub revision: u64,
    pub start_byte: usize,
    pub end_byte: usize,
    pub quote: String,
    pub prefix: String,
    pub suffix: String,
    pub state: String,
    pub purpose: String,
}

/// Explicit insert/update precondition. / 显式区分首次插入与版本匹配更新。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedRevision {
    Missing,
    Exact(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRow {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub created_at: u64,
    pub updated_at: u64,
}

/// One volume / outline group. Chapters with `group_id = None` are ungrouped.
/// / 一个卷/大纲分组；`group_id = None` 的章节为未分卷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterGroupRow {
    pub id: String,
    pub title: String,
    /// Parent folder; `None` is a root volume. / 父分组；`None` 为根卷。
    pub parent_id: Option<String>,
    pub sort_order: u64,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterRow {
    pub id: String,
    pub title: String,
    pub document_id: String,
    /// Owning volume; `None` is the ungrouped section. / 所属卷；`None` 为未分卷。
    pub group_id: Option<String>,
    pub sort_order: u64,
    pub created_at: u64,
    /// `Some` marks the chapter as trashed. / 有值即处于回收站。
    pub deleted_at: Option<u64>,
}

/// One annotation: content and resolution state live here, separate from its
/// anchor. `/ 一条批注：内容与解决状态在此，独立于锚点。`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationRow {
    pub id: String,
    pub document_id: String,
    pub anchor_id: String,
    pub body: String,
    /// Palette key: yellow, green, blue or pink. / 色板键：黄、绿、蓝、粉。
    pub color: String,
    pub resolved_at: Option<u64>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// One finite history checkpoint. `anchors_json` is produced by the app from
/// the exact anchor snapshot of `revision`; the store treats it as opaque
/// versioned data. `/ 一次有限历史检查点；anchors_json 由应用按该版本的精确
/// 锚点快照生成，存储层按版本化不透明数据处理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentVersionRow {
    pub id: String,
    pub document_id: String,
    pub revision: u64,
    pub text: String,
    pub anchors_json: String,
    pub reason: String,
    pub created_at: u64,
}

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    InvalidDocument(String),
    RevisionConflict {
        expected: ExpectedRevision,
        actual: Option<u64>,
    },
    UnsupportedSchema(i64),
    SchemaMismatch(String),
    Backup(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "SQLite: {error}"),
            Self::InvalidDocument(reason) => write!(f, "Invalid document: {reason}"),
            Self::RevisionConflict { expected, actual } => {
                write!(
                    f,
                    "Revision conflict: expected {expected:?}, found {actual:?}"
                )
            }
            Self::UnsupportedSchema(version) => write!(f, "Unsupported schema version {version}"),
            Self::SchemaMismatch(reason) => write!(f, "Schema mismatch: {reason}"),
            Self::Backup(reason) => write!(f, "Pre-migration backup failed: {reason}"),
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// SQLite integers are signed; revisions are stored via CHECK(revision >= 0).
/// SQLite 整数为有符号；revision 由 CHECK 约束保证非负，读回时显式校验转换。
fn read_u64(row: &rusqlite::Row<'_>, idx: usize, column: &'static str) -> rusqlite::Result<u64> {
    let value: i64 = row.get(idx)?;
    u64::try_from(value)
        .map_err(|_| rusqlite::Error::InvalidColumnType(idx, column.to_owned(), Type::Integer))
}

pub struct Store {
    connection: Connection,
}

impl Store {
    /// Opens or initializes a file. Its parent directory must already exist.
    /// An older schema is snapshotted with SQLite's online backup API and the
    /// snapshot verified before the migration transaction runs (plan §5.3).
    /// 打开或初始化数据库文件；父目录必须已存在。旧 schema 先用 SQLite 在线
    /// 备份接口生成快照并校验，之后才执行迁移事务（计划 §5.3）。
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        // Check the schema before changing persistent journal settings.
        // / 改持久化 journal 设置前先检查 schema。
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let snapshot = snapshot_before_migration(&connection, path, version)?;
        migrate(&mut connection)?;
        if snapshot.is_some() {
            // The migration succeeded; drop snapshots left by earlier upgrades.
            // / 迁移已成功；修剪此前升级遗留的快照。
            prune_pre_migration_snapshots(path);
        }
        let journal: String =
            connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !journal.eq_ignore_ascii_case("wal") {
            return Err(StoreError::SchemaMismatch(format!(
                "WAL is required, got {journal}"
            )));
        }
        connection.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self { connection })
    }

    /// Copies this database through SQLite's online backup API (WAL-safe) to
    /// `path`. Used by project backups; the source may keep serving reads.
    /// / 经 SQLite 在线备份接口（WAL 一致）复制到 path；复制期间源库仍可读取。
    pub fn backup_to(&self, path: &Path) -> Result<()> {
        self.connection
            .backup(MAIN_DB, path, None::<fn(rusqlite::backup::Progress)>)?;
        Ok(())
    }

    /// Runs SQLite integrity and foreign-key checks. A backup/restore is only
    /// accepted after both pass. / 运行完整性与外键检查；备份/恢复必须两者通过。
    pub fn verify_integrity(&mut self) -> Result<()> {
        let integrity: String = self
            .connection
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        if !integrity.eq_ignore_ascii_case("ok") {
            return Err(StoreError::SchemaMismatch(format!(
                "integrity_check failed: {integrity}"
            )));
        }
        let violations: i64 = self.connection.query_row(
            "SELECT count(*) FROM pragma_foreign_key_check",
            [],
            |row| row.get(0),
        )?;
        if violations != 0 {
            return Err(StoreError::SchemaMismatch(format!(
                "foreign_key_check found {violations} violation(s)"
            )));
        }
        Ok(())
    }

    /// Test hook: flips SQLite `query_only` so writes fail like a read-only
    /// disk without touching the file or other connections. Used to exercise
    /// retryable save failures. `/ 测试钩子：开启 query_only 让写入像只读盘一样
    /// 失败，用于验证可重试的保存失败。
    #[doc(hidden)]
    pub fn set_query_only(&mut self, enabled: bool) -> Result<()> {
        self.connection.pragma_update(None, "query_only", enabled)?;
        Ok(())
    }

    /// Returns a consistent body + anchor snapshot, or `None` if absent.
    /// 返回正文与 anchors 的一致性快照；不存在则返回 None。
    pub fn load(&mut self, id: &str) -> Result<Option<PersistedDocument>> {
        let transaction = self.connection.transaction()?;
        let document = transaction
            .query_row(
                "SELECT revision, text FROM documents WHERE id = ?1",
                [id],
                |row| Ok((read_u64(row, 0, "revision")?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let Some((revision, text)) = document else {
            transaction.commit()?;
            return Ok(None);
        };
        let anchors = {
            let mut statement = transaction.prepare(
                "SELECT id, document_id, revision, start_byte, end_byte,
                        quote, prefix, suffix, state, purpose
                 FROM anchors WHERE document_id = ?1 ORDER BY start_byte, end_byte, id",
            )?;
            statement
                .query_map([id], |row| {
                    Ok(StoredAnchor {
                        id: row.get(0)?,
                        document_id: row.get(1)?,
                        revision: read_u64(row, 2, "anchor revision")?,
                        start_byte: read_u64(row, 3, "anchor start")? as usize,
                        end_byte: read_u64(row, 4, "anchor end")? as usize,
                        quote: row.get(5)?,
                        prefix: row.get(6)?,
                        suffix: row.get(7)?,
                        state: row.get(8)?,
                        purpose: row.get(9)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        let document = PersistedDocument {
            id: id.into(),
            revision,
            text,
            anchors,
        };
        validate(&document)?;
        transaction.commit()?;
        Ok(Some(document))
    }

    /// Atomically replaces the body and all anchors. Updates must strictly
    /// increase the persisted revision; `Missing` only permits a new ID.
    /// 原子替换正文和全部 anchors；更新版本必须递增，Missing 仅允许新 ID。
    pub fn save(&mut self, document: &PersistedDocument, expected: ExpectedRevision) -> Result<()> {
        validate(document)?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actual: Option<u64> = transaction
            .query_row(
                "SELECT revision FROM documents WHERE id = ?1",
                [&document.id],
                |row| read_u64(row, 0, "revision"),
            )
            .optional()?;
        let matches = match expected {
            ExpectedRevision::Missing => actual.is_none(),
            ExpectedRevision::Exact(revision) => actual == Some(revision),
        };
        if !matches || actual.is_some_and(|revision| document.revision <= revision) {
            return Err(StoreError::RevisionConflict { expected, actual });
        }
        match expected {
            ExpectedRevision::Missing => {
                transaction.execute(
                    "INSERT INTO documents (id, revision, text) VALUES (?1, ?2, ?3)",
                    params![document.id, document.revision as i64, document.text],
                )?;
            }
            ExpectedRevision::Exact(_) => {
                transaction.execute(
                    "UPDATE documents SET revision = ?2, text = ?3 WHERE id = ?1",
                    params![document.id, document.revision as i64, document.text],
                )?;
            }
        }
        transaction.execute("DELETE FROM anchors WHERE document_id = ?1", [&document.id])?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO anchors
                 (id, document_id, revision, start_byte, end_byte, quote, prefix, suffix, state, purpose)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for anchor in &document.anchors {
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
        transaction.commit()?;
        Ok(())
    }

    /// Creates the single project row; refuses when one already exists.
    /// 创建唯一的项目行；已存在时拒绝。
    pub fn create_project(&mut self, id: &str, title: &str) -> Result<()> {
        self.validate_label(id, "project ID")?;
        self.validate_label(title, "project title")?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<String> = transaction
            .query_row("SELECT id FROM projects LIMIT 1", [], |row| row.get(0))
            .optional()?;
        if existing.is_some() {
            return Err(StoreError::InvalidDocument(
                "this database already contains a project".into(),
            ));
        }
        let now = unix_now();
        transaction.execute(
            "INSERT INTO projects (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![id, title, now],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn project(&mut self) -> Result<Option<ProjectRow>> {
        let row = self
            .connection
            .query_row(
                "SELECT id, title, author, description, created_at, updated_at
                 FROM projects LIMIT 1",
                [],
                |row| {
                    Ok(ProjectRow {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        author: row.get(2)?,
                        description: row.get(3)?,
                        created_at: read_u64(row, 4, "created_at")?,
                        updated_at: read_u64(row, 5, "updated_at")?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn rename_project(&mut self, title: &str) -> Result<()> {
        self.validate_label(title, "project title")?;
        let updated = self.connection.execute(
            "UPDATE projects SET title = ?1, updated_at = ?2",
            params![title, unix_now()],
        )?;
        if updated == 0 {
            return Err(StoreError::InvalidDocument("no project exists".into()));
        }
        Ok(())
    }

    /// Updates project identity fields in one statement. / 单语句更新项目基本信息。
    pub fn update_project_info(
        &mut self,
        title: &str,
        author: &str,
        description: &str,
    ) -> Result<()> {
        self.validate_label(title, "project title")?;
        let updated = self.connection.execute(
            "UPDATE projects SET title = ?1, author = ?2, description = ?3, updated_at = ?4",
            params![title, author, description, unix_now()],
        )?;
        if updated == 0 {
            return Err(StoreError::InvalidDocument("no project exists".into()));
        }
        Ok(())
    }

    /// Reads one session-state value (migration 0003 `app_state`). Missing
    /// keys are `None`, never errors, so a pre-0003 project resumes cleanly.
    /// / 读取一条会话状态（迁移 0003 的 app_state）。键缺失返回 None 而非错误，
    /// 迁移前的项目同样能干净恢复。
    pub fn get_state(&mut self, key: &str) -> Result<Option<String>> {
        let value = self
            .connection
            .query_row(
                "SELECT value FROM app_state WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Writes one session-state value, replacing any previous content. Values
    /// are UI-resume hints, never document content (plan §5.1).
    /// / 写入一条会话状态，覆盖旧值。值仅为恢复提示，绝非正文内容（计划 §5.1）。
    pub fn set_state(&mut self, key: &str, value: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO app_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Atomically creates the chapter and its empty body document.
    /// 单事务创建章节与空正文文档；document_id 全库唯一。
    pub fn create_chapter(&mut self, id: &str, title: &str, document_id: &str) -> Result<()> {
        self.create_chapter_in_group(id, title, document_id, None)
    }

    /// Creates a chapter inside a volume (or ungrouped when `group_id` is
    /// `None`). The document ID remains globally unique. / 在卷内创建章节
    /// （`group_id` 为空即未分卷）；文档 ID 仍全局唯一。
    pub fn create_chapter_in_group(
        &mut self,
        id: &str,
        title: &str,
        document_id: &str,
        group_id: Option<&str>,
    ) -> Result<()> {
        self.validate_label(id, "chapter ID")?;
        self.validate_label(title, "chapter title")?;
        self.validate_label(document_id, "document ID")?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(group_id) = group_id {
            let exists: Option<String> = transaction
                .query_row(
                    "SELECT id FROM chapter_groups WHERE id = ?1",
                    [group_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(StoreError::InvalidDocument(format!(
                    "unknown chapter group {group_id}"
                )));
            }
        }
        let taken: Option<String> = transaction
            .query_row(
                "SELECT id FROM chapters WHERE document_id = ?1",
                [document_id],
                |row| row.get(0),
            )
            .optional()?;
        if taken.is_some() {
            return Err(StoreError::InvalidDocument(format!(
                "document {document_id} already belongs to a chapter"
            )));
        }
        let next: i64 = transaction.query_row(
            "SELECT coalesce(max(sort_order) + 1, 0) FROM chapters",
            [],
            |row| row.get(0),
        )?;
        let now = unix_now();
        transaction.execute(
            "INSERT INTO documents (id, revision, text) VALUES (?1, 0, '')",
            [document_id],
        )?;
        transaction.execute(
            "INSERT INTO chapters (id, title, document_id, group_id, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, title, document_id, group_id, next, now],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn rename_chapter(&mut self, id: &str, title: &str) -> Result<()> {
        self.validate_label(title, "chapter title")?;
        let updated = self.connection.execute(
            "UPDATE chapters SET title = ?2 WHERE id = ?1",
            params![id, title],
        )?;
        if updated == 0 {
            return Err(StoreError::InvalidDocument(format!("unknown chapter {id}")));
        }
        Ok(())
    }

    /// Returns every chapter including trash; callers filter by `deleted_at`.
    /// 返回含回收站在内的全部章节，由调用方按 deleted_at 过滤。
    pub fn chapters(&mut self) -> Result<Vec<ChapterRow>> {
        let mut statement = self.connection.prepare(
            "SELECT c.id, c.title, c.document_id, c.group_id, c.sort_order,
                    c.created_at, c.deleted_at
             FROM chapters c
             LEFT JOIN chapter_groups g ON g.id = c.group_id
             ORDER BY CASE WHEN c.group_id IS NULL THEN 1 ELSE 0 END,
                      g.sort_order, c.sort_order, c.id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok(ChapterRow {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    document_id: row.get(2)?,
                    group_id: row.get(3)?,
                    sort_order: read_u64(row, 4, "sort_order")?,
                    created_at: read_u64(row, 5, "created_at")?,
                    deleted_at: row
                        .get::<_, Option<i64>>(6)?
                        .map(|v| {
                            u64::try_from(v).map_err(|_| {
                                rusqlite::Error::InvalidColumnType(
                                    6,
                                    "deleted_at".to_owned(),
                                    Type::Integer,
                                )
                            })
                        })
                        .transpose()?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Volumes in display order. / 按显示顺序返回卷。
    pub fn chapter_groups(&mut self) -> Result<Vec<ChapterGroupRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, title, parent_id, sort_order, created_at FROM chapter_groups
             ORDER BY sort_order, id",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok(ChapterGroupRow {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    parent_id: row.get(2)?,
                    sort_order: read_u64(row, 3, "group sort_order")?,
                    created_at: read_u64(row, 4, "group created_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Creates a volume at the end of the outline. / 在大纲末尾创建卷。
    pub fn create_chapter_group(&mut self, id: &str, title: &str) -> Result<()> {
        self.create_chapter_group_in_parent(id, title, None)
    }

    /// Creates a folder-like group under `parent_id` (or at the root).
    /// / 在 `parent_id` 下创建文件夹式分组（或根级）。
    pub fn create_chapter_group_in_parent(
        &mut self,
        id: &str,
        title: &str,
        parent_id: Option<&str>,
    ) -> Result<()> {
        self.validate_label(id, "chapter group ID")?;
        self.validate_label(title, "chapter group title")?;
        if let Some(parent_id) = parent_id {
            let exists: Option<String> = self
                .connection
                .query_row(
                    "SELECT id FROM chapter_groups WHERE id = ?1",
                    [parent_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(StoreError::InvalidDocument(format!(
                    "unknown parent chapter group {parent_id}"
                )));
            }
        }
        let next: i64 = self.connection.query_row(
            "SELECT coalesce(max(sort_order) + 1, 0) FROM chapter_groups
             WHERE (parent_id IS NULL AND ?1 IS NULL) OR parent_id = ?1",
            [parent_id],
            |row| row.get(0),
        )?;
        self.connection.execute(
            "INSERT INTO chapter_groups (id, title, parent_id, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, title, parent_id, next, unix_now()],
        )?;
        Ok(())
    }

    /// Renames a volume. / 重命名卷。
    pub fn rename_chapter_group(&mut self, id: &str, title: &str) -> Result<()> {
        self.validate_label(title, "chapter group title")?;
        let updated = self.connection.execute(
            "UPDATE chapter_groups SET title = ?2 WHERE id = ?1",
            params![id, title],
        )?;
        if updated == 0 {
            return Err(StoreError::InvalidDocument(format!(
                "unknown chapter group {id}"
            )));
        }
        Ok(())
    }

    /// Deletes a group, promoting its chapters and child groups to its parent.
    /// Nothing is deleted except the group row itself. / 删除分组，把章节与子分组
    /// 提升到父级；除分组行本身外不删除任何内容。
    pub fn delete_chapter_group(&mut self, id: &str) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let parent: Option<String> = transaction
            .query_row(
                "SELECT parent_id FROM chapter_groups WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if transaction
            .query_row("SELECT id FROM chapter_groups WHERE id = ?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .is_none()
        {
            return Err(StoreError::InvalidDocument(format!(
                "unknown chapter group {id}"
            )));
        }
        transaction.execute(
            "UPDATE chapters SET group_id = ?2 WHERE group_id = ?1",
            params![id, parent],
        )?;
        transaction.execute(
            "UPDATE chapter_groups SET parent_id = ?2 WHERE parent_id = ?1",
            params![id, parent],
        )?;
        transaction.execute("DELETE FROM chapter_groups WHERE id = ?1", [id])?;
        transaction.commit()?;
        Ok(())
    }

    /// Rewrites the root-level group ordering from a full permutation.
    /// / 以完整排列重写根级分组顺序。
    pub fn reorder_chapter_groups(&mut self, ordered_ids: &[&str]) -> Result<()> {
        self.reorder_chapter_group_siblings(None, ordered_ids)
    }

    /// Reorders sibling groups under one parent (or the root when `None`).
    /// / 重排同一父级下的分组（`None` 为根级）。
    pub fn reorder_chapter_group_siblings(
        &mut self,
        parent_id: Option<&str>,
        ordered_ids: &[&str],
    ) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut existing: Vec<String> = {
            let mut statement = transaction.prepare(
                "SELECT id FROM chapter_groups
                 WHERE (parent_id IS NULL AND ?1 IS NULL) OR parent_id = ?1",
            )?;
            statement
                .query_map([parent_id], |row| row.get(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        existing.sort();
        let mut requested: Vec<&str> = ordered_ids.to_vec();
        requested.sort_unstable();
        if requested.len() != existing.len()
            || requested
                .iter()
                .zip(existing.iter())
                .any(|(got, want)| (*got) != want.as_str())
        {
            return Err(StoreError::InvalidDocument(
                "reorder must list exactly the sibling chapter group IDs".into(),
            ));
        }
        let mut statement =
            transaction.prepare("UPDATE chapter_groups SET sort_order = ?2 WHERE id = ?1")?;
        for (position, id) in ordered_ids.iter().enumerate() {
            statement.execute(params![id, position as i64])?;
        }
        drop(statement);
        transaction.commit()?;
        Ok(())
    }

    /// Moves a group under a new parent (or the root), rejecting cycles and
    /// appending it to the new siblings. / 把分组移到新父级（或根级），拒绝成环
    /// 并追加到新同级末尾。
    pub fn move_chapter_group(&mut self, group_id: &str, new_parent: Option<&str>) -> Result<()> {
        if Some(group_id) == new_parent {
            return Err(StoreError::InvalidDocument(
                "a chapter group cannot contain itself".into(),
            ));
        }
        let mut cursor = new_parent.map(str::to_owned);
        while let Some(parent) = cursor {
            if parent == group_id {
                return Err(StoreError::InvalidDocument(
                    "a chapter group cannot move under its descendant".into(),
                ));
            }
            cursor = self
                .connection
                .query_row(
                    "SELECT parent_id FROM chapter_groups WHERE id = ?1",
                    [&parent],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
        }
        let next: i64 = self.connection.query_row(
            "SELECT coalesce(max(sort_order) + 1, 0) FROM chapter_groups
             WHERE (parent_id IS NULL AND ?1 IS NULL) OR parent_id = ?1",
            [new_parent],
            |row| row.get(0),
        )?;
        let updated = self.connection.execute(
            "UPDATE chapter_groups SET parent_id = ?2, sort_order = ?3 WHERE id = ?1",
            params![group_id, new_parent, next],
        )?;
        if updated == 0 {
            return Err(StoreError::InvalidDocument(format!(
                "unknown chapter group {group_id}"
            )));
        }
        Ok(())
    }

    /// Assigns a chapter to a volume (or none). / 把章节归入卷（或未分卷）。
    pub fn set_chapter_group(&mut self, chapter_id: &str, group_id: Option<&str>) -> Result<bool> {
        if let Some(group_id) = group_id {
            let exists: Option<String> = self
                .connection
                .query_row(
                    "SELECT id FROM chapter_groups WHERE id = ?1",
                    [group_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(StoreError::InvalidDocument(format!(
                    "unknown chapter group {group_id}"
                )));
            }
        }
        let updated = self.connection.execute(
            "UPDATE chapters SET group_id = ?2 WHERE id = ?1",
            params![chapter_id, group_id],
        )?;
        Ok(updated > 0)
    }

    /// Reorders the active chapters of one volume (or all ungrouped chapters).
    /// Sort orders are local to the volume, so other volumes stay untouched.
    /// / 重排一个卷的活动章节（或全部未分卷章节）。排序仅在卷内生效，
    /// 不影响其他卷。
    pub fn reorder_group_chapters(
        &mut self,
        group_id: Option<&str>,
        ordered_ids: &[&str],
    ) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut siblings: Vec<String> = {
            let mut statement = transaction.prepare(
                "SELECT id FROM chapters
                 WHERE deleted_at IS NULL
                   AND ((group_id IS NULL AND ?1 IS NULL) OR group_id = ?1)",
            )?;
            statement
                .query_map([group_id], |row| row.get(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        siblings.sort();
        let mut requested: Vec<&str> = ordered_ids.to_vec();
        requested.sort_unstable();
        if requested.len() != siblings.len()
            || requested
                .iter()
                .zip(siblings.iter())
                .any(|(got, want)| (*got) != want.as_str())
        {
            return Err(StoreError::InvalidDocument(
                "reorder must list exactly the volume's active chapters".into(),
            ));
        }
        let mut statement =
            transaction.prepare("UPDATE chapters SET sort_order = ?2 WHERE id = ?1")?;
        for (position, id) in ordered_ids.iter().enumerate() {
            statement.execute(params![id, position as i64])?;
        }
        drop(statement);
        transaction.commit()?;
        Ok(())
    }

    pub fn soft_delete_chapter(&mut self, id: &str) -> Result<()> {
        let updated = self.connection.execute(
            "UPDATE chapters SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, unix_now()],
        )?;
        if updated == 0 {
            return Err(StoreError::InvalidDocument(format!(
                "chapter {id} is unknown or already deleted"
            )));
        }
        Ok(())
    }

    /// Restores a trashed chapter at the end of the active ordering.
    /// 恢复章节并排到当前活动章节末尾；不与其余章节争夺原位置。
    pub fn restore_chapter(&mut self, id: &str) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: Option<Option<i64>> = transaction
            .query_row(
                "SELECT deleted_at FROM chapters WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        match exists {
            None => {
                return Err(StoreError::InvalidDocument(format!("unknown chapter {id}")));
            }
            Some(None) => {
                return Err(StoreError::InvalidDocument(format!(
                    "chapter {id} is not in the trash"
                )));
            }
            Some(Some(_)) => {}
        }
        let next: i64 = transaction.query_row(
            "SELECT coalesce(max(sort_order) + 1, 0) FROM chapters WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        transaction.execute(
            "UPDATE chapters SET deleted_at = NULL, sort_order = ?2 WHERE id = ?1",
            params![id, next],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Rewrites `sort_order` for every active chapter inside one transaction.
    /// The slice must be exactly the permutation of all active chapter IDs.
    /// 单事务重写活动章节排序；入参必须是全部活动章节 ID 的完整排列。
    pub fn reorder_chapters(&mut self, ordered_ids: &[&str]) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut active: Vec<String> = {
            let mut statement =
                transaction.prepare("SELECT id FROM chapters WHERE deleted_at IS NULL")?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        active.sort();
        let mut requested: Vec<&str> = ordered_ids.to_vec();
        requested.sort_unstable();
        if requested.len() != active.len() || requested.iter().any(|id| id.is_empty()) {
            return Err(StoreError::InvalidDocument(
                "reorder must list exactly all active chapter IDs".into(),
            ));
        }
        if requested
            .iter()
            .zip(active.iter())
            .any(|(got, want)| (*got) != want.as_str())
        {
            return Err(StoreError::InvalidDocument(
                "reorder list does not match the active chapters".into(),
            ));
        }
        {
            let mut statement =
                transaction.prepare("UPDATE chapters SET sort_order = ?2 WHERE id = ?1")?;
            for (position, id) in ordered_ids.iter().enumerate() {
                statement.execute(params![id, position as i64])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Counts the anchor rows belonging to one document; `0` when the document
    /// has no anchors (or does not exist). The UI calls this before offering a
    /// permanent delete so the dialog can state what will be lost.
    /// 统计单个文档的批注锚点数量；无锚点（或文档不存在）为 0。
    /// UI 在提供永久删除前调用，供确认对话框说明影响范围。
    pub fn count_anchors(&mut self, document_id: &str) -> Result<u64> {
        let anchors: i64 = self.connection.query_row(
            "SELECT count(*) FROM anchors WHERE document_id = ?1",
            [document_id],
            |row| row.get(0),
        )?;
        Ok(anchors as u64)
    }

    /// Permanently removes a trashed chapter with its document and anchors.
    /// Returns the deleted anchor count for UI confirmation.
    /// 永久删除回收站章节及其文档与批注锚点；返回删除的锚点数量供确认。
    pub fn delete_chapter_permanently(&mut self, id: &str) -> Result<u64> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let document_id: Option<String> = transaction
            .query_row(
                "SELECT document_id FROM chapters WHERE id = ?1 AND deleted_at IS NOT NULL",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(document_id) = document_id else {
            return Err(StoreError::InvalidDocument(format!(
                "chapter {id} is unknown or not in the trash"
            )));
        };
        let anchors: i64 = transaction.query_row(
            "SELECT count(*) FROM anchors WHERE document_id = ?1",
            [&document_id],
            |row| row.get(0),
        )?;
        // anchors rows cascade with their document. / anchors 随文档级联删除。
        transaction.execute("DELETE FROM chapters WHERE id = ?1", [id])?;
        transaction.execute("DELETE FROM documents WHERE id = ?1", [&document_id])?;
        transaction.commit()?;
        Ok(anchors as u64)
    }

    fn validate_label(&self, value: &str, what: &str) -> Result<()> {
        if value.is_empty() || value.contains('\0') {
            return Err(StoreError::InvalidDocument(format!(
                "{what} must be nonempty and contain no NUL"
            )));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Annotations
    // -----------------------------------------------------------------------

    /// All annotations of one document, oldest first.
    /// / 某文档的全部批注，按创建时间从旧到新。
    pub fn annotations(&mut self, document_id: &str) -> Result<Vec<AnnotationRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, document_id, anchor_id, body, color, resolved_at, created_at, updated_at
             FROM annotations WHERE document_id = ?1 ORDER BY created_at, id",
        )?;
        let rows = statement
            .query_map([document_id], |row| {
                Ok(AnnotationRow {
                    id: row.get(0)?,
                    document_id: row.get(1)?,
                    anchor_id: row.get(2)?,
                    body: row.get(3)?,
                    color: row.get(4)?,
                    resolved_at: row.get::<_, Option<i64>>(5)?.map(|value| value as u64),
                    created_at: read_u64(row, 6, "annotation created_at")?,
                    updated_at: read_u64(row, 7, "annotation updated_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Updates an annotation's text. Returns whether the row existed.
    /// / 更新批注正文；返回该行是否存在。
    pub fn update_annotation_body(&mut self, id: &str, body: &str, now: u64) -> Result<bool> {
        let changed = self.connection.execute(
            "UPDATE annotations SET body = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, body, now as i64],
        )?;
        Ok(changed == 1)
    }

    /// Updates an annotation's palette key. / 更新批注色板键。
    pub fn update_annotation_color(&mut self, id: &str, color: &str, now: u64) -> Result<bool> {
        if !matches!(color, "yellow" | "green" | "blue" | "pink") {
            return Err(StoreError::InvalidDocument(format!(
                "unknown annotation color {color}"
            )));
        }
        let changed = self.connection.execute(
            "UPDATE annotations SET color = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, color, now as i64],
        )?;
        Ok(changed == 1)
    }

    /// Resolves or reopens an annotation. Returns whether the row existed.
    /// / 解决或重新打开批注；返回该行是否存在。
    pub fn set_annotation_resolved(&mut self, id: &str, resolved: bool, now: u64) -> Result<bool> {
        let resolved_at = if resolved { Some(now as i64) } else { None };
        let changed = self.connection.execute(
            "UPDATE annotations SET resolved_at = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, resolved_at, now as i64],
        )?;
        Ok(changed == 1)
    }

    /// Deletes one annotation (content only; the caller decides whether the
    /// anchor is also removed from the document). Returns whether it existed.
    /// / 删除一条批注（仅内容；锚点是否移除由调用方决定）；返回是否存在。
    pub fn delete_annotation(&mut self, id: &str) -> Result<bool> {
        let changed = self
            .connection
            .execute("DELETE FROM annotations WHERE id = ?1", [id])?;
        Ok(changed == 1)
    }

    /// Atomically rewrites the anchor rows plus annotation upserts/deletes at
    /// `expected_revision`, without changing the document text or revision.
    /// Annotation creation is an anchor+metadata transaction, not a text edit;
    /// one transaction keeps a new annotation from pointing at a missing
    /// anchor if the process stops. `/ 在 expected_revision 上原子重写锚点行并
    /// 应用批注新增/删除，不改变正文或版本。创建批注是锚点+元数据事务而非正文
    /// 编辑；单事务避免进程中断后批注指向不存在的锚点。
    pub fn save_annotation_bundle(
        &mut self,
        document_id: &str,
        expected_revision: u64,
        anchors: &[StoredAnchor],
        upserts: &[AnnotationRow],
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
                expected: ExpectedRevision::Exact(expected_revision),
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
        for annotation in upserts {
            if annotation.document_id != document_id {
                return Err(StoreError::InvalidDocument(
                    "annotation must belong to the bundle document".into(),
                ));
            }
            if !matches!(
                annotation.color.as_str(),
                "yellow" | "green" | "blue" | "pink"
            ) {
                return Err(StoreError::InvalidDocument(format!(
                    "unknown annotation color {}",
                    annotation.color
                )));
            }
            transaction.execute(
                "INSERT INTO annotations
                 (id, document_id, anchor_id, body, color, resolved_at, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                     document_id = excluded.document_id,
                     anchor_id = excluded.anchor_id,
                     body = excluded.body,
                     color = excluded.color,
                     resolved_at = excluded.resolved_at,
                     updated_at = excluded.updated_at",
                params![
                    annotation.id,
                    annotation.document_id,
                    annotation.anchor_id,
                    annotation.body,
                    annotation.color,
                    annotation.resolved_at.map(|value| value as i64),
                    annotation.created_at as i64,
                    annotation.updated_at as i64,
                ],
            )?;
        }
        for id in deleted {
            transaction.execute(
                "DELETE FROM annotations WHERE id = ?1 AND document_id = ?2",
                params![id, document_id],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Finite document history
    // -----------------------------------------------------------------------

    /// Inserts a checkpoint. A duplicate `(document_id, revision)` keeps the
    /// existing row (the first snapshot of a revision wins).
    /// / 插入历史检查点；同一 (document_id, revision) 保留已有行（首次快照胜出）。
    pub fn insert_document_version(&mut self, version: &DocumentVersionRow) -> Result<()> {
        self.connection.execute(
            "INSERT OR IGNORE INTO document_versions
             (id, document_id, revision, text, anchors_json, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                version.id,
                version.document_id,
                version.revision as i64,
                version.text,
                version.anchors_json,
                version.reason,
                version.created_at as i64,
            ],
        )?;
        Ok(())
    }

    /// Newest checkpoints of one document, up to `limit`.
    /// / 某文档最新的检查点，最多 limit 个。
    pub fn document_versions(
        &mut self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<DocumentVersionRow>> {
        let mut statement = self.connection.prepare(
            "SELECT id, document_id, revision, text, anchors_json, reason, created_at
             FROM document_versions WHERE document_id = ?1
             ORDER BY created_at DESC, revision DESC LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![document_id, limit as i64], |row| {
                Ok(DocumentVersionRow {
                    id: row.get(0)?,
                    document_id: row.get(1)?,
                    revision: read_u64(row, 2, "version revision")?,
                    text: row.get(3)?,
                    anchors_json: row.get(4)?,
                    reason: row.get(5)?,
                    created_at: read_u64(row, 6, "version created_at")?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// One checkpoint by id. / 按 ID 读取一个检查点。
    pub fn document_version(&mut self, id: &str) -> Result<Option<DocumentVersionRow>> {
        let version = self
            .connection
            .query_row(
                "SELECT id, document_id, revision, text, anchors_json, reason, created_at
                 FROM document_versions WHERE id = ?1",
                [id],
                |row| {
                    Ok(DocumentVersionRow {
                        id: row.get(0)?,
                        document_id: row.get(1)?,
                        revision: read_u64(row, 2, "version revision")?,
                        text: row.get(3)?,
                        anchors_json: row.get(4)?,
                        reason: row.get(5)?,
                        created_at: read_u64(row, 6, "version created_at")?,
                    })
                },
            )
            .optional()?;
        Ok(version)
    }

    /// Keeps the newest `keep` checkpoints of a document and deletes the rest.
    /// Returns the number of removed rows. / 保留最新 keep 个检查点并删除其余，
    /// 返回删除行数。
    pub fn prune_document_versions(&mut self, document_id: &str, keep: usize) -> Result<usize> {
        let removed = self.connection.execute(
            "DELETE FROM document_versions
             WHERE document_id = ?1 AND id NOT IN (
                 SELECT id FROM document_versions WHERE document_id = ?1
                 ORDER BY created_at DESC, revision DESC LIMIT ?2
             )",
            params![document_id, keep as i64],
        )?;
        Ok(removed)
    }

    /// Deletes one checkpoint. Returns whether a row was removed.
    /// / 删除一个检查点，返回是否确实删除。
    pub fn delete_document_version(&mut self, id: &str) -> Result<bool> {
        let removed = self
            .connection
            .execute("DELETE FROM document_versions WHERE id = ?1", [id])?;
        Ok(removed > 0)
    }

    /// Deletes several checkpoints in one transaction. Unknown ids are ignored,
    /// so a stale manager list cannot fail the whole batch.
    /// / 单事务删除多个检查点；未知 ID 忽略，过期的管理列表不会使整批失败。
    pub fn delete_document_versions(&mut self, ids: &[String]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let transaction = self.connection.transaction()?;
        let mut removed = 0;
        {
            let mut statement =
                transaction.prepare("DELETE FROM document_versions WHERE id = ?1")?;
            for id in ids {
                removed += statement.execute([id])?;
            }
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Deletes every checkpoint of one document. Used by the history manager's
    /// explicit clear action. / 删除某文档全部检查点，供历史管理的显式清空使用。
    pub fn delete_all_document_versions(&mut self, document_id: &str) -> Result<usize> {
        let removed = self.connection.execute(
            "DELETE FROM document_versions WHERE document_id = ?1",
            [document_id],
        )?;
        Ok(removed)
    }
}

/// UTC Unix seconds. / 统一 UTC Unix 秒。
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn validate(document: &PersistedDocument) -> Result<()> {
    validate_anchors(
        &document.id,
        document.revision,
        &document.text,
        &document.anchors,
    )
}

/// The anchor gate shared by `save()`, `load()` and the bundle writers:
/// identity, ordered / in-bounds / UTF-8 aligned ranges, enum spellings and
/// the Attached quote invariant. / save()、load() 与包写入共享的锚点闸：身份、
/// 范围有序/在界/UTF-8 对齐、枚举拼写与 Attached 引文不变式。
fn validate_anchors(
    document_id: &str,
    revision: u64,
    text: &str,
    anchors: &[StoredAnchor],
) -> Result<()> {
    let invalid = |reason: &str| StoreError::InvalidDocument(reason.into());
    if document_id.is_empty() || document_id.contains('\0') {
        return Err(invalid("document ID must be nonempty and contain no NUL"));
    }
    if revision > i64::MAX as u64 {
        return Err(invalid("revision exceeds SQLite INTEGER range"));
    }
    let mut ids = HashSet::new();
    for anchor in anchors {
        if anchor.id.is_empty() || anchor.id.contains('\0') || !ids.insert(&anchor.id) {
            return Err(invalid(
                "anchor IDs must be nonempty, unique within a document, and contain no NUL",
            ));
        }
        if anchor.document_id != document_id || anchor.revision != revision {
            return Err(invalid(
                "anchor document ID and revision must match the document",
            ));
        }
        if anchor.start_byte > i64::MAX as usize || anchor.end_byte > i64::MAX as usize {
            return Err(invalid("anchor offsets exceed SQLite INTEGER range"));
        }
        let Some(quote) = text.get(anchor.start_byte..anchor.end_byte) else {
            return Err(invalid(
                "anchor range must be ordered, in bounds, and on UTF-8 boundaries",
            ));
        };
        // Enum columns stay case-insensitive so the Phase 0 spike's lowercase
        // rows ("attached"/"comment") keep loading; canonical PascalCase is
        // written back on the next save (migration-on-write, no row lost).
        // The empty / zero-width invariant belongs to `lorea_core`, not the
        // persistence gate, so a structurally corrupt row still surfaces as a
        // load-time restore failure rather than a rejected read.
        // / 枚举匹配大小写不敏感，兼容 spike 小写历史行；空/零宽不变式由 core 负责，
        // 结构损坏的行因此在载入恢复时失败，而非拒绝读取。
        let status = anchor.state.as_str();
        let is_attached = status.eq_ignore_ascii_case("Attached");
        if !(is_attached
            || status.eq_ignore_ascii_case("Detached")
            || status.eq_ignore_ascii_case("Modified")
            || status.eq_ignore_ascii_case("NeedsReview"))
        {
            return Err(invalid("unknown anchor status"));
        }
        let purpose = anchor.purpose.as_str();
        if !(purpose.eq_ignore_ascii_case("Annotation")
            || purpose.eq_ignore_ascii_case("ExcerptSource")
            || purpose.eq_ignore_ascii_case("EntityName")
            || purpose.eq_ignore_ascii_case("ParagraphAssociation")
            // Legacy spike alias for the only purpose that had a UI.
            || purpose.eq_ignore_ascii_case("comment"))
        {
            return Err(invalid("unknown anchor purpose"));
        }
        if is_attached && quote != anchor.quote {
            return Err(invalid("attached anchor quote must match its byte range"));
        }
    }
    Ok(())
}

// Stable FNV-1a over exact migration bytes; drift detection, not authentication.
// 对 migration 原始字节计算 FNV-1a；用于变更检测，不提供安全认证。
fn migration_checksum(sql: &str) -> String {
    let hash = sql.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("fnv1a64:{hash:016x}")
}

/// Latest known schema version. / 最新已知 schema 版本。
fn latest_version() -> i64 {
    MIGRATIONS
        .last()
        .map(|(version, _)| *version)
        .expect("migration list is nonempty")
}

/// Pre-migration snapshots kept beside a database after a successful
/// migration; older ones from earlier upgrade opens are pruned.
/// / 迁移成功后库旁保留的 pre-migration 快照数量；更早升级遗留的旧副本被修剪。
const PRE_MIGRATION_SNAPSHOTS_KEPT: usize = 3;

/// Copies a recoverable snapshot next to `path` before an older database is
/// migrated. A fresh/unversioned database has nothing to preserve; an
/// up-to-date or newer database needs no snapshot. The copy uses the SQLite
/// online backup API (WAL-consistent), then reopens it and runs
/// `integrity_check`; only a verified snapshot lets the migration proceed.
/// / 旧数据库迁移前在 path 旁生成可恢复快照。全新/未版本化库无需保存；已最新
/// 或更新的库不迁移。副本经 SQLite 在线备份（含 WAL 一致状态）后重开并做
/// integrity_check；只有校验通过的快照才允许继续迁移。
fn snapshot_before_migration(
    connection: &Connection,
    path: &Path,
    version: i64,
) -> Result<Option<PathBuf>> {
    let latest = latest_version();
    if version <= 0 || version >= latest {
        return Ok(None);
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut candidate = path.as_os_str().to_os_string();
    candidate.push(format!(".pre-migration-v{version}-{stamp}.sqlite3"));
    let mut snapshot = PathBuf::from(candidate);
    let mut suffix = 0_u32;
    while snapshot.exists() {
        suffix += 1;
        let mut candidate = path.as_os_str().to_os_string();
        candidate.push(format!(
            ".pre-migration-v{version}-{stamp}-{suffix}.sqlite3"
        ));
        snapshot = PathBuf::from(candidate);
    }
    connection.backup(MAIN_DB, &snapshot, None::<fn(rusqlite::backup::Progress)>)?;
    let verified = Connection::open(&snapshot)
        .and_then(|copy| {
            copy.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        })
        .map(|result| result.eq_ignore_ascii_case("ok"))
        .unwrap_or(false);
    if !verified {
        // Never leave a corrupt snapshot that could be mistaken for a valid
        // fallback, and never migrate without one.
        // / 绝不留下可能被误当作有效回退的损坏快照，也绝不在没有快照时迁移。
        let _ = std::fs::remove_file(&snapshot);
        return Err(StoreError::Backup(format!(
            "snapshot {} failed verification",
            snapshot.display()
        )));
    }
    Ok(Some(snapshot))
}

/// After a successful migration keeps only the newest
/// `PRE_MIGRATION_SNAPSHOTS_KEPT` snapshots beside `path`. Pruning is
/// best-effort: removal failures and unparseable names are left in place.
/// / 迁移成功后仅保留 path 旁最近 PRE_MIGRATION_SNAPSHOTS_KEPT 份
/// pre-migration 快照。修剪尽力而为：删除失败与名称无法解析的文件一律不动。
fn prune_pre_migration_snapshots(path: &Path) {
    // Snapshots share the database's file name:
    // `<db>.pre-migration-v<n>-<stamp>[-<suffix>].sqlite3`.
    // / 快照与库文件同名：<db>.pre-migration-v<n>-<stamp>[-<suffix>].sqlite3。
    let prefix = match path.file_name().and_then(|name| name.to_str()) {
        Some(name) => format!("{name}.pre-migration-v"),
        None => return,
    };
    let Some(parent) = path.parent() else {
        return;
    };
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut snapshots: Vec<(u64, u64, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some(rest) = rest.strip_suffix(".sqlite3") else {
            continue;
        };
        // `<version>-<stamp>[-<suffix>]`, all numeric; anything else stays.
        // / `<version>-<stamp>[-<suffix>]`，全为数字；其余文件不动。
        let Some(numbers) = rest
            .split('-')
            .map(|part| part.parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        match numbers.as_slice() {
            [version, stamp] => snapshots.push((*stamp, 0, *version, entry.path())),
            [version, stamp, suffix] => snapshots.push((*stamp, *suffix, *version, entry.path())),
            _ => {}
        }
    }
    // Creation stamps are monotonic across opens; the suffix breaks
    // same-second collisions, the version orders what is left.
    // / 创建时间戳随每次打开单调递增；suffix 区分同一秒内的碰撞，version 兜底。
    snapshots.sort_unstable_by_key(|(stamp, suffix, version, _)| (*stamp, *suffix, *version));
    let excess = snapshots.len().saturating_sub(PRE_MIGRATION_SNAPSHOTS_KEPT);
    for (_, _, _, snapshot) in snapshots.drain(..excess) {
        let _ = std::fs::remove_file(snapshot);
    }
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let latest = latest_version();
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    // SQLite integers are signed; a corrupted header can carry a negative
    // user_version, which must be rejected before the slice indexing below.
    // / SQLite 整数为有符号；被外部写坏的库头可能带负 user_version，
    // 必须在下方切片索引前拒绝。
    if !(0..=latest).contains(&version) {
        return Err(StoreError::UnsupportedSchema(version));
    }
    // An empty database must start from version 0 with no recorded history.
    // 空库必须从版本 0 且无迁移历史开始；未版本化却含对象的库一律拒绝。
    if version == 0 {
        let tables: i64 = transaction.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )?;
        if tables != 0 {
            return Err(StoreError::SchemaMismatch(
                "refusing an unversioned, nonempty database".into(),
            ));
        }
    } else {
        // Every applied migration must match its recorded checksum in order.
        // 已应用的迁移必须逐条与记录的 checksum 一致。
        let recorded: Vec<(i64, String)> = {
            let mut statement = transaction.prepare(
                "SELECT version, checksum FROM lorea_schema_migrations ORDER BY version",
            )?;
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        let expected: Vec<(i64, String)> = MIGRATIONS[..version as usize]
            .iter()
            .map(|(v, sql)| (*v, migration_checksum(sql)))
            .collect();
        if recorded != expected {
            return Err(StoreError::SchemaMismatch(
                "migration history or checksum differs".into(),
            ));
        }
    }
    for (target, sql) in MIGRATIONS.iter().skip(version as usize) {
        transaction.execute_batch(sql)?;
        transaction.execute(
            "INSERT INTO lorea_schema_migrations (version, checksum) VALUES (?1, ?2)",
            params![target, migration_checksum(sql)],
        )?;
        transaction.pragma_update(None, "user_version", target)?;
    }
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests;
