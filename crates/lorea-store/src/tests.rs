use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        // create_dir is exclusive; retries also tolerate leftovers from an earlier process.
        // create_dir 独占创建；重试兼容先前进程留下的目录。
        loop {
            let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("lorea-store-{}-{sequence}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test directory: {error}"),
            }
        }
    }

    fn database(&self) -> PathBuf {
        self.0.join("spike.sqlite")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn document(revision: u64) -> PersistedDocument {
    PersistedDocument {
        id: "document-1".into(),
        revision,
        text: "A你好🎵Z".into(),
        anchors: vec![StoredAnchor {
            id: "anchor-1".into(),
            document_id: "document-1".into(),
            revision,
            start_byte: 1,
            end_byte: 11,
            quote: "你好🎵".into(),
            prefix: "A".into(),
            suffix: "Z".into(),
            state: "Attached".into(),
            purpose: "Annotation".into(),
        }],
    }
}

#[test]
fn unicode_round_trip_reopen_and_replace_anchors() {
    let directory = TestDirectory::new();
    let original = document(0);
    {
        let mut store = Store::open(directory.database()).unwrap();
        assert_eq!(store.load("absent").unwrap(), None);
        store.save(&original, ExpectedRevision::Missing).unwrap();
        assert_eq!(store.load(&original.id).unwrap(), Some(original.clone()));
        let journal: String = store
            .connection
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        let synchronous: i64 = store
            .connection
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .unwrap();
        let foreign_keys: bool = store
            .connection
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .unwrap();
        let timeout: i64 = store
            .connection
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .unwrap();
        assert_eq!(journal, "wal");
        assert_eq!(synchronous, 2);
        assert!(foreign_keys);
        assert_eq!(timeout, 5000);
    }
    let mut updated = document(1);
    updated.text = "重新开始".into();
    updated.anchors.clear();
    {
        let mut reopened = Store::open(directory.database()).unwrap();
        assert_eq!(reopened.load(&original.id).unwrap(), Some(original));
        reopened.save(&updated, ExpectedRevision::Exact(0)).unwrap();
    }
    let mut reopened = Store::open(directory.database()).unwrap();
    assert_eq!(reopened.load(&updated.id).unwrap(), Some(updated));
}

#[test]
fn failed_anchor_insert_rolls_back_body_and_all_anchors() {
    let directory = TestDirectory::new();
    let original = document(1);
    {
        let mut store = Store::open(directory.database()).unwrap();
        store.save(&original, ExpectedRevision::Missing).unwrap();
        // TEMP trigger stays on this connection and never changes the production schema.
        // TEMP trigger 仅属于当前测试连接，不修改正式 schema。
        store
            .connection
            .execute_batch(
                "CREATE TEMP TRIGGER fail_anchor BEFORE INSERT ON main.anchors
             WHEN NEW.id = 'injected-failure'
             BEGIN SELECT RAISE(ABORT, 'injected anchor failure'); END;",
            )
            .unwrap();
        let mut updated = document(2);
        updated.text.push_str(" changed");
        let mut failing = updated.anchors[0].clone();
        failing.id = "injected-failure".into();
        updated.anchors.push(failing);
        let error = store
            .save(&updated, ExpectedRevision::Exact(1))
            .unwrap_err();
        assert!(matches!(error, StoreError::Sqlite(_)));
        assert!(error.to_string().contains("injected anchor failure"));
        assert_eq!(store.load(&original.id).unwrap(), Some(original.clone()));
    }
    let mut reopened = Store::open(directory.database()).unwrap();
    assert_eq!(reopened.load(&original.id).unwrap(), Some(original));
}

#[test]
fn failed_initial_insert_leaves_no_document() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store
        .connection
        .execute_batch(
            "CREATE TEMP TRIGGER fail_all_anchors BEFORE INSERT ON main.anchors
         BEGIN SELECT RAISE(ABORT, 'injected initial failure'); END;",
        )
        .unwrap();
    assert!(matches!(
        store.save(&document(0), ExpectedRevision::Missing),
        Err(StoreError::Sqlite(_))
    ));
    assert_eq!(store.load("document-1").unwrap(), None);
}

#[test]
fn stale_writers_and_explicit_insert_update_expectations() {
    let directory = TestDirectory::new();
    let mut first = Store::open(directory.database()).unwrap();
    let mut second = Store::open(directory.database()).unwrap();
    assert!(matches!(
        first.save(&document(1), ExpectedRevision::Exact(0)),
        Err(StoreError::RevisionConflict { actual: None, .. })
    ));
    first.save(&document(1), ExpectedRevision::Missing).unwrap();
    assert!(matches!(
        second.save(&document(2), ExpectedRevision::Missing),
        Err(StoreError::RevisionConflict {
            actual: Some(1),
            ..
        })
    ));
    first
        .save(&document(2), ExpectedRevision::Exact(1))
        .unwrap();
    assert!(matches!(
        second.save(&document(3), ExpectedRevision::Exact(1)),
        Err(StoreError::RevisionConflict {
            actual: Some(2),
            ..
        })
    ));
    for revision in [1, 2] {
        assert!(matches!(
            second.save(&document(revision), ExpectedRevision::Exact(2)),
            Err(StoreError::RevisionConflict {
                actual: Some(2),
                ..
            })
        ));
    }
    assert_eq!(second.load("document-1").unwrap(), Some(document(2)));
}

#[test]
fn rejects_invalid_anchor_ranges_identity_revision_and_quote() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.save(&document(1), ExpectedRevision::Missing).unwrap();
    let base = document(2);
    let mut invalid = Vec::new();
    for (start, end) in [(2, 11), (1, 10), (11, 1), (1, 100)] {
        let mut candidate = base.clone();
        candidate.anchors[0].start_byte = start;
        candidate.anchors[0].end_byte = end;
        invalid.push(candidate);
    }
    let mut wrong_document = base.clone();
    wrong_document.anchors[0].document_id = "other".into();
    invalid.push(wrong_document);
    let mut wrong_revision = base.clone();
    wrong_revision.anchors[0].revision = 1;
    invalid.push(wrong_revision);
    let mut wrong_quote = base.clone();
    wrong_quote.anchors[0].quote = "different".into();
    invalid.push(wrong_quote);
    let mut duplicate = base.clone();
    duplicate.anchors.push(duplicate.anchors[0].clone());
    invalid.push(duplicate);
    let mut overflow = base;
    overflow.revision = u64::MAX;
    invalid.push(overflow);
    for candidate in invalid {
        assert!(matches!(
            store.save(&candidate, ExpectedRevision::Exact(1)),
            Err(StoreError::InvalidDocument(_))
        ));
        assert_eq!(store.load("document-1").unwrap(), Some(document(1)));
    }
}

/// Non-`Attached` anchors keep their immutable evidence quote even when the
/// current byte range no longer matches it (Modified/NeedsReview), or when the
/// range is a zero-width Detached tombstone. This mirrors the core mapping
/// rules and is the reason the old "every quote must match the slice" check
/// wrongly rejected edited documents.
/// / 非 Attached 锚点保留不可变证据 quote：Modified/NeedsReview 范围已变、
/// Detached 为零宽墓碑；与 core 映射规则一致，旧的全量相等校验是错误来源。
#[test]
fn changed_quote_allowed_for_non_attached_status() {
    for state in ["Modified", "NeedsReview", "Detached"] {
        let directory = TestDirectory::new();
        let mut store = Store::open(directory.database()).unwrap();
        let mut candidate = document(1);
        let anchor = &mut candidate.anchors[0];
        anchor.state = state.into();
        anchor.quote = "stale evidence".into();
        if state == "Detached" {
            // Zero-width tombstone on a UTF-8 boundary (start of 🎵).
            anchor.start_byte = 7;
            anchor.end_byte = 7;
        } else {
            // Range still points at 你好🎵 but the evidence differs: allowed.
            anchor.start_byte = 1;
            anchor.end_byte = 11;
        }
        store.save(&candidate, ExpectedRevision::Missing).unwrap();
        let loaded = store.load("document-1").unwrap().unwrap();
        assert_eq!(loaded.anchors[0].quote, "stale evidence");
        assert_eq!(loaded.anchors[0].state, state);
    }
}

/// The Phase 0 spike persisted lowercase state/purpose values ("attached",
/// "comment"). Those rows must keep loading and validating so existing project
/// databases are not orphaned; the canonical PascalCase rewrite happens on the
/// next save. `comment` maps to the `Annotation` purpose.
/// / spike 用小写值落库；这些历史行必须继续可读，避免孤立既有项目。
#[test]
fn legacy_lowercase_and_comment_alias_still_load() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    let mut legacy = document(1);
    legacy.anchors[0].state = "attached".into();
    legacy.anchors[0].purpose = "comment".into();
    store.save(&legacy, ExpectedRevision::Missing).unwrap();
    assert_eq!(store.load("document-1").unwrap(), Some(legacy));

    // A lowercase modified row with a stale quote is still accepted.
    let mut changed = document(2);
    changed.anchors[0].state = "modified".into();
    changed.anchors[0].quote = "stale evidence".into();
    store.save(&changed, ExpectedRevision::Exact(1)).unwrap();
    assert_eq!(store.load("document-1").unwrap(), Some(changed));

    // Lowercase attached still enforces the quote-equals-range invariant.
    let mut bad_attached = document(3);
    bad_attached.anchors[0].state = "attached".into();
    bad_attached.anchors[0].quote = "does not match".into();
    assert!(matches!(
        store.save(&bad_attached, ExpectedRevision::Exact(2)),
        Err(StoreError::InvalidDocument(_))
    ));
}

