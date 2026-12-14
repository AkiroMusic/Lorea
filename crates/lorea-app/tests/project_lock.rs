//! Project bootstrap + single-writer lock behavior (plan §5.1, task item 2).
//! No GUI: exercises `lorea_app::project` directly against temp directories.
//!
//! / 项目引导与单写者锁；不涉及 GUI，直接在临时目录上验证。

use std::fs;
use std::path::PathBuf;

use lorea_app::project::{self, AppConfig, ProjectError, push_recent, validate_project_name};

/// Creates a unique temp parent directory for one test.
/// / 为单个测试创建唯一的临时父目录。
fn temp_parent(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorea-app-test-{tag}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp parent");
    dir
}

/// Serializes tests that flip the process-global `LOREA_CONFIG_PATH`: parallel
/// tests would otherwise race each other's config path.
/// / 串行化改写进程全局 `LOREA_CONFIG_PATH` 的测试：否则并行测试会互相抢夺
/// 配置路径。
static CONFIG_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Holds the config-env lock for one test; tolerates a poisoned mutex left by
/// a panicked sibling.
/// / 为单个测试持有配置环境锁；容忍兄弟测试 panic 留下的毒锁。
fn config_env_guard() -> std::sync::MutexGuard<'static, ()> {
    CONFIG_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Project bootstrap: creates the directory layout, manifest, database and a
/// project row whose title matches the directory name.
/// / 引导：目录结构、manifest、数据库与项目行齐备。
#[test]
fn create_project_writes_layout_manifest_and_store() {
    let parent = temp_parent("create");
    let mut opened = project::create_project(&parent, "My Novel").expect("create project");

    let root = opened.paths.root.clone();
    assert!(root.join("project.json").is_file(), "manifest written");
    assert!(root.join("data.sqlite3").is_file(), "database written");
    assert!(root.join("assets").is_dir(), "assets dir created");
    assert!(root.join("backups").is_dir(), "backups dir created");
    assert!(root.join("exports").is_dir(), "exports dir created");

    let manifest = project::read_manifest(&root).expect("manifest readable");
    assert_eq!(manifest.format_version, 1, "format version is 1");
    assert!(!manifest.project_id.is_empty(), "project_id present");
    assert!(
        manifest.created_with.starts_with("lorea-app"),
        "created_with"
    );

    let row = opened.store.project().expect("project query").expect("row");
    assert_eq!(row.title, "My Novel", "database title is authoritative");
    assert_eq!(row.id, manifest.project_id, "IDs agree");

    drop(opened);
    let _ = fs::remove_dir_all(&parent);
}

/// Invalid project names are rejected before touching the filesystem.
/// / 非法项目名在触碰文件系统前被拒绝。
#[test]
fn invalid_project_names_are_rejected() {
    for bad in ["", "   ", ".", "..", "a/b", "a\\b", "a:b", ".hidden"] {
        assert!(
            matches!(
                validate_project_name(bad),
                Err(ProjectError::InvalidName(_))
            ),
            "name {bad:?} must be rejected"
        );
    }
    assert_eq!(validate_project_name("  spaced  ").unwrap(), "spaced");
}

