//! Complete backup/restore tests: SQLite snapshot + manifest + assets restore
//! into a new project, and hostile/truncated archives are refused without
//! touching existing projects. / 完整备份恢复测试：数据库快照、清单与资源恢复为
//! 新项目；恶意或截断归档被拒绝且不影响既有项目。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement as _, Point, Render,
    Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, base::Root, div, px, size,
};
use uuid::Uuid;

use lorea_app::backup::{create_backup, restore_backup};
use lorea_app::project;
use lorea_app::workspace::Workbench;
use lorea_store::{AnnotationRow, ExpectedRevision, PersistedDocument, StoredAnchor};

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

// ---------------------------------------------------------------------------
// Daily backup policy: first modification arms the day's backup
// ---------------------------------------------------------------------------

/// One test window holding a workbench over a temp project, mirroring the
/// fixture used by the save-failure lifecycle tests.
/// / 持有工作台的测试窗口；结构与 save-failure 生命周期测试的挂具一致。
struct DailyBackupFixture {
    workbench: Entity<Workbench>,
}

impl Render for DailyBackupFixture {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.workbench.clone())
    }
}

fn open_test_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (gpui_kit::AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(900.), px(700.)),
        };
        let (window, content) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            build,
        )
        .expect("open test window");
        let root = window.downcast::<Root>().expect("Base Root");
        (root.into(), content)
    })
}

/// Mounts a workbench over a freshly created (empty) project for the daily
/// backup policy test. / 在全新空项目上挂载工作台，供每日备份策略测试。
fn mount_daily_backup_workbench(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::AnyWindowHandle,
    Entity<Workbench>,
    PathBuf,
    PathBuf,
) {
    let parent = temp_dir("daily");
    let opened = project::create_project(&parent, "Daily Backup Novel").expect("create project");
    let root = opened.paths.root.clone();
    // The autosave tick can drive a window render after `run_until_parked`;
    // components read the global theme, so seed it like the app bootstrap
    // (gpui_kit::init registers the theme registry, then the paper theme).
    // / run_until_parked 后自动保存节拍可能驱动窗口渲染，组件读取全局主题；
    // 这里按应用引导先 gpui_kit::init 注册主题注册表，再注入纸张主题。
    cx.update(|cx| {
        gpui_kit::init(cx);
        lorea_app::theme::apply_paper_theme(lorea_app::theme::PaperTheme::Light, cx);
    });
    let (_handle, fixture) = open_test_window(cx, |window, cx| {
        let workbench = Workbench::start(window, cx, opened);
        cx.new(|_| DailyBackupFixture { workbench })
    });
    let workbench = fixture.read_with(cx, |fixture, _| fixture.workbench.clone());
    (_handle, workbench, root, parent)
}

/// Names of the automatic backup archives currently in `<root>/backups`.
/// / `<root>/backups` 中当前自动备份归档的文件名。
fn backup_archives(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root.join("backups"))
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| name.starts_with("backup-") && name.ends_with(".lorea-backup"))
        .collect();
    names.sort();
    names
}

/// The daily backup policy: with no recorded modification the hourly cadence
/// does not create the day's backup; once a modification is ~2 minutes old
/// the archive for today appears exactly once, even when the check runs
/// repeatedly. / 每日备份策略：未记录修改时，每小时节拍不会创建当日备份；
/// 修改满约 2 分钟后当日归档恰好出现一次，重复调用亦然。
#[gpui_kit::test]
fn daily_backup_fires_after_first_modification(cx: &mut TestAppContext) {
    let (_handle, workbench, root, parent) = mount_daily_backup_workbench(cx);
    let today = chrono::Utc::now().format("%Y%m%d").to_string();

    // (a) No modification recorded: within the hour the check is a no-op.
    // / 未记录修改：一小时内检查为空操作。
    workbench.update(cx, |wb, cx| wb.maybe_daily_backup(cx, None));
    cx.run_until_parked();
    assert!(
        backup_archives(&root).is_empty(),
        "hourly cadence alone must not create the day's backup"
    );

    // (b) A modification ~2 minutes old fires the day's backup exactly once,
    // even across repeated checks. / 修改满约 2 分钟后触发当日备份，恰好一次；
    // 重复调用亦然。
    let modified_at = Instant::now()
        .checked_sub(Duration::from_secs(150))
        .expect("monotonic clock is older than the 2-minute window");
    workbench.update(cx, |wb, cx| wb.maybe_daily_backup(cx, Some(modified_at)));
    cx.run_until_parked();
    let archives = backup_archives(&root);
    assert_eq!(
        archives.len(),
        1,
        "exactly one backup archive exists: {archives:?}"
    );
    assert!(
        archives[0].starts_with(&format!("backup-{today}")),
        "the archive is today's: {}",
        archives[0]
    );

    workbench.update(cx, |wb, cx| wb.maybe_daily_backup(cx, Some(modified_at)));
    cx.run_until_parked();
    assert_eq!(
        backup_archives(&root).len(),
        1,
        "repeated checks never duplicate the day's backup"
    );

    let _ = std::fs::remove_dir_all(parent);
}