/// Unknown enum strings are rejected at the persistence gate (whole document
/// refused). The empty / zero-width invariant is deliberately NOT checked
/// here: it belongs to `lorea_core`, so a structurally corrupt row passes the
/// store and surfaces later as a load-time restore failure.
/// / 未知枚举在持久层即拒绝；空/零宽不变式交给 core，因此结构损坏的行能通过
/// store，稍后在载入恢复时报错。
#[test]
fn rejects_unknown_status_and_purpose_but_defers_width_to_core() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.save(&document(1), ExpectedRevision::Missing).unwrap();

    let mut unknown_status = document(2);
    unknown_status.anchors[0].state = "Pinned".into();
    let mut unknown_purpose = document(2);
    unknown_purpose.anchors[0].purpose = "Bookmark".into();
    for candidate in [unknown_status, unknown_purpose] {
        assert!(matches!(
            store.save(&candidate, ExpectedRevision::Exact(1)),
            Err(StoreError::InvalidDocument(_))
        ));
        assert_eq!(store.load("document-1").unwrap(), Some(document(1)));
    }

    // Width-inconsistent rows are accepted by the store (core rejects them on
    // restore): a Detached with a nonzero range, and an Attached that is empty
    // with an empty quote so the Attached quote rule still holds.
    let mut detached_nonzero = document(2);
    detached_nonzero.anchors[0].state = "Detached".into();
    detached_nonzero.anchors[0].start_byte = 1;
    detached_nonzero.anchors[0].end_byte = 11;
    let mut attached_empty = document(3);
    attached_empty.anchors[0].start_byte = 4;
    attached_empty.anchors[0].end_byte = 4;
    attached_empty.anchors[0].quote = String::new();
    store
        .save(&detached_nonzero, ExpectedRevision::Exact(1))
        .unwrap();
    assert_eq!(
        store.load("document-1").unwrap().unwrap().anchors[0].state,
        "Detached"
    );
    store
        .save(&attached_empty, ExpectedRevision::Exact(2))
        .unwrap();
    assert_eq!(
        store.load("document-1").unwrap().unwrap().anchors[0].start_byte,
        4
    );
}

#[test]
fn refuses_future_schema_without_rewriting_it() {
    let directory = TestDirectory::new();
    {
        let connection = Connection::open(directory.database()).unwrap();
        connection
            .execute_batch(
                "PRAGMA user_version = 99; CREATE TABLE future_data (value TEXT);
                                  INSERT INTO future_data VALUES ('preserve');",
            )
            .unwrap();
    }
    assert!(matches!(
        Store::open(directory.database()),
        Err(StoreError::UnsupportedSchema(99))
    ));
    let connection = Connection::open(directory.database()).unwrap();
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    let value: String = connection
        .query_row("SELECT value FROM future_data", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99);
    assert_eq!(value, "preserve");
}

#[test]
fn refuses_changed_checksum_or_migration_history() {
    for tamper in [
        "UPDATE lorea_schema_migrations SET checksum = 'tampered'",
        // A version beyond the real migration list must be refused.
        // / 真实迁移列表之外的版本必须被拒绝。
        "INSERT INTO lorea_schema_migrations VALUES (99, 'unknown')",
        "DELETE FROM lorea_schema_migrations",
    ] {
        let directory = TestDirectory::new();
        {
            let store = Store::open(directory.database()).unwrap();
            store.connection.execute_batch(tamper).unwrap();
        }
        assert!(matches!(
            Store::open(directory.database()),
            Err(StoreError::SchemaMismatch(_))
        ));
    }
}

#[test]
fn refuses_unversioned_nonempty_database() {
    let directory = TestDirectory::new();
    {
        let connection = Connection::open(directory.database()).unwrap();
        connection
            .execute_batch("CREATE TABLE unrelated (value TEXT)")
            .unwrap();
    }
    assert!(matches!(
        Store::open(directory.database()),
        Err(StoreError::SchemaMismatch(_))
    ));
}

#[test]
fn project_is_single_row_and_renameable() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_project("project-1", "我的小说").unwrap();
    assert!(matches!(
        store.create_project("project-2", "另一本"),
        Err(StoreError::InvalidDocument(_))
    ));
    let project = store.project().unwrap().expect("project row");
    assert_eq!(project.title, "我的小说");
    assert_eq!(project.author, "");
    assert_eq!(project.description, "");
    store.rename_project("新书名").unwrap();
    store
        .update_project_info("新书名", "作者甲", "一部小说")
        .unwrap();
    let updated = store.project().unwrap().unwrap();
    assert_eq!(updated.title, "新书名");
    assert_eq!(updated.author, "作者甲");
    assert_eq!(updated.description, "一部小说");
    let mut fresh = Store::open(directory.database()).unwrap();
    assert!(matches!(
        fresh.create_project("project-3", "重复"),
        Err(StoreError::InvalidDocument(_))
    ));
}

#[test]
fn chapter_lifecycle_covers_order_trash_and_permanent_delete() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_chapter("c1", "第一章", "d1").unwrap();
    store.create_chapter("c2", "第一章", "d2").unwrap(); // duplicate title, unique document
    store.create_chapter("c3", "第三章", "d3").unwrap();
    assert!(matches!(
        store.create_chapter("c4", "冲突", "d1"),
        Err(StoreError::InvalidDocument(_))
    ));
    // A chapter body must be created by the chapter itself, not adopted.
    store.save(&document(1), ExpectedRevision::Missing).unwrap();
    assert!(matches!(
        store.create_chapter("c5", "冲突", "document-1"),
        Err(StoreError::Sqlite(_)) // documents.id uniqueness refuses adoption
    ));

    store.reorder_chapters(&["c2", "c3", "c1"]).unwrap();
    let listed = store.chapters().unwrap();
    let order: Vec<&str> = listed
        .iter()
        .filter(|chapter| chapter.deleted_at.is_none())
        .map(|chapter| chapter.id.as_str())
        .collect();
    assert_eq!(order, ["c2", "c3", "c1"]);
    assert!(matches!(
        store.reorder_chapters(&["c2", "c1"]),
        Err(StoreError::InvalidDocument(_))
    ));

    // Empty body document created atomically with the chapter.
    let body = store.load("d2").unwrap().expect("chapter document");
    assert_eq!((body.revision, body.text.as_str()), (0, ""));

    store.soft_delete_chapter("c1").unwrap();
    assert!(matches!(
        store.soft_delete_chapter("c1"),
        Err(StoreError::InvalidDocument(_))
    ));

    store.delete_chapter_permanently("c3").unwrap_err(); // active chapters refuse
    let trashed = store.chapters().unwrap();
    assert_eq!(trashed.iter().filter(|c| c.deleted_at.is_some()).count(), 1);

    // Anchor survival through trash then loss on permanent delete.
    let mut anchored = document(1);
    anchored.id = "d1".into();
    anchored.anchors[0].document_id = "d1".into();
    anchored.anchors[0].revision = 1;
    store.save(&anchored, ExpectedRevision::Exact(0)).unwrap(); // chapter body document d1 exists at revision 0
    store.delete_chapter_permanently("c1").unwrap();
    assert_eq!(store.load("d1").unwrap(), None);
    assert!(matches!(
        store.delete_chapter_permanently("c1"),
        Err(StoreError::InvalidDocument(_))
    ));

    store.restore_chapter("c1").unwrap_err(); // already removed
    store.soft_delete_chapter("c2").unwrap();
    store.restore_chapter("c2").unwrap();
    let restored = store
        .chapters()
        .unwrap()
        .into_iter()
        .find(|c| c.id == "c2")
        .unwrap();
    assert!(restored.deleted_at.is_none());
    assert_eq!(restored.sort_order, 2); // appended after the sole active chapter c3
}

