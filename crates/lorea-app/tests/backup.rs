//! Complete backup/restore tests: SQLite snapshot + manifest + assets restore
//! into a new project, and hostile/truncated archives are refused without
//! touching existing projects. / 完整备份恢复测试：数据库快照、清单与资源恢复为
//! 新项目；恶意或截断归档被拒绝且不影响既有项目。

use std::path::PathBuf;

use lorea_app::backup::{create_backup, restore_backup};
use lorea_app::project;
use lorea_store::{AnnotationRow, ExpectedRevision, PersistedDocument, StoredAnchor};
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-backup-test-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn seeded_project(tag: &str) -> (PathBuf, PathBuf) {
    let parent = temp_dir(tag);
    let mut opened = project::create_project(&parent, "Backup Novel").expect("create project");
    opened
        .store
        .create_chapter("ch-1", "第一章", "doc-1")
        .unwrap();
    let anchor = StoredAnchor {
        id: "anchor-1".into(),
        document_id: "doc-1".into(),
        revision: 1,
        start_byte: 0,
        end_byte: 6,
        quote: "备份".into(),
        prefix: String::new(),
        suffix: "正文".into(),
        state: "Attached".into(),
        purpose: "Annotation".into(),
    };
    opened
        .store
        .save(
            &PersistedDocument {
                id: "doc-1".into(),
                revision: 1,
                text: "备份正文".into(),
                anchors: vec![anchor.clone()],
            },
            ExpectedRevision::Exact(0),
        )
        .unwrap();
    opened
        .store
        .save_annotation_bundle(
            "doc-1",
            1,
            &[anchor],
            &[AnnotationRow {
                id: "ann-1".into(),
                document_id: "doc-1".into(),
                anchor_id: "anchor-1".into(),
                body: "这段要保留".into(),
                color: "yellow".into(),
                resolved_at: None,
                created_at: 10,
                updated_at: 10,
            }],
            &[],
        )
        .unwrap();
    (parent, opened.paths.root.clone())
}

/// A complete backup restores into a new directory with prose, chapter order
/// and annotation content intact; the source project still opens.
/// / 完整备份恢复为新目录后正文、章节顺序与批注内容完好；源项目仍可打开。
#[test]
fn complete_backup_restores_into_a_new_project() {
    let (parent, root) = seeded_project("roundtrip");
    let (backup, source_id) = {
        let mut opened = project::open_project(&root).expect("reopen seeded project");
        opened.store.set_state("cursor:doc-1", "4").unwrap();
        let project_id = opened.manifest.project_id.clone();
        let backup = create_backup(&mut opened, None).expect("create backup");
        (backup, project_id)
    };
    assert_eq!(
        backup.extension().and_then(|value| value.to_str()),
        Some("lorea-backup")
    );

    let destination = temp_dir("restore-dest");
    let restored = restore_backup(&backup, &destination).expect("restore");
    assert!(
        restored
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".lorea")),
        "restored as a project directory: {restored:?}"
    );
    assert!(!destination.join(".lorea-restore").exists());
    let mut opened = project::open_project(&restored).expect("open restored project");
    assert_eq!(opened.manifest.project_id, source_id);
    let chapter = opened.store.chapters().unwrap().remove(0);
    assert_eq!(chapter.title, "第一章");
    let document = opened.store.load("doc-1").unwrap().expect("body");
    assert_eq!(document.text, "备份正文");
    assert_eq!(document.revision, 1);
    assert_eq!(document.anchors.len(), 1);
    let notes = opened.store.annotations("doc-1").unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].body, "这段要保留");
    assert_eq!(
        opened.store.get_state("cursor:doc-1").unwrap().as_deref(),
        Some("4"),
        "session hints travel in the snapshot"
    );
    drop(opened);

    // The source project is untouched. / 源项目不受影响。
    let mut reopened = project::open_project(&root).expect("source still opens");
    assert_eq!(
        reopened.store.load("doc-1").unwrap().unwrap().text,
        "备份正文"
    );

    drop(reopened);
    let _ = std::fs::remove_dir_all(parent);
    let _ = std::fs::remove_dir_all(destination);
}

/// A truncated archive is refused and leaves no published project.
/// / 截断归档被拒绝，不发布任何项目。
#[test]
fn truncated_backup_is_refused() {
    let (parent, root) = seeded_project("truncated");
    let backup = {
        let mut opened = project::open_project(&root).expect("open");
        create_backup(&mut opened, None).expect("backup")
    };
    let bytes = std::fs::read(&backup).unwrap();
    std::fs::write(&backup, &bytes[..bytes.len() / 2]).unwrap();
    let destination = temp_dir("truncated-dest");
    let error = restore_backup(&backup, &destination).expect_err("truncated refused");
    assert!(!error.to_string().is_empty());
    let published = std::fs::read_dir(&destination)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".lorea"))
        .count();
    assert_eq!(published, 0, "nothing was published");
    let _ = std::fs::remove_dir_all(parent);
    let _ = std::fs::remove_dir_all(destination);
}

/// Archive paths escaping the staging directory are refused before writing.
/// / 逃逸暂存目录的归档路径在写入前即被拒绝。
#[test]
fn traversal_entries_are_refused() {
    let parent = temp_dir("traversal-src");
    let archive = parent.join("evil.lorea-backup");
    {
        let file = std::fs::File::create(&archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("../escape.txt", options).unwrap();
        use std::io::Write as _;
        writer.write_all(b"escaped").unwrap();
        writer.finish().unwrap();
    }
    let destination = temp_dir("traversal-dest");
    let error = restore_backup(&archive, &destination).expect_err("traversal refused");
    assert!(
        error.to_string().contains("unsafe archive path"),
        "clear refusal: {error}"
    );
    assert!(!parent.join("escape.txt").exists());
    assert!(!destination.join("escape.txt").exists());
    for entry in std::fs::read_dir(&destination).unwrap().flatten() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lorea-restore"),
            "staging directory removed"
        );
    }
    let _ = std::fs::remove_dir_all(parent);
    let _ = std::fs::remove_dir_all(destination);
}