/// Opening a directory without `project.json` fails with NotAProject.
/// / 缺少 project.json 的目录按 NotAProject 拒绝。
#[test]
fn open_rejects_non_project_directories() {
    let parent = temp_parent("notproject");
    let plain = parent.join("plain");
    fs::create_dir_all(&plain).unwrap();
    match project::open_project(&plain) {
        Err(ProjectError::NotAProject(_)) => {}
        other => panic!("expected NotAProject, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&parent);
}

/// The single-writer lock: a second open while the first holds the lock fails
/// with a clear error; after release (drop), reopening succeeds.
/// / 单写者锁：第二个实例报错且不破坏现场；释放后可重新打开。
#[test]
fn second_lock_attempt_fails_then_reopens_after_release() {
    let parent = temp_parent("lock");
    let first = project::create_project(&parent, "Novel").expect("first open");
    let root = first.paths.root.clone();
    let first_project_id = first.manifest.project_id.clone();

    match project::open_project(&root) {
        Err(ProjectError::Locked(path)) => {
            assert!(path.ends_with("project.lock"), "error names the lock file");
        }
        other => panic!("expected Locked, got {other:?}"),
    }
    // The failed open must not corrupt anything.
    assert!(root.join("project.json").is_file());
    assert!(root.join("data.sqlite3").is_file());

    // A08: the refused second instance leaves the first one fully usable —
    // it keeps writing while the rival has been turned away.
    // / A08：被拒绝的第二实例不影响首实例——对手被拒后首实例继续正常写入。
    let mut first = first;
    first
        .store
        .create_chapter("still-mine", "第一章", "doc-still-mine")
        .expect("first instance keeps writing after the refused rival");
    assert_eq!(first.store.chapters().unwrap().len(), 1);

    // Crash-safety contract: the lock lives in the OS handle, so dropping the
    // owner releases it without any explicit unlock step.
    drop(first);
    let reopened = project::open_project(&root).expect("reopen after release");
    assert_eq!(reopened.manifest.project_id, first_project_id);

    drop(reopened);
    let _ = fs::remove_dir_all(&parent);
}

/// An existing lock file is not treated as permanent occupancy: acquiring
/// works even when a stale lock file is present on disk.
/// / 既有 lock 文件不代表永久占用；磁盘上残留的 lock 文件不影响再次获取。
#[test]
fn stale_lock_file_does_not_block() {
    let parent = temp_parent("stale");
    let opened = project::create_project(&parent, "Novel").expect("create");
    let root = opened.paths.root.clone();
    drop(opened); // Lock released; the file itself stays on disk.

    assert!(root.join("project.lock").is_file(), "lock file remains");
    let again = project::open_project(&root).expect("stale file does not block");
    drop(again);
    let _ = fs::remove_dir_all(&parent);
}

/// Recents config: load is lenient, push dedupes and caps the list.
/// / 最近项目配置：读取宽松，push 去重并截断。
#[test]
fn recents_push_dedupes_and_caps() {
    let mut config = AppConfig::default();
    for i in 0..15 {
        push_recent(&mut config, &PathBuf::from(format!("C:/proj/{i}.lorea")));
    }
    assert_eq!(config.recent_projects.len(), 10, "capped at the limit");
    push_recent(&mut config, &PathBuf::from("C:/proj/14.lorea"));
    assert_eq!(
        config.recent_projects.first().map(String::as_str),
        Some("C:/proj/14.lorea"),
        "most recent first"
    );
    assert_eq!(
        config
            .recent_projects
            .iter()
            .filter(|p| *p == "C:/proj/14.lorea")
            .count(),
        1,
        "deduplicated"
    );
}

/// Exclusive creation: a second create with the same name is refused at the
/// directory level and never touches the existing project.
/// / 独占创建：同名第二次创建在目录层即被拒绝，绝不触碰已有项目。
#[test]
fn create_is_exclusive_and_preserves_the_existing_project() {
    let parent = temp_parent("exclusive");
    let first = project::create_project(&parent, "Novel").expect("first create");
    let root = first.paths.root.clone();
    let first_id = first.manifest.project_id.clone();

    match project::create_project(&parent, "Novel") {
        Err(ProjectError::AlreadyExists(path)) => {
            assert!(path.ends_with("Novel.lorea"), "error names the taken root");
        }
        other => panic!("expected AlreadyExists, got {other:?}"),
    }

    // The refused create must leave the first project fully intact.
    // / 被拒绝的创建必须保持首个项目完好。
    assert_eq!(
        project::read_manifest(&root).unwrap().project_id,
        first_id,
        "manifest untouched"
    );
    drop(first);
    let reopened = project::open_project(&root).expect("reopen intact project");
    assert_eq!(reopened.manifest.project_id, first_id);

    drop(reopened);
    let _ = fs::remove_dir_all(&parent);
}

/// Opening never creates a missing database: the incomplete project is
/// refused and the absent data file stays absent.
/// / 打开绝不创建缺失数据库：不完整项目被拒绝，缺失数据文件保持缺失。
#[test]
fn open_refuses_missing_database_without_creating_it() {
    let parent = temp_parent("missingdb");
    let opened = project::create_project(&parent, "Novel").expect("create");
    let root = opened.paths.root.clone();
    drop(opened);

    fs::remove_file(root.join("data.sqlite3")).unwrap();
    // WAL siblings must not fake a database into existence on reopen.
    // / 残留 WAL 附属文件不能让重开误判数据库存在。
    let _ = fs::remove_file(root.join("data.sqlite3-wal"));
    let _ = fs::remove_file(root.join("data.sqlite3-shm"));

    match project::open_project(&root) {
        Err(ProjectError::NotAProject(_)) => {}
        other => panic!("expected NotAProject, got {other:?}"),
    }
    assert!(
        !root.join("data.sqlite3").exists(),
        "open must not create the database"
    );

    let _ = fs::remove_dir_all(&parent);
}

/// A database without any project row (schema-only file) is refused instead
/// of being adopted as the folder's project.
/// / 无项目行的数据库（仅建表的文件）被拒绝，而不是被当作该目录的项目收编。
#[test]
fn open_refuses_database_without_project_row() {
    let parent = temp_parent("norow");
    let root = {
        let opened = project::create_project(&parent, "Novel").expect("create");
        opened.paths.root.clone()
        // The drop at the end of the block releases the lock.
        // / 块尾 drop 释放锁。
    };

    fs::remove_file(root.join("data.sqlite3")).unwrap();
    let schema_only =
        lorea_store::Store::open(root.join("data.sqlite3")).expect("fresh schema-only database");
    drop(schema_only);

    match project::open_project(&root) {
        Err(ProjectError::Store(_)) => {}
        other => panic!("expected Store identity error, got {other:?}"),
    }

    let _ = fs::remove_dir_all(&parent);
}

/// A manifest whose project_id disagrees with the database row is refused:
/// the folder mixes files from different projects and must not be opened.
/// / manifest 的 project_id 与数据库项目行不一致时拒绝打开：目录混入了不同项目
/// 的文件，不可进入编辑。
#[test]
fn open_refuses_manifest_database_id_mismatch() {
    let parent = temp_parent("idmismatch");
    let opened = project::create_project(&parent, "Novel").expect("create");
    let root = opened.paths.root.clone();
    let database_id = opened.manifest.project_id.clone();
    drop(opened);

    let mut manifest = project::read_manifest(&root).unwrap();
    manifest.project_id = uuid::Uuid::new_v4().to_string();
    let json = serde_json::to_string_pretty(&manifest).unwrap();
    fs::write(root.join("project.json"), json).unwrap();

    match project::open_project(&root) {
        Err(ProjectError::Store(_)) => {}
        other => panic!("expected Store identity error, got {other:?}"),
    }
    // The refusal changed nothing: the database still holds the original row.
    // / 拒绝未改动任何数据：数据库仍保留原项目行。
    {
        let mut store = lorea_store::Store::open(root.join("data.sqlite3")).unwrap();
        assert_eq!(store.project().unwrap().expect("row").id, database_id);
    }

    let _ = fs::remove_dir_all(&parent);
}

/// The working root keeps the verbatim `\?\` form `fs::canonicalize`
/// produced, so lock, database and export paths never lose the verbatim
/// guarantees; only the display spelling strips the prefix.
/// / 工作根保留 canonicalize 产生的 \?\ verbatim 形式，锁、数据库与导出路径
/// 不失去 verbatim 保证；仅展示用拼写剥离前缀。
#[test]
fn verbatim_root_preserved_for_fs_display_stripped() {
    let parent = temp_parent("verbatim");
    let opened = project::create_project(&parent, "Verbatim").expect("create");
    let root = opened.paths.root.clone();
    drop(opened);

    let reopened = project::open_project(&root).expect("reopen");
    assert!(
        reopened
            .paths
            .root
            .as_os_str()
            .to_string_lossy()
            .starts_with(r"\\?\"),
        "working root stays verbatim: {}",
        reopened.paths.root.display()
    );
    let display = reopened.paths.display();
    assert!(
        !display.contains(r"\\?\"),
        "display spelling strips the prefix: {display}"
    );
    assert!(display.to_lowercase().contains("verbatim.lorea"));

    let _ = fs::remove_dir_all(&parent);
}

/// Recents deduplication is case-insensitive and prefix-normalized, so the
/// same project opened through different spellings keeps one entry.
/// / 最近项目去重不区分大小写并规范化前缀：同一项目的不同拼法只保留一条。
#[test]
fn recents_dedupe_is_case_and_prefix_insensitive() {
    let mut config = AppConfig::default();
    push_recent(&mut config, &PathBuf::from(r"C:\Proj\Lorea.lorea"));
    push_recent(&mut config, &PathBuf::from(r"\\?\c:\proj\Lorea.lorea"));
    assert_eq!(config.recent_projects.len(), 1, "case-insensitive dedupe");
    push_recent(&mut config, &PathBuf::from(r"c:\proj\LOREA.lorea"));
    assert_eq!(
        config.recent_projects.len(),
        1,
        "stored spelling stays the first-inserted one"
    );
}

/// Creating and later re-opening the same project push the identical recents
/// spelling, so the launcher never shows one project twice.
/// / 创建与随后打开同一项目写入完全相同的最近项目拼写，启动器不会重复展示。
#[test]
fn create_and_open_agree_on_recents_spelling() {
    let _config_env = config_env_guard();
    let scratch = temp_parent("recents-config");
    unsafe {
        std::env::set_var("LOREA_CONFIG_PATH", scratch.join("config.json"));
    }
    let parent = temp_parent("spelling");

    let created_root = {
        let opened = project::create_project(&parent, "Spelling").expect("create");
        let mut config = project::load_config();
        project::push_recent(&mut config, &opened.paths.root);
        project::save_config(&config).expect("save");
        drop(opened);
        project::load_config().recent_projects[0].clone()
    };

    let reopened = project::open_project(&parent.join("Spelling.lorea")).expect("open");
    let mut config = project::load_config();
    project::push_recent(&mut config, &reopened.paths.root);
    assert_eq!(
        config.recent_projects[0], created_root,
        "create and open agree on one spelling"
    );
    assert_eq!(config.recent_projects.len(), 1);

    unsafe {
        std::env::remove_var("LOREA_CONFIG_PATH");
    }
    let _ = fs::remove_dir_all(&parent);
    let _ = fs::remove_dir_all(scratch);
}

/// Config persistence is atomic: a second save replaces the first payload,
/// overwriting an existing file works, and no `.<name>.tmp` residue is left
/// in the config directory. / 配置持久化为原子操作：第二次保存覆盖第一次内容，
/// 覆盖已存在文件亦可用，配置目录不残留 `.<name>.tmp` 临时文件。
#[test]
fn save_config_writes_atomically_without_temp_residue() {
    let _config_env = config_env_guard();
    let scratch = temp_parent("atomic-config");
    unsafe {
        std::env::set_var("LOREA_CONFIG_PATH", scratch.join("config.json"));
    }
    let first = AppConfig {
        recent_projects: vec!["C:/proj/one.lorea".into()],
        ..AppConfig::default()
    };
    project::save_config(&first).expect("first save");
    assert!(scratch.join("config.json").is_file(), "config written");

    let second = AppConfig {
        recent_projects: vec!["C:/proj/two.lorea".into(), "C:/proj/three.lorea".into()],
        ..AppConfig::default()
    };
    project::save_config(&second).expect("second save overwrites the existing file");
    let loaded = project::load_config();
    assert_eq!(
        loaded.recent_projects, second.recent_projects,
        "the second payload is the persisted one"
    );
    let leftovers: Vec<String> = std::fs::read_dir(&scratch)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        leftovers,
        vec!["config.json".to_owned()],
        "no .config.json.tmp residue: {leftovers:?}"
    );

    unsafe {
        std::env::remove_var("LOREA_CONFIG_PATH");
    }
    let _ = fs::remove_dir_all(&scratch);
}