#[test]
fn chapter_groups_own_chapters_without_deleting_them() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_chapter_group("g1", "第一卷").unwrap();
    store.create_chapter_group("g2", "第二卷").unwrap();
    store
        .create_chapter_in_group("c1", "第一章", "d1", Some("g1"))
        .unwrap();
    store
        .create_chapter_in_group("c2", "第二章", "d2", Some("g1"))
        .unwrap();
    store
        .create_chapter_in_group("c3", "第三章", "d3", Some("g2"))
        .unwrap();
    store.create_chapter("c4", "未分卷", "d4").unwrap();
    store.rename_chapter_group("g1", "卷一").unwrap();
    store.reorder_chapter_groups(&["g2", "g1"]).unwrap();

    let groups = store.chapter_groups().unwrap();
    assert_eq!(
        groups
            .iter()
            .map(|group| group.title.as_str())
            .collect::<Vec<_>>(),
        ["第二卷", "卷一"]
    );
    let rows = store.chapters().unwrap();
    let by_id = |id: &str| rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(by_id("c1").group_id.as_deref(), Some("g1"));
    assert_eq!(by_id("c4").group_id, None);

    // Volume-local reorder only touches that volume. / 卷内排序只影响本卷。
    store
        .reorder_group_chapters(Some("g1"), &["c2", "c1"])
        .unwrap();
    let g1: Vec<String> = store
        .chapters()
        .unwrap()
        .into_iter()
        .filter(|row| row.group_id.as_deref() == Some("g1"))
        .map(|row| row.id)
        .collect();
    assert_eq!(g1, ["c2", "c1"]);
    assert!(store.reorder_group_chapters(Some("g1"), &["c1"]).is_err());

    // Moving between volumes and deleting a volume keep every chapter.
    // / 跨卷移动与删除卷都保留全部章节。
    store.set_chapter_group("c1", Some("g2")).unwrap();
    assert_eq!(
        store
            .chapters()
            .unwrap()
            .into_iter()
            .find(|row| row.id == "c1")
            .unwrap()
            .group_id
            .as_deref(),
        Some("g2")
    );
    store.delete_chapter_group("g2").unwrap();
    let rows = store.chapters().unwrap();
    assert!(rows.iter().all(|row| row.group_id != Some("g2".into())));
    assert_eq!(store.chapter_groups().unwrap().len(), 1);

    store.reorder_chapter_groups(&["g1"]).unwrap();
    assert!(store.reorder_chapter_groups(&[]).is_err());
    assert!(store.rename_chapter_group("missing", "x").is_err());
}

#[test]
fn nested_chapter_groups_reject_cycles_and_promote_on_delete() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_chapter_group("g1", "第一部").unwrap();
    store
        .create_chapter_group_in_parent("g1a", "第一卷", Some("g1"))
        .unwrap();
    store
        .create_chapter_in_group("c1", "第一章", "d1", Some("g1a"))
        .unwrap();
    let groups = store.chapter_groups().unwrap();
    let child = groups.iter().find(|group| group.id == "g1a").unwrap();
    assert_eq!(child.parent_id.as_deref(), Some("g1"));

    // A group cannot move under itself or a descendant. / 分组不能移入自身或后代。
    assert!(store.move_chapter_group("g1", Some("g1")).is_err());
    assert!(store.move_chapter_group("g1", Some("g1a")).is_err());

    // Deleting a nested group promotes its chapters to the parent.
    // / 删除嵌套分组会把章节提升到父级。
    store.delete_chapter_group("g1a").unwrap();
    let chapter = store
        .chapters()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "c1")
        .unwrap();
    assert_eq!(chapter.group_id.as_deref(), Some("g1"));
    assert!(
        store
            .chapter_groups()
            .unwrap()
            .iter()
            .all(|group| group.id != "g1a")
    );

    // A nested group can be promoted to the root. / 嵌套分组可提升到根级。
    store
        .create_chapter_group_in_parent("g2", "附录", Some("g1"))
        .unwrap();
    store.move_chapter_group("g2", None).unwrap();
    let g2 = store
        .chapter_groups()
        .unwrap()
        .into_iter()
        .find(|group| group.id == "g2")
        .unwrap();
    assert_eq!(g2.parent_id, None);
    assert!(store.move_chapter_group("missing", None).is_err());
}

/// Anchor counting per document: unknown documents count 0, saved anchors are
/// counted per document, and a permanent delete takes the anchors with it.
/// / 按文档统计锚点：未知文档为 0，已保存锚点按文档计数，永久删除后归零。
#[test]
fn count_anchors_counts_per_document_and_survives_permanent_delete() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_chapter("c1", "第一章", "d1").unwrap();
    store.create_chapter("c2", "第二章", "d2").unwrap();
    assert_eq!(store.count_anchors("d1").unwrap(), 0);
    assert_eq!(store.count_anchors("unknown-document").unwrap(), 0);

    // Two anchors on d1; d2 stays empty. The chapter creation seeded d1 at
    // revision 0, so the first write is an Exact(0) update.
    // / d1 上两个锚点；d2 保持为空。章节创建时已把 d1 落为 revision 0，
    // // 首次写入是 Exact(0) 更新。
    let mut anchored = document(1);
    anchored.id = "d1".into();
    anchored.anchors[0].document_id = "d1".into();
    anchored.anchors[0].revision = 1;
    let mut second = anchored.anchors[0].clone();
    second.id = "anchor-2".into();
    second.start_byte = 0;
    second.end_byte = 1;
    second.quote = "A".into();
    anchored.anchors.push(second);
    store.save(&anchored, ExpectedRevision::Exact(0)).unwrap();
    assert_eq!(store.count_anchors("d1").unwrap(), 2);
    assert_eq!(store.count_anchors("d2").unwrap(), 0);

    // Permanent delete removes the document and its anchors together.
    store.soft_delete_chapter("c1").unwrap();
    let deleted = store.delete_chapter_permanently("c1").unwrap();
    assert_eq!(deleted, 2, "delete reports the removed anchor count");
    assert_eq!(store.count_anchors("d1").unwrap(), 0);
    assert_eq!(store.load("d1").unwrap(), None);
}

#[test]
fn migrates_version1_database_in_place() {
    use super::{MIGRATIONS, migration_checksum};
    let directory = TestDirectory::new();
    {
        let connection = Connection::open(directory.database()).unwrap();
        let (version, sql) = MIGRATIONS[0];
        connection.execute_batch(sql).unwrap();
        connection
            .execute(
                "INSERT INTO lorea_schema_migrations (version, checksum) VALUES (?1, ?2)",
                params![version, migration_checksum(sql)],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO documents (id, revision, text) VALUES ('legacy', 3, '旧稿正文')",
                [],
            )
            .unwrap();
        connection
            .execute_batch("PRAGMA user_version = 1;")
            .unwrap();
    }
    let mut store = Store::open(directory.database()).unwrap();
    store
        .create_chapter("c1", "旧稿章节", "legacy-doc")
        .unwrap();
    let connection = Connection::open(directory.database()).unwrap();
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, MIGRATIONS.last().expect("migration list").0);

    // The migration first wrote a verified pre-migration snapshot beside the
    // database. It still has the v1 schema (no projects table) and the legacy
    // body, so it is a real fallback copy.
    // / 迁移前已在库旁生成并校验快照：仍是 v1 schema（无 projects 表）且保留
    // 旧正文，是真正可回退的副本。
    let snapshots: Vec<PathBuf> = fs::read_dir(&directory.0)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(".pre-migration-v1-"))
        })
        .collect();
    assert_eq!(snapshots.len(), 1, "one snapshot per migration run");
    let snapshot = Connection::open(&snapshots[0]).unwrap();
    let projects: i64 = snapshot
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'projects'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(projects, 0, "snapshot predates migration 0002");
    let legacy_text: String = snapshot
        .query_row(
            "SELECT text FROM documents WHERE id = 'legacy'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(legacy_text, "旧稿正文");
    let integrity: String = snapshot
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");

    let mut reopened = Store::open(directory.database()).unwrap();
    let legacy = reopened.load("legacy").unwrap().expect("legacy document");
    assert_eq!(legacy.text, "旧稿正文");
    assert_eq!(reopened.chapters().unwrap().len(), 1);
}

#[test]
fn fresh_or_current_database_creates_no_pre_migration_snapshot() {
    let directory = TestDirectory::new();
    {
        let mut store = Store::open(directory.database()).unwrap();
        store.create_project("p", "Current").unwrap();
    }
    // Reopening an up-to-date database must not copy it every launch.
    // / 重开已最新的数据库不得每次启动都复制。
    let _store = Store::open(directory.database()).unwrap();
    let snapshots = fs::read_dir(&directory.0)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains(".pre-migration-")
        })
        .count();
    assert_eq!(snapshots, 0);
}

/// Session state round-trips through migration 0003; a v1 database migrates
/// in place without losing documents, and missing keys read as None.
/// / 会话状态经迁移 0003 往返；v1 旧库就地迁移不丢文档，缺失键读为 None。
#[test]
fn app_state_roundtrips_and_migrates_v1_in_place() {
    use super::{MIGRATIONS, migration_checksum};
    let directory = TestDirectory::new();
    {
        let connection = Connection::open(directory.database()).unwrap();
        let (version, sql) = MIGRATIONS[0];
        connection.execute_batch(sql).unwrap();
        connection
            .execute(
                "INSERT INTO lorea_schema_migrations (version, checksum) VALUES (?1, ?2)",
                params![version, migration_checksum(sql)],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO documents (id, revision, text) VALUES ('legacy', 2, '旧稿')",
                [],
            )
            .unwrap();
        connection
            .execute_batch("PRAGMA user_version = 1;")
            .unwrap();
    }

    let mut store = Store::open(directory.database()).unwrap();
    assert_eq!(
        store.load("legacy").unwrap().expect("legacy document").text,
        "旧稿",
        "v1 documents survive the migration to 0003"
    );
    assert_eq!(store.get_state("active_chapter_id").unwrap(), None);
    store.set_state("active_chapter_id", "chapter-2").unwrap();
    store.set_state("cursor:doc-1", "128").unwrap();
    store.set_state("active_chapter_id", "chapter-9").unwrap();
    assert_eq!(
        store.get_state("active_chapter_id").unwrap().as_deref(),
        Some("chapter-9")
    );
    assert_eq!(
        store.get_state("cursor:doc-1").unwrap().as_deref(),
        Some("128")
    );
    assert_eq!(store.get_state("missing").unwrap(), None);
}

/// Annotation content and anchors commit atomically at the same revision;
/// text edits alone, resolution changes, history pruning and permanent
/// deletion keep their own clear boundaries. / 批注内容与锚点在同一版本原子提交；
/// 正文保存、解决状态、历史清理与永久删除各有明确边界。
#[test]
fn annotation_bundle_and_history_checkpoints_are_transactional() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_project("p1", "Notes").unwrap();
    store.create_chapter("c1", "Chapter", "d1").unwrap();

    let mut body = document(1);
    body.id = "d1".into();
    body.anchors[0].document_id = "d1".into();
    body.anchors[0].revision = 1;
    store.save(&body, ExpectedRevision::Exact(0)).unwrap();

    let annotation = AnnotationRow {
        id: "ann-1".into(),
        document_id: "d1".into(),
        anchor_id: "anchor-1".into(),
        body: "check this".into(),
        color: "yellow".into(),
        resolved_at: None,
        created_at: 10,
        updated_at: 10,
    };
    store
        .save_annotation_bundle(
            "d1",
            1,
            &body.anchors,
            std::slice::from_ref(&annotation),
            &[],
        )
        .unwrap();
    assert_eq!(store.annotations("d1").unwrap(), vec![annotation.clone()]);

    // A stale revision refuses the whole bundle, leaving annotations intact.
    // 过期版本整包拒绝，批注保持不变。
    let stale = store
        .save_annotation_bundle("d1", 0, &body.anchors, &[], &["ann-1".into()])
        .unwrap_err();
    assert!(matches!(stale, StoreError::RevisionConflict { .. }));
    assert_eq!(store.annotations("d1").unwrap().len(), 1);

    assert!(
        store
            .update_annotation_body("ann-1", "revised", 20)
            .unwrap()
    );
    assert!(store.set_annotation_resolved("ann-1", true, 30).unwrap());
    assert!(store.update_annotation_color("ann-1", "green", 31).unwrap());
    assert!(matches!(
        store.update_annotation_color("ann-1", "orange", 32),
        Err(StoreError::InvalidDocument(_))
    ));
    let row = store.annotations("d1").unwrap().remove(0);
    assert_eq!(row.body, "revised");
    assert_eq!(row.color, "green");
    assert_eq!(row.resolved_at, Some(30));
    assert_eq!(row.created_at, 10);

    // History: newest first, duplicate revisions ignored, prune keeps N.
    // / 历史：最新在前，重复版本忽略，清理保留 N 个。
    for revision in 1..=3 {
        store
            .insert_document_version(&DocumentVersionRow {
                id: format!("v{revision}"),
                document_id: "d1".into(),
                revision,
                text: format!("text {revision}"),
                anchors_json: "[]".into(),
                reason: "checkpoint".into(),
                created_at: revision,
            })
            .unwrap();
    }
    store
        .insert_document_version(&DocumentVersionRow {
            id: "duplicate".into(),
            document_id: "d1".into(),
            revision: 1,
            text: "ignored".into(),
            anchors_json: "[]".into(),
            reason: "checkpoint".into(),
            created_at: 99,
        })
        .unwrap();
    let versions = store.document_versions("d1", 10).unwrap();
    assert_eq!(versions.len(), 3);
    assert_eq!(versions[0].revision, 3);
    assert_eq!(store.prune_document_versions("d1", 2).unwrap(), 1);
    let versions = store.document_versions("d1", 10).unwrap();
    assert_eq!(versions.len(), 2, "newest two kept");
    assert_eq!(versions[0].revision, 3);
    assert_eq!(versions[1].revision, 2);

    // Manager deletion: single, batch (unknown ids ignored), clear-all.
    // / 管理删除：单个、批量（未知 ID 忽略）、清空全部。
    assert!(store.delete_document_version("v3").unwrap());
    assert!(!store.delete_document_version("v3").unwrap());
    assert_eq!(
        store
            .delete_document_versions(&["v2".to_owned(), "missing".to_owned()])
            .unwrap(),
        1
    );
    store
        .insert_document_version(&DocumentVersionRow {
            id: "v4".into(),
            document_id: "d1".into(),
            revision: 4,
            text: "text 4".into(),
            anchors_json: "[]".into(),
            reason: "manual".into(),
            created_at: 4,
        })
        .unwrap();
    assert_eq!(store.delete_all_document_versions("d1").unwrap(), 1);
    assert!(store.document_versions("d1", 10).unwrap().is_empty());

    // Permanent chapter deletion cascades annotations and history.
    // 永久删除章节级联删除批注与历史。
    store.soft_delete_chapter("c1").unwrap();
    store.delete_chapter_permanently("c1").unwrap();
    assert!(store.annotations("d1").unwrap().is_empty());
    assert!(store.document_versions("d1", 10).unwrap().is_empty());
}

/// Bundle writes pass the same anchor gate as save()/load(): out-of-bounds or
/// boundary-misaligned anchors are refused, as is an Attached anchor whose
/// quote no longer matches the persisted text.
/// / 包写入通过与 save()/load() 相同的锚点闸：越界或未对齐 UTF-8 边界的锚点
/// 被拒，Attached 引文与落库正文不符的锚点同样被拒。
#[test]
fn bundle_writes_revalidate_anchors_against_persisted_text() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_project("p1", "Notes").unwrap();
    store.create_chapter("c1", "Chapter", "d1").unwrap();
    let mut body = document(1);
    body.id = "d1".into();
    body.anchors[0].document_id = "d1".into();
    body.anchors[0].revision = 1;
    store.save(&body, ExpectedRevision::Exact(0)).unwrap();

    let mut out_of_bounds = body.anchors.clone();
    out_of_bounds[0].end_byte = 100;
    let mut misaligned = body.anchors.clone();
    // Byte 2 falls inside 你, so the range is not on a UTF-8 boundary.
    // 字节 2 落在“你”内部，范围未对齐 UTF-8 边界。
    misaligned[0].start_byte = 2;
    let mut wrong_quote = body.anchors.clone();
    wrong_quote[0].quote = "different".into();
    for anchors in [&out_of_bounds, &misaligned, &wrong_quote] {
        assert!(matches!(
            store.save_annotation_bundle("d1", 1, anchors, &[], &[]),
            Err(StoreError::InvalidDocument(_))
        ));
        assert!(matches!(
            store.save_entity_link_bundle("d1", 1, anchors, &[], &[]),
            Err(StoreError::InvalidDocument(_))
        ));
        assert_eq!(store.load("d1").unwrap().unwrap().anchors, body.anchors);
        assert!(store.annotations("d1").unwrap().is_empty());
    }
}

/// Re-upserting an existing annotation id follows the passed row's identity
/// columns instead of silently keeping the stored ones, so a future
/// re-anchoring caller cannot leave a stale anchor reference behind.
/// / 同一批注 ID 重复 upsert 时，身份列跟随传入行而非静默保留库存值，未来
/// 换锚重绑的调用方不会留下过期的锚点引用。
#[test]
fn annotation_upsert_conflict_follows_identity_columns() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_project("p1", "Notes").unwrap();
    store.create_chapter("c1", "Chapter", "d1").unwrap();
    let mut body = document(1);
    body.id = "d1".into();
    body.anchors[0].document_id = "d1".into();
    body.anchors[0].revision = 1;
    body.anchors.push(StoredAnchor {
        id: "anchor-2".into(),
        document_id: "d1".into(),
        revision: 1,
        start_byte: 11,
        end_byte: 12,
        quote: "Z".into(),
        prefix: "🎵".into(),
        suffix: String::new(),
        state: "Attached".into(),
        purpose: "Annotation".into(),
    });
    store.save(&body, ExpectedRevision::Exact(0)).unwrap();

    let annotation = AnnotationRow {
        id: "ann-1".into(),
        document_id: "d1".into(),
        anchor_id: "anchor-1".into(),
        body: "check this".into(),
        color: "yellow".into(),
        resolved_at: None,
        created_at: 10,
        updated_at: 10,
    };
    store
        .save_annotation_bundle(
            "d1",
            1,
            &body.anchors,
            std::slice::from_ref(&annotation),
            &[],
        )
        .unwrap();
    assert_eq!(store.annotations("d1").unwrap(), vec![annotation.clone()]);

    // Same id with a new anchor: the identity columns update to the passed
    // values. / 同 ID 换锚：身份列更新为传入值。
    let mut reanchored = annotation.clone();
    reanchored.anchor_id = "anchor-2".into();
    reanchored.updated_at = 20;
    store
        .save_annotation_bundle(
            "d1",
            1,
            &body.anchors,
            std::slice::from_ref(&reanchored),
            &[],
        )
        .unwrap();
    assert_eq!(store.annotations("d1").unwrap(), vec![reanchored]);
}

fn seed_relation_entities(store: &mut Store) -> [&'static str; 4] {
    for (id, kind, name, document) in [
        ("e-alice", EntityKind::Person, "阿青", "doc-alice"),
        ("e-bob", EntityKind::Person, "白露", "doc-bob"),
        ("e-carol", EntityKind::Person, "陈舟", "doc-carol"),
        ("e-city", EntityKind::Place, "云城", "doc-city"),
    ] {
        store.create_entity(id, kind, name, document, 1).unwrap();
    }
    ["e-alice", "e-bob", "e-carol", "e-city"]
}

/// Directed types carry distinct forward/inverse labels; symmetric types
/// store a single canonical row no matter which endpoint is passed first.
/// / 有向类型有正/反称谓；对称类型无论先传哪端都只存一行规范数据。
#[test]
fn relation_semantics_are_directional_and_symmetric_single_row() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    let [alice, bob, carol, city] = seed_relation_entities(&mut store);

    let types = store.relation_types().unwrap();
    let parent = types
        .iter()
        .find(|row| row.id == "parent_child")
        .unwrap()
        .clone();
    assert_eq!(parent.label, "父母");
    assert_eq!(parent.inverse_label, "子女");
    assert!(!parent.symmetric);
    let friend = types.iter().find(|row| row.id == "friend").unwrap();
    assert!(friend.symmetric);

    store
        .create_relation("r1", "parent_child", alice, bob, "抚养", None, "", 10)
        .unwrap();
    // The same directed pair cannot repeat. / 同一有向对不能重复。
    assert!(
        store
            .create_relation("r1b", "parent_child", alice, bob, "", None, "", 11)
            .is_err()
    );
    // The reverse direction is a different relation. / 反向是另一条关系。
    store
        .create_relation("r2", "parent_child", bob, alice, "", None, "", 12)
        .unwrap();

    // Both endpoint orders of a symmetric relation collapse to one row.
    // / 对称关系的两种端点顺序折叠为一行。
    store
        .create_relation("r3", "friend", bob, alice, "", None, "", 13)
        .unwrap();
    assert!(
        store
            .create_relation("r3b", "friend", alice, bob, "", None, "", 14)
            .is_err(),
        "the mirrored symmetric pair is the same relation"
    );
    let friends = store.relations_for_entity(alice).unwrap();
    let friend_rows: Vec<_> = friends
        .iter()
        .filter(|row| row.type_id == "friend")
        .collect();
    assert_eq!(friend_rows.len(), 1);
    assert_eq!(friend_rows[0].from_entity_id, alice);
    assert_eq!(friend_rows[0].to_entity_id, bob, "smaller id is canonical");

    // Several types may describe the same pair. / 同一对可有多种关系。
    store
        .create_relation("r4", "ally", alice, bob, "", None, "", 15)
        .unwrap();
    assert_eq!(
        store
            .relations()
            .unwrap()
            .iter()
            .filter(|row| {
                (row.from_entity_id == alice && row.to_entity_id == bob)
                    || (row.from_entity_id == bob && row.to_entity_id == alice)
            })
            .count(),
        4
    );

    // Self links and deleted endpoints are rejected. / 自指与已删端点被拒绝。
    assert!(
        store
            .create_relation("r5", "friend", alice, alice, "", None, "", 16)
            .is_err()
    );
    store.soft_delete_entity(city, 17).unwrap();
    assert!(
        store
            .create_relation("r6", "friend", alice, city, "", None, "", 18)
            .is_err()
    );
    assert!(
        store
            .create_relation("r7", "friend", alice, "missing", "", None, "", 19)
            .is_err()
    );
    let _ = carol;

    // Deleting an entity removes its relations; notes update independently.
    // / 删除词条会移除其关系；备注可独立更新。
    assert!(store.update_relation_note("r1", "  生母  ", 20).unwrap());
    let updated = store
        .relations()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "r1")
        .unwrap();
    assert_eq!(updated.note, "生母");
    assert!(!store.update_relation_note("missing", "x", 21).unwrap());
    store.soft_delete_entity(bob, 22).unwrap();
    let remaining = store.relations().unwrap();
    assert!(
        remaining
            .iter()
            .all(|row| row.from_entity_id != bob && row.to_entity_id != bob),
        "soft-deleted endpoints disappear from every projection"
    );
    assert!(store.delete_relation("r2").unwrap());
    assert!(!store.delete_relation("r2").unwrap());
}

/// Evidence attaches through an existing prose link and detaches when that
/// link disappears, while the relation itself survives.
/// / 证据引用已有正文链接；链接消失时只解除证据，关系本身保留。
#[test]
fn relation_evidence_follows_the_prose_link() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    let [alice, bob, _, _] = seed_relation_entities(&mut store);
    store.create_chapter("c1", "第一章", "d1").unwrap();
    let mut document = PersistedDocument {
        id: "d1".into(),
        revision: 1,
        text: "阿青与白露同行。".into(),
        anchors: vec![StoredAnchor {
            id: "a1".into(),
            document_id: "d1".into(),
            revision: 1,
            start_byte: 0,
            end_byte: 24,
            quote: "阿青与白露同行。".into(),
            prefix: String::new(),
            suffix: String::new(),
            state: "Attached".into(),
            purpose: "Annotation".into(),
        }],
    };
    store.save(&document, ExpectedRevision::Exact(0)).unwrap();
    document.revision = 2;
    document.anchors[0].revision = 2;
    store.save(&document, ExpectedRevision::Exact(1)).unwrap();
    store
        .save_entity_link_bundle(
            "d1",
            2,
            &document.anchors,
            &[EntityLinkHit {
                id: "link-1".into(),
                document_id: "d1".into(),
                anchor_id: "a1".into(),
                target_entity_id: alice.to_owned(),
                origin: "Explicit".into(),
                created_at: 5,
                chapter_title: "第一章".into(),
                quote: "阿青与白露同行。".into(),
                range_utf8: 0..24,
                anchor_state: "Attached".into(),
            }],
            &[],
        )
        .unwrap();

    store
        .create_relation(
            "r1",
            "friend",
            alice,
            bob,
            "并肩",
            Some("link-1"),
            "阿青与白露",
            10,
        )
        .unwrap();
    let relation = store.relations().unwrap().remove(0);
    assert_eq!(relation.evidence_link_id.as_deref(), Some("link-1"));
    assert_eq!(relation.evidence_quote, "阿青与白露");

    // Removing the chapter drops the link, and the evidence reference with it.
    // / 删除章节会删掉链接，关系证据引用随之解除。
    store.soft_delete_chapter("c1").unwrap();
    store.delete_chapter_permanently("c1").unwrap();
    let relation = store.relations().unwrap().remove(0);
    assert_eq!(relation.evidence_link_id, None);
    assert_eq!(relation.evidence_quote, "阿青与白露");

    assert!(store.set_relation_evidence("r1", None, "", 11).unwrap());
}

/// Focused graph projection stops at the requested hop count and node limit.
/// / 聚焦关系图在指定跳数与节点上限处停止。
#[test]
fn focused_graph_respects_hops_and_node_limit() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    let [alice, bob, carol, city] = seed_relation_entities(&mut store);
    store
        .create_relation("r1", "friend", alice, bob, "", None, "", 1)
        .unwrap();
    store
        .create_relation("r2", "friend", bob, carol, "", None, "", 2)
        .unwrap();
    store
        .create_relation("r3", "ally", alice, city, "", None, "", 3)
        .unwrap();

    let (nodes, relations) = store.relation_graph(alice, 0, 200).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, alice);
    assert!(relations.is_empty());

    let (nodes, relations) = store.relation_graph(alice, 1, 200).unwrap();
    let ids: Vec<&str> = nodes.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids.len(), 3, "focus plus direct neighbours");
    assert!(ids.contains(&alice) && ids.contains(&bob) && ids.contains(&city));
    assert!(!ids.contains(&carol));
    assert_eq!(relations.len(), 2);

    let (nodes, _) = store.relation_graph(alice, 2, 200).unwrap();
    assert_eq!(nodes.len(), 4, "two hops reach every seeded entity");

    let (nodes, relations) = store.relation_graph(alice, 2, 2).unwrap();
    assert_eq!(nodes.len(), 2, "node limit truncates the projection");
    assert_eq!(nodes[0].id, alice, "truncation keeps the focus first");
    assert!(relations.len() <= 1, "only edges between kept nodes remain");
    let (nodes, _) = store.relation_graph("missing", 1, 200).unwrap();
    assert!(nodes.is_empty());
}

/// Pins persist across layout runs, update in place and vanish with a
/// soft-deleted entity. / 图钉跨布局保留、原位更新，软删词条后不再返回。
#[test]
fn graph_pins_upsert_clear_and_hide_deleted_entities() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    let [alice, bob, _, _] = seed_relation_entities(&mut store);
    store.set_graph_pin(alice, 12.5, -8.0, 1).unwrap();
    store.set_graph_pin(alice, 20.0, 30.0, 2).unwrap();
    store.set_graph_pin(bob, 1.0, 2.0, 3).unwrap();
    let pins = store.graph_pins().unwrap();
    assert_eq!(pins.len(), 2);
    let alice_pin = pins.iter().find(|pin| pin.entity_id == alice).unwrap();
    assert_eq!(
        (alice_pin.x, alice_pin.y, alice_pin.updated_at),
        (20.0, 30.0, 2)
    );
    assert!(store.set_graph_pin(alice, f64::NAN, 0.0, 4).is_err());
    assert!(store.clear_graph_pin(bob).unwrap());
    assert!(!store.clear_graph_pin(bob).unwrap());
    store.soft_delete_entity(alice, 5).unwrap();
    assert!(store.graph_pins().unwrap().is_empty());
}

fn seed_event_entities(store: &mut Store) -> [&'static str; 3] {
    for (id, name, document) in [
        ("ev-a", "启程", "doc-ev-a"),
        ("ev-b", "抵达云城", "doc-ev-b"),
        ("ev-c", "回忆童年", "doc-ev-c"),
    ] {
        store
            .create_entity(id, EntityKind::Event, name, document, 1)
            .unwrap();
    }
    ["ev-a", "ev-b", "ev-c"]
}

/// A tick is signed minutes: negative values sort before the epoch, and a
/// fixed calendar splits and rejoins them without drift.
/// / tick 是有符号分钟：负值排在纪元前；固定历拆分与还原无漂移。
#[test]
fn calendar_ticks_are_signed_and_round_trip() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store
        .create_calendar("cy", "天元历", "Fixed", 12, 30, 1440, "", 2)
        .unwrap();
    let calendar = store
        .calendars()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "cy")
        .unwrap();
    // Year 0, month 1, day 1 = tick 0. / 第 0 年 1 月 1 日 = tick 0。
    assert_eq!(
        Store::calendar_ticks_for_row(&calendar, 0, 1, 1, 0, 0).unwrap(),
        0
    );
    let tick = Store::calendar_ticks_for_row(&calendar, 3, 6, 12, 7, 30).unwrap();
    assert!(tick > 0);
    assert_eq!(
        Store::calendar_parts(&calendar, tick),
        Some(CalendarParts {
            year: 3,
            month: 6,
            day: 12,
            hour: 7,
            minute: 30
        })
    );
    // Negative ticks land before the epoch and round-trip too.
    // / 负 tick 落在纪元前，同样可还原。
    let negative = Store::calendar_ticks_for_row(&calendar, -1, 12, 30, 23, 59).unwrap();
    assert!(negative < 0);
    assert_eq!(
        Store::calendar_parts(&calendar, negative),
        Some(CalendarParts {
            year: -1,
            month: 12,
            day: 30,
            hour: 23,
            minute: 59
        })
    );
    // Typed years beyond the bound are refused before any math runs, and the
    // bound itself is still accepted. / 超界年份在任何计算前被拒绝；界限本身
    // 仍然接受。
    assert!(Store::calendar_ticks_for_row(&calendar, 1_000_000_001, 1, 1, 0, 0).is_err());
    assert!(Store::calendar_ticks_for_row(&calendar, -1_000_000_001, 1, 1, 0, 0).is_err());
    assert!(Store::calendar_ticks_for_row(&calendar, 1_000_000_000, 1, 1, 0, 0).is_ok());
    assert!(Store::calendar_ticks_for_row(&calendar, 0, 13, 1, 0, 0).is_err());
    assert!(Store::calendar_ticks_for_row(&calendar, 0, 1, 31, 0, 0).is_err());
    assert!(Store::calendar_ticks_for_row(&calendar, 0, 1, 1, 24, 0).is_err());
    assert!(
        store
            .create_calendar("bad", "坏历", "Fixed", 0, 30, 1440, "", 3)
            .is_err()
    );

    // Relative days map day 0 to tick 0 and reject sub-day precision.
    // / 相对历把第 0 日映射为 tick 0，并拒绝日以下精度。
    let relative = store
        .calendars()
        .unwrap()
        .into_iter()
        .find(|row| row.mode == "Relative")
        .unwrap();
    assert_eq!(
        Store::calendar_ticks_for_row(&relative, 0, 0, 1, 0, 0).unwrap(),
        0
    );
    assert_eq!(
        Store::calendar_ticks_for_row(&relative, 5, 0, 1, 0, 0).unwrap(),
        5 * 1440
    );
    assert!(Store::calendar_ticks_for_row(&relative, 1, 0, 1, 9, 0).is_err());

    // Relative parts stay day-aligned: a non-whole-day tick reports the story
    // day only and feeds back to that day's start.
    // / 相对历 parts 保持整日对齐：非整日 tick 只报告故事日，回填得到该日起始。
    let partial = Store::calendar_parts(&relative, 5 * 1440 + 3).unwrap();
    assert_eq!(
        partial,
        CalendarParts {
            year: 5,
            month: 0,
            day: 0,
            hour: 0,
            minute: 0
        }
    );
    assert_eq!(
        Store::calendar_ticks_for_row(
            &relative,
            partial.year,
            partial.month,
            partial.day,
            partial.hour,
            partial.minute
        )
        .unwrap(),
        5 * 1440
    );

    // Checked math refuses overflow from extreme calendar dimensions instead
    // of panicking or wrapping. / checked 运算拒绝极端历法维度导致的溢出，
    // 而不是 panic 或回绕。
    store
        .create_calendar(
            "huge",
            "巨历",
            "Fixed",
            4_000_000_000,
            4_000_000_000,
            1440,
            "",
            4,
        )
        .unwrap();
    let huge = store
        .calendars()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "huge")
        .unwrap();
    assert!(Store::calendar_ticks_for_row(&huge, 1, 1, 1, 0, 0).is_err());
    store
        .create_calendar("long", "长日历", "Relative", 0, 0, 10_000_000_000, "", 5)
        .unwrap();
    let long = store
        .calendars()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "long")
        .unwrap();
    assert!(Store::calendar_ticks_for_row(&long, 1_000_000_000, 0, 1, 0, 0).is_err());
}

/// Event times reject non-events, reversed ranges and unknown calendars; ties
/// order stably, hiding is not deletion, and reorder never changes the tick.
/// / 事件时间拒绝非事件、倒序范围与未知历法；同刻稳定排序；隐藏不等于删除；
/// 重排从不改 tick。
#[test]
fn event_times_validate_order_and_separate_visibility() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    let [a, b, c] = seed_event_entities(&mut store);
    let person_doc = "doc-person";
    store
        .create_entity("p1", EntityKind::Person, "阿青", person_doc, 1)
        .unwrap();

    store
        .set_event_time(a, "story_days", 10, None, "Day", "", 0, false, 5)
        .unwrap();
    store
        .set_event_time(b, "story_days", 10, Some(20), "Day", "", 0, false, 6)
        .unwrap();
    store
        .set_event_time(c, "story_days", -5, None, "Day", "倒叙", 0, false, 7)
        .unwrap();

    // Non-event, reversed range and unknown calendar are refused.
    // / 非事件、倒序与未知历法被拒绝。
    assert!(
        store
            .set_event_time("p1", "story_days", 0, None, "Day", "", 0, false, 8)
            .is_err()
    );
    assert!(
        store
            .set_event_time(a, "story_days", 10, Some(9), "Day", "", 0, false, 9)
            .is_err()
    );
    assert!(
        store
            .set_event_time(a, "missing", 10, None, "Day", "", 0, false, 10)
            .is_err()
    );
    assert!(
        store
            .set_event_time(a, "story_days", 10, None, "Hour", "", 0, false, 11)
            .is_err()
    );

    let times = store.event_times(false).unwrap();
    let order: Vec<&str> = times.iter().map(|row| row.entity_id.as_str()).collect();
    assert_eq!(order, [c, a, b], "negative first, ties by id");
    assert_eq!(times[0].start_tick, -5);

    // Same-tick reorder only changes tie_order. / 同刻重排只改 tie_order。
    store
        .reorder_same_tick("story_days", 10, &[b.to_owned(), a.to_owned()])
        .unwrap();
    let times = store.event_times(false).unwrap();
    let order: Vec<&str> = times.iter().map(|row| row.entity_id.as_str()).collect();
    assert_eq!(order, [c, b, a], "same tick now follows tie order");
    assert_eq!(times[1].start_tick, 10);
    assert_eq!(times[2].start_tick, 10);
    assert!(
        store
            .reorder_same_tick("story_days", 10, &[a.to_owned()])
            .is_err(),
        "the list must cover exactly the events at that tick"
    );

    // Hiding keeps the row and the entity. / 隐藏保留行与词条。
    assert!(store.set_event_time_hidden(a, true, 12).unwrap());
    assert_eq!(store.event_times(false).unwrap().len(), 2);
    assert_eq!(store.event_times(true).unwrap().len(), 3);
    assert!(store.entity(a).unwrap().is_some());

    // Clearing time returns the event to unknown without deleting it.
    // / 清除时间让事件回到未知，不删除事件。
    assert!(store.clear_event_time(b).unwrap());
    assert!(!store.clear_event_time(b).unwrap());
    assert!(store.event_time(b).unwrap().is_none());
    assert!(store.entity(b).unwrap().is_some());

    // Soft-deleting the event removes its time from every projection.
    // / 软删除事件后其时间不再出现在任何投影。
    store.soft_delete_entity(c, 13).unwrap();
    let remaining: Vec<String> = store
        .event_times(true)
        .unwrap()
        .into_iter()
        .map(|row| row.entity_id)
        .collect();
    assert!(!remaining.iter().any(|id| id == c));

    // Saving the same event again replaces its row in place, calendar switch
    // included (the upsert's DO UPDATE branch).
    // / 同一事件再次保存会原位替换时间行，包括切换历法（upsert 的 DO UPDATE 分支）。
    store
        .create_calendar("cy", "天元历", "Fixed", 12, 30, 1440, "天元", 14)
        .unwrap();
    store
        .set_event_time(
            a,
            "cy",
            720,
            Some(1440),
            "Minute",
            "天元1年1月1日",
            3,
            false,
            15,
        )
        .unwrap();
    let row = store.event_time(a).unwrap().unwrap();
    assert_eq!(row.calendar_id, "cy");
    assert_eq!(row.start_tick, 720);
    assert_eq!(row.end_tick, Some(1440));
    assert_eq!(row.precision, "Minute");
    assert_eq!(row.display_label, "天元1年1月1日");
    assert_eq!(row.tie_order, 3);
    assert_eq!(row.updated_at, 15);
    assert!(!row.hidden);
    // The row left the old calendar's tick space: listing it there fails now.
    // / 时间行已离开旧历法的 tick 空间：现在在旧历法列出它会失败。
    assert!(
        store
            .reorder_same_tick("story_days", 10, &[a.to_owned()])
            .is_err()
    );
    store.reorder_same_tick("cy", 720, &[a.to_owned()]).unwrap();

    // Unhiding flips the stored flag back without touching the time.
    // / 取消隐藏只把存储标志翻回，不改时间。
    assert!(store.set_event_time_hidden(a, true, 16).unwrap());
    assert!(store.event_time(a).unwrap().unwrap().hidden);
    assert!(store.set_event_time_hidden(a, false, 17).unwrap());
    let row = store.event_time(a).unwrap().unwrap();
    assert!(!row.hidden);
    assert_eq!(row.start_tick, 720);
}

/// Calendars without conversion are grouped: two calendars keep independent
/// tick spaces and both survive a reopen. / 无换算历法分组：两个历法各自独立的
/// tick 空间，重开后都保留。
#[test]
fn separate_calendars_keep_independent_tick_spaces() {
    let directory = TestDirectory::new();
    let root = directory.database();
    let mut store = Store::open(&root).unwrap();
    let [a, b, _] = seed_event_entities(&mut store);
    store
        .create_calendar("cy", "天元历", "Fixed", 10, 40, 1440, "天元", 2)
        .unwrap();
    store
        .set_event_time(a, "story_days", 10, None, "Day", "第十日", 0, false, 5)
        .unwrap();
    store
        .set_event_time(b, "cy", 10, None, "Minute", "1年1月1日 00:10", 0, false, 6)
        .unwrap();
    let times = store.event_times(false).unwrap();
    assert_eq!(times.len(), 2);
    let by_calendar = |id: &str| {
        times
            .iter()
            .find(|row| row.calendar_id == id)
            .unwrap()
            .start_tick
    };
    assert_eq!(by_calendar("story_days"), 10);
    assert_eq!(by_calendar("cy"), 10);
    assert_eq!(
        times
            .iter()
            .find(|row| row.calendar_id == "cy")
            .unwrap()
            .display_label,
        "1年1月1日 00:10"
    );

    // Reordering is scoped to one calendar; the other calendar's tick 10 is
    // unaffected. / 重排仅限一个历法，另一个历法的 tick 10 不受影响。
    assert!(store.reorder_same_tick("cy", 10, &[a.to_owned()]).is_err());
    store.reorder_same_tick("cy", 10, &[b.to_owned()]).unwrap();

    drop(store);
    let mut reopened = Store::open(&root).unwrap();
    assert_eq!(reopened.event_times(false).unwrap().len(), 2);
}

/// Structured checks report only what the data proves: deleted relation
/// endpoints, deleted link targets, invalid field JSON and mismatched event
/// rows; free-text/derived checks are listed as unknown.
/// / 结构化检查只报告数据能证明的问题：已删端点、已删链接目标、非法 JSON
/// 与事件行不匹配；自由文本/推导类检查列为未知。
#[test]
fn consistency_report_is_deterministic_and_honest_about_unknowns() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store
        .create_entity("p1", EntityKind::Person, "阿青", "doc-p1", 1)
        .unwrap();
    store
        .create_entity("p2", EntityKind::Person, "白露", "doc-p2", 1)
        .unwrap();
    store
        .create_entity("ev1", EntityKind::Event, "启程", "doc-ev1", 1)
        .unwrap();
    store
        .create_relation("r1", "friend", "p1", "p2", "", None, "", 2)
        .unwrap();
    store
        .set_event_time("ev1", "story_days", 5, None, "Day", "", 0, false, 3)
        .unwrap();

    let report = store.consistency_report().unwrap();
    assert!(report.issues.is_empty(), "clean data has no findings");
    assert_eq!(report.unknown.len(), 2, "two checks report unknown");
    assert!(report.unknown[0].starts_with("birth_after_event"));
    assert!(report.unknown[1].starts_with("prose_contradictions"));
    assert_eq!(store.relation_count().unwrap(), 1);
    assert!(store.relation_exists("r1").unwrap());

    // Deleted endpoint surfaces as a warning, and the relation row remains.
    // / 已删端点产生警告，关系行仍在。
    store.soft_delete_entity("p2", 4).unwrap();
    let report = store.consistency_report().unwrap();
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.issues[0].code, "relation_endpoint_deleted");
    assert_eq!(report.issues[0].relation_id.as_deref(), Some("r1"));
    assert_eq!(report.issues[0].severity, IssueSeverity::Warning);
    assert_eq!(
        store.relation_count().unwrap(),
        0,
        "hidden from projections"
    );
    assert!(store.relation_exists("r1").unwrap(), "but the row survives");

    // Invalid JSON in a field is an error with the owning entity.
    // / 字段非法 JSON 是错误，并带上所属词条。
    store
        .connection
        .execute(
            "INSERT INTO entity_field_values (entity_id, field_id, value_json)
             VALUES ('p1', 'person.identity', 'not json')",
            [],
        )
        .unwrap();
    let report = store.consistency_report().unwrap();
    let invalid = report
        .issues
        .iter()
        .find(|issue| issue.code == "field_value_invalid_json")
        .expect("invalid JSON reported");
    assert_eq!(invalid.severity, IssueSeverity::Error);
    assert_eq!(invalid.entity_id.as_deref(), Some("p1"));

    // Deleted entities stop contributing field findings: the report follows
    // active data only. / 已删词条不再产生字段结果：报告只覆盖活动数据。
    store.soft_delete_entity("p1", 5).unwrap();
    let report = store.consistency_report().unwrap();
    assert!(
        report
            .issues
            .iter()
            .all(|issue| issue.code != "field_value_invalid_json"),
        "deleted entities no longer contribute field findings"
    );

    // The report is stable across repeated runs. / 重复运行结果稳定。
    let first = store.consistency_report().unwrap();
    let second = store.consistency_report().unwrap();
    assert_eq!(first, second);
}

/// Migration fixtures for two older schema versions: a v11 project
/// (entities, links, annotations, chapters, images) and a v12 project
/// (relations and pins) both upgrade to v15 with their linked data intact,
/// and the pre-migration snapshot keeps the old schema.
/// / 两版旧迁移样本：v11（词条、链接、批注、章节、图片）与 v12（关系与图钉）
/// 都升级到 v15 且关联数据保留，迁移前快照保持旧 schema。
#[test]
fn migrates_version11_and_version12_fixtures_with_linked_data() {
    use super::{MIGRATIONS, migration_checksum};

    fn seed(connection: &Connection, target_version: i64) {
        for (version, sql) in MIGRATIONS.iter().take(target_version as usize) {
            connection.execute_batch(sql).unwrap();
            connection
                .execute(
                    "INSERT INTO lorea_schema_migrations (version, checksum) VALUES (?1, ?2)",
                    params![version, migration_checksum(sql)],
                )
                .unwrap();
        }
        connection
            .execute_batch(&format!("PRAGMA user_version = {target_version};"))
            .unwrap();
        // Shared fixture data present in both versions. / 两版共有的样本数据。
        connection
            .execute(
                "INSERT INTO projects (id, title, created_at, updated_at)
                 VALUES ('p', '旧项目', 1, 1)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO documents (id, revision, text) VALUES ('d1', 2, '阿青走进云城。')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO chapters (id, title, document_id, sort_order, created_at)
                 VALUES ('c1', '第一章', 'd1', 0, 1)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO documents (id, revision, text) VALUES ('intro-a', 0, '')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO documents (id, revision, text) VALUES ('intro-b', 0, '')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO entities (id, kind, name, intro_document_id, created_at, updated_at)
                 VALUES ('p1', 'Person', '阿青', 'intro-a', 2, 2)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO entities (id, kind, name, intro_document_id, created_at, updated_at)
                 VALUES ('p2', 'Person', '白露', 'intro-b', 2, 2)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO annotations
                    (id, document_id, anchor_id, body, resolved_at, created_at, updated_at)
                 VALUES ('a1', 'd1', 'anchor-1', '核对称谓', NULL, 3, 3)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO anchors
                    (id, document_id, revision, start_byte, end_byte, quote, prefix, suffix,
                     state, purpose)
                 VALUES ('anchor-1', 'd1', 2, 0, 18, '阿青走进云城。', '', '', 'Attached',
                         'Annotation')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO entity_links
                    (id, document_id, anchor_id, target_entity_id, origin, created_at)
                 VALUES ('link-1', 'd1', 'anchor-1', 'p1', 'Explicit', 4)",
                [],
            )
            .unwrap();
        if target_version >= 12 {
            connection
                .execute(
                    "INSERT INTO relations
                        (id, type_id, from_entity_id, to_entity_id, note, evidence_link_id,
                         evidence_quote, created_at, updated_at)
                     VALUES ('r1', 'friend', 'p1', 'p2', '旧关系', 'link-1', '阿青走进云城。', 5, 5)",
                    [],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO graph_pins (entity_id, x, y, updated_at)
                     VALUES ('p1', 10.0, -20.0, 5)",
                    [],
                )
                .unwrap();
        }
    }

    for target in [11, 12] {
        let directory = TestDirectory::new();
        {
            let connection = Connection::open(directory.database()).unwrap();
            seed(&connection, target);
        }
        let mut store = Store::open(directory.database()).unwrap();
        let version: i64 = store
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 15, "v{target} fixture upgrades to v15");
        let connection = Connection::open(directory.database()).unwrap();
        assert_eq!(store.chapters().unwrap().len(), 1);
        assert_eq!(store.entities(None).unwrap().len(), 2);
        let links = store.entity_links_for_document("d1").unwrap();
        assert_eq!(links.len(), 1, "explicit link preserved");
        assert_eq!(store.annotations("d1").unwrap().len(), 1);
        // New tables exist and hold only the seeded fixture rows.
        // / 新表存在，且只含样本行。
        assert_eq!(
            store.relations().unwrap().len(),
            if target == 12 { 1 } else { 0 }
        );
        assert!(store.event_times(false).unwrap().is_empty());
        assert_eq!(
            store.calendars().unwrap().len(),
            1,
            "seed relative calendar"
        );
        // The fixture's v12 relation and pin survive the v15 upgrade.
        // / v12 样本的关系与图钉在升级到 v15 后保留。
        if target == 12 {
            let relations = store.relations().unwrap();
            assert_eq!(relations[0].evidence_link_id.as_deref(), Some("link-1"));
            assert_eq!(store.graph_pins().unwrap().len(), 1);
        }
        // A verified pre-migration snapshot remains as a fallback copy.
        // / 迁移前快照作为可回退副本保留。
        let snapshot_versions: Vec<i64> = fs::read_dir(&directory.0)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains("pre-migration"))
            })
            .map(|path| {
                let snapshot = Connection::open(path).unwrap();
                snapshot
                    .pragma_query_value(None, "user_version", |row| row.get(0))
                    .unwrap()
            })
            .collect();
        assert_eq!(snapshot_versions, vec![target]);
        let _ = connection;
    }
}

#[test]
fn noisy_chapter_prose_hits_are_capped_and_totals_count_everything() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_project("p1", "Search").unwrap();
    store.create_chapter("c1", "第一章", "d1").unwrap();
    // One chapter with 26 occurrences of the query: 20 become hits, all 26
    // are counted. Lore and materials match too.
    // / 单章 26 处查询命中：20 条成为命中，总数统计全部 26 处；设定与素材
    // 同样命中。
    let text = "林舟继续赶路。".repeat(26);
    store
        .save(
            &PersistedDocument {
                id: "d1".into(),
                revision: 1,
                text,
                anchors: vec![],
            },
            ExpectedRevision::Exact(0),
        )
        .unwrap();
    store
        .create_entity("e1", EntityKind::Person, "林舟", "intro-1", 1)
        .unwrap();
    store
        .upsert_asset(&AssetRow {
            id: "asset-1".into(),
            sha256: "a".repeat(64),
            relative_path: "assets/aa/source.txt".into(),
            mime: "text/plain".into(),
            bytes: 10,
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
                title: "林舟笔记".into(),
                author: String::new(),
                source_url: String::new(),
                original_filename: "source.txt".into(),
                sha256: "a".repeat(64),
                parser_version: "lorea-import/1".into(),
                extraction_status: "committed".into(),
                active_extraction_id: Some("ex-1".into()),
                imported_at: 2,
                chunk_count: 1,
            },
            "ex-1",
            "[]",
            &[("char:0".into(), "正文之外提到林舟。".into())],
        )
        .unwrap();
    store
        .insert_excerpt(&ExcerptRow {
            id: "excerpt-1".into(),
            source_id: Some("source-1".into()),
            source_chunk_id: Some("source-1:chunk:0".into()),
            title: String::new(),
            text: "摘录里也有林舟。".into(),
            note: String::new(),
            created_at: 3,
            updated_at: 3,
        })
        .unwrap();

    let outcome = store
        .search_literal_outcome("林舟", SearchScope::All.to_filter(), Some("d1"), 100)
        .unwrap();
    let prose = outcome
        .hits
        .iter()
        .filter(|hit| hit.kind == "Prose")
        .count();
    assert_eq!(prose, 20, "per-chapter prose hits are capped");
    // Kinds stay grouped: after the capped prose section only lore and
    // materials remain. / 类型保持分组：正文节之后只剩设定与素材。
    let rest = &outcome.hits[prose..];
    assert!(
        rest.iter().all(|hit| hit.kind != "Prose"),
        "kinds stay grouped: {:?}",
        outcome
            .hits
            .iter()
            .map(|hit| hit.kind.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        rest.iter()
            .any(|hit| hit.kind == "Lore" && hit.entity_id.as_deref() == Some("e1")),
        "lore hit survives a noisy chapter: {rest:?}"
    );
    assert!(
        rest.iter().any(|hit| hit.kind == "Source"),
        "source hit survives: {rest:?}"
    );
    assert!(
        rest.iter().any(|hit| hit.kind == "Excerpt"),
        "excerpt hit survives: {rest:?}"
    );
    assert_eq!(outcome.totals.prose, 26, "totals count past the hit cap");
    assert_eq!(outcome.totals.lore, 1);
    assert_eq!(outcome.totals.materials, 2);
    // The hits-only path shares the same scan. / 仅命中路径与 outcome 共用扫描。
    let hits_only = store
        .search_literal_filtered("林舟", SearchScope::All.to_filter(), Some("d1"), 100)
        .unwrap();
    assert_eq!(hits_only, outcome.hits);
}

#[test]
fn prose_totals_stop_at_the_per_kind_cap() {
    let directory = TestDirectory::new();
    let mut store = Store::open(directory.database()).unwrap();
    store.create_project("p1", "Search").unwrap();
    store.create_chapter("c1", "第一章", "d1").unwrap();
    let text = "林舟".repeat(10_001);
    store
        .save(
            &PersistedDocument {
                id: "d1".into(),
                revision: 1,
                text,
                anchors: vec![],
            },
            ExpectedRevision::Exact(0),
        )
        .unwrap();
    let outcome = store
        .search_literal_outcome("林舟", SearchScope::All.to_filter(), Some("d1"), 100)
        .unwrap();
    // At the cap the total is a documented lower bound.
    // / 达到上限时总数是文档说明的下界。
    assert_eq!(outcome.totals.prose, 10_000);
    assert_eq!(outcome.totals.annotations, 0);
    assert_eq!(outcome.totals.lore, 0);
    assert_eq!(outcome.totals.materials, 0);
}
