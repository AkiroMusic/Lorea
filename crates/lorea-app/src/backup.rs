//! Complete project backup and restore (plan §12): `.lorea-backup` is a ZIP
//! containing a manifest, a WAL-consistent SQLite snapshot (online backup API,
//! never a file copy of the live database) and every referenced immutable
//! asset, with per-entry SHA-256. Restore validates limits, paths, hashes and
//! database integrity, then publishes a NEW project directory — the active
//! project is never overwritten. `/ 完整项目备份与恢复（计划 §12）：ZIP 内含
//! manifest、WAL 一致数据库快照（在线备份，不复制活动库文件）及全部被引用
//! 不可变资源，逐项 SHA-256；恢复先校验限额、路径、哈希与数据库完整性，再
//! 发布新项目目录，绝不覆盖当前项目。

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use gpui_kit::{
    AppContext as _, Context, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;
use zip::write::SimpleFileOptions;

use crate::project::{OpenedProject, ProjectManifest};
use crate::workspace::Workbench;

/// Backup container format version. / 备份容器格式版本。
pub const BACKUP_FORMAT_VERSION: u32 = 1;
/// Automatic backups kept in the project (plan §7.4: latest seven).
/// / 项目内自动保留的备份数（计划 §7.4：最近七份）。
pub const BACKUP_RETENTION: usize = 7;
/// Restore limits: a hostile archive must not exhaust memory or disk.
/// / 恢复限额：恶意归档不得耗尽内存或磁盘。
const MAX_ENTRIES: usize = 100_000;
const MAX_ENTRY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug)]
pub enum BackupError {
    Io(std::io::Error),
    Zip(String),
    Store(String),
    Invalid(String),
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "backup IO failed: {error}"),
            Self::Zip(reason) => write!(f, "backup archive failed: {reason}"),
            Self::Store(reason) => write!(f, "backup database failed: {reason}"),
            Self::Invalid(reason) => write!(f, "backup rejected: {reason}"),
        }
    }
}

impl std::error::Error for BackupError {}

impl From<std::io::Error> for BackupError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<zip::result::ZipError> for BackupError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error.to_string())
    }
}

impl From<lorea_store::StoreError> for BackupError {
    fn from(error: lorea_store::StoreError) -> Self {
        Self::Store(error.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ManifestEntry {
    path: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupManifest {
    format_version: u32,
    app_version: String,
    project_id: String,
    project_title: String,
    created_at: String,
    entries: Vec<ManifestEntry>,
}

/// Creates a complete backup of `project`. With `destination` the archive is
/// written there (same-volume `.partial` then rename); otherwise it lands in
/// `<project>/backups/`. The caller must have flushed every dirty document.
/// `/ 创建完整备份；destination 为空时写入项目 backups；调用方必须已保存全部
/// 脏文档。
pub fn create_backup(
    project: &mut OpenedProject,
    destination: Option<&Path>,
) -> Result<PathBuf, BackupError> {
    let fallback_title = project.display_name();
    project.store.verify_integrity()?;
    let target_dir = destination
        .map(Path::to_path_buf)
        .unwrap_or_else(|| project.paths.root.join("backups"));
    fs::create_dir_all(&target_dir)?;

    let staging = std::env::temp_dir().join(format!("lorea-backup-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    let result = write_backup(
        &mut project.store,
        &project.paths.root,
        &project.manifest.project_id,
        &fallback_title,
        &target_dir,
        &staging,
    );
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Creates the daily backup with its own database connection so the integrity
/// scan, snapshot, hashing and zip all run off the main thread; the project's
/// live connection stays with the open project.
/// / 每日备份使用独立数据库连接创建：完整性扫描、快照、哈希与压缩全部在主线程
/// 之外执行；活动连接仍由已打开项目持有。
fn create_daily_backup(
    database: &Path,
    root: &Path,
    project_id: &str,
    fallback_title: &str,
) -> Result<PathBuf, BackupError> {
    let mut store = lorea_store::Store::open(database)?;
    store.verify_integrity()?;
    let target_dir = root.join("backups");
    fs::create_dir_all(&target_dir)?;

    let staging = std::env::temp_dir().join(format!("lorea-backup-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    let result = write_backup(
        &mut store,
        root,
        project_id,
        fallback_title,
        &target_dir,
        &staging,
    );
    let _ = fs::remove_dir_all(&staging);
    result
}

fn write_backup(
    store: &mut lorea_store::Store,
    root: &Path,
    project_id: &str,
    fallback_title: &str,
    target_dir: &Path,
    staging: &Path,
) -> Result<PathBuf, BackupError> {
    let snapshot = staging.join("data.sqlite3");
    store.backup_to(&snapshot)?;
    // Verify the snapshot itself before it enters an archive.
    // / 快照入归档前先自检。
    {
        let mut snapshot_store = lorea_store::Store::open(&snapshot)?;
        snapshot_store.verify_integrity()?;
        let row = snapshot_store.project()?;
        if row.as_ref().map(|row| row.id.as_str()) != Some(project_id) {
            return Err(BackupError::Invalid(
                "snapshot project identity does not match the manifest".into(),
            ));
        }
    }

    let timestamp = Utc::now().format("%Y%m%d-%H%M%S");
    let final_path = target_dir.join(format!("backup-{timestamp}.lorea-backup"));
    let partial = target_dir.join(format!(".backup-{}.partial", Uuid::new_v4()));
    let file = File::create(&partial)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut entries = Vec::new();
    for relative in source_files(root)? {
        let path = root.join(&relative);
        let (bytes, sha256) = hash_file(&path)?;
        let name = relative.replace('\\', "/");
        writer.start_file(name.clone(), options)?;
        let mut source = File::open(&path)?;
        std::io::copy(&mut source, &mut writer)?;
        entries.push(ManifestEntry {
            path: name,
            bytes,
            sha256,
        });
    }
    // The live snapshot is outside the project tree; add it explicitly.
    // / 活动快照在项目树之外，单独加入。
    let snapshot_bytes = fs::metadata(&snapshot)?.len();
    let snapshot_hash = hash_file(&snapshot)?.1;
    writer.start_file("data.sqlite3", options)?;
    let mut source = File::open(&snapshot)?;
    std::io::copy(&mut source, &mut writer)?;
    entries.push(ManifestEntry {
        path: "data.sqlite3".into(),
        bytes: snapshot_bytes,
        sha256: snapshot_hash,
    });

    let title = store
        .project()?
        .map(|row| row.title)
        .unwrap_or_else(|| fallback_title.to_owned());
    let manifest = BackupManifest {
        format_version: BACKUP_FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        project_id: project_id.to_owned(),
        project_title: title,
        created_at: Utc::now().format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        entries,
    };
    writer.start_file("manifest.json", options)?;
    writer.write_all(
        serde_json::to_string_pretty(&manifest)
            .map_err(|error| BackupError::Invalid(error.to_string()))?
            .as_bytes(),
    )?;
    let file = writer.finish()?;
    file.sync_all()?;
    drop(file);

    // Publish atomically: only a finished archive gets the final name.
    // / 原子发布：只有完整归档才获得最终文件名。
    fs::rename(&partial, &final_path)?;
    if destination_is_project_backups(target_dir, root) {
        prune_backups(target_dir, BACKUP_RETENTION);
    }
    Ok(final_path)
}

/// Project files that belong in a backup: manifest, the (separately added)
/// database and every immutable asset. Caches, exports, locks, recovery
/// temporaries and existing backups are excluded. `/ 备份包含 manifest、数据库
/// （单独加入）与全部不可变资源；排除缓存、导出、锁、恢复临时文件与旧备份。
fn source_files(root: &Path) -> Result<Vec<String>, BackupError> {
    let mut files = vec!["project.json".to_owned()];
    let assets = root.join("assets");
    if assets.is_dir() {
        collect_files(&assets, Path::new("assets"), &mut files)?;
    }
    Ok(files)
}

fn collect_files(root: &Path, relative: &Path, files: &mut Vec<String>) -> Result<(), BackupError> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let child_relative = relative.join(&name);
        if file_type.is_symlink() {
            return Err(BackupError::Invalid(format!(
                "project assets contain a symlink: {}",
                child_relative.display()
            )));
        }
        if file_type.is_dir() {
            collect_files(&entry.path(), &child_relative, files)?;
        } else if file_type.is_file() {
            files.push(child_relative.to_string_lossy().into_owned());
        }
    }
    Ok(())
}

fn destination_is_project_backups(target: &Path, root: &Path) -> bool {
    let backups = root.join("backups");
    target == backups
}

fn prune_backups(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("backup-") && name.ends_with(".lorea-backup"))
        })
        .collect();
    backups.sort();
    let remove = backups.len().saturating_sub(keep);
    for path in backups.into_iter().take(remove) {
        let _ = fs::remove_file(path);
    }
}

fn hash_file(path: &Path) -> Result<(u64, String), BackupError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    Ok((total, format!("{:x}", hasher.finalize())))
}

/// Restores an archive into a NEW directory under `destination_parent`.
/// Every entry, hash, database check and path is validated first; on any
/// failure the staging directory is removed and existing projects are
/// untouched. `/ 在 destination_parent 下恢复为新目录；先校验全部条目、哈希、
/// 数据库与路径；失败删除暂存目录，既有项目不受影响。
pub fn restore_backup(archive: &Path, destination_parent: &Path) -> Result<PathBuf, BackupError> {
    let file = File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)?;
    if zip.len() > MAX_ENTRIES {
        return Err(BackupError::Invalid(format!(
            "archive has {} entries (limit {MAX_ENTRIES})",
            zip.len()
        )));
    }
    fs::create_dir_all(destination_parent)?;
    let staging = destination_parent.join(format!(".lorea-restore-{}", Uuid::new_v4()));
    fs::create_dir(&staging)?;
    let result = extract_and_publish(&mut zip, &staging, destination_parent);
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn extract_and_publish(
    zip: &mut zip::ZipArchive<File>,
    staging: &Path,
    destination_parent: &Path,
) -> Result<PathBuf, BackupError> {
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let Some(relative) = entry.enclosed_name() else {
            return Err(BackupError::Invalid(format!(
                "unsafe archive path: {}",
                entry.name()
            )));
        };
        if entry.is_dir() {
            fs::create_dir_all(staging.join(&relative))?;
            continue;
        }
        validate_relative(&relative, entry.name())?;
        let key = relative.to_string_lossy().to_lowercase();
        if !names.insert(key) {
            return Err(BackupError::Invalid(format!(
                "duplicate archive path: {}",
                entry.name()
            )));
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(BackupError::Invalid(format!(
                "symlink entry refused: {}",
                entry.name()
            )));
        }
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(BackupError::Invalid(format!(
                "entry too large: {}",
                entry.name()
            )));
        }
        total = total.saturating_add(entry.size());
        if total > MAX_TOTAL_BYTES {
            return Err(BackupError::Invalid(
                "archive exceeds the total extraction limit".into(),
            ));
        }
        let target = staging.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create(&target)?;
        std::io::copy(&mut entry, &mut file)?;
    }

    let manifest_raw = fs::read_to_string(staging.join("manifest.json"))?;
    let manifest: BackupManifest = serde_json::from_str(&manifest_raw)
        .map_err(|error| BackupError::Invalid(format!("manifest: {error}")))?;
    if manifest.format_version > BACKUP_FORMAT_VERSION {
        return Err(BackupError::Invalid(format!(
            "backup format {} is newer than supported {BACKUP_FORMAT_VERSION}",
            manifest.format_version
        )));
    }
    let mut expected = HashSet::new();
    for entry in &manifest.entries {
        let relative = Path::new(&entry.path);
        validate_relative(relative, &entry.path)?;
        expected.insert(entry.path.to_lowercase());
        let path = staging.join(relative);
        let metadata = fs::metadata(&path)
            .map_err(|_| BackupError::Invalid(format!("manifest entry missing: {}", entry.path)))?;
        if metadata.len() != entry.bytes {
            return Err(BackupError::Invalid(format!(
                "size mismatch for {}",
                entry.path
            )));
        }
        let (bytes, sha256) = hash_file(&path)?;
        if bytes != entry.bytes || sha256 != entry.sha256 {
            return Err(BackupError::Invalid(format!(
                "hash mismatch for {}",
                entry.path
            )));
        }
    }
    // No unlisted payloads: a backup contains exactly what its manifest says.
    // / 不允许清单外负载：备份内容必须与 manifest 完全一致。
    for name in &names {
        if name == "manifest.json" {
            continue;
        }
        if !expected.contains(name) {
            return Err(BackupError::Invalid(format!(
                "unlisted archive entry: {name}"
            )));
        }
    }
    for required in ["project.json", "data.sqlite3"] {
        if !staging.join(required).is_file() {
            return Err(BackupError::Invalid(format!(
                "backup is missing {required}"
            )));
        }
    }

    let manifest_project: ProjectManifest =
        serde_json::from_str(&fs::read_to_string(staging.join("project.json"))?)
            .map_err(|error| BackupError::Invalid(format!("project.json: {error}")))?;
    if manifest_project.project_id != manifest.project_id {
        return Err(BackupError::Invalid(
            "project.json identity does not match the backup manifest".into(),
        ));
    }
    {
        let mut store = lorea_store::Store::open(staging.join("data.sqlite3"))?;
        store.verify_integrity()?;
        let row = store.project()?;
        if row.as_ref().map(|row| row.id.as_str()) != Some(manifest.project_id.as_str()) {
            return Err(BackupError::Invalid(
                "database project identity does not match the backup manifest".into(),
            ));
        }
    }

    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let base = sanitize_project_name(&manifest.project_title);
    let mut final_path = destination_parent.join(format!("{base} 恢复 {stamp}.lorea"));
    let mut suffix = 0_u32;
    while final_path.exists() {
        suffix += 1;
        final_path = destination_parent.join(format!("{base} 恢复 {stamp}-{suffix}.lorea"));
    }
    fs::rename(staging, &final_path)?;
    Ok(final_path)
}

fn validate_relative(relative: &Path, raw: &str) -> Result<(), BackupError> {
    if raw.contains('\\') || raw.contains(':') {
        return Err(BackupError::Invalid(format!("unsafe archive path: {raw}")));
    }
    if relative.as_os_str().is_empty() {
        return Err(BackupError::Invalid("empty archive path".into()));
    }
    for component in relative.components() {
        match component {
            Component::Normal(_) => {}
            _ => {
                return Err(BackupError::Invalid(format!("unsafe archive path: {raw}")));
            }
        }
    }
    Ok(())
}

fn sanitize_project_name(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|character| {
            if character.is_control() || "/\\:*?\"<>|".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']).to_owned();
    if cleaned.is_empty() {
        "Restored".to_owned()
    } else {
        cleaned
    }
}

// ---------------------------------------------------------------------------
// Backup file management (list / batch delete)
// ---------------------------------------------------------------------------

/// One project backup archive on disk. / 磁盘上的一份项目备份归档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
}

impl BackupEntry {
    /// Human-readable size for the manager list. / 管理列表使用的可读大小。
    pub fn size_label(&self) -> String {
        let mb = self.bytes as f64 / (1024.0 * 1024.0);
        if mb >= 1.0 {
            format!("{mb:.1} MB")
        } else {
            format!("{:.0} KB", (self.bytes as f64 / 1024.0).max(1.0))
        }
    }
}

/// Lists `backups/backup-*.lorea-backup`, newest first. A missing folder is an
/// empty list, not an error. / 列出 `backups/backup-*.lorea-backup`，最新在前；
/// 目录不存在视为空列表而非错误。
pub fn project_backups(project: &OpenedProject) -> Result<Vec<BackupEntry>, BackupError> {
    let dir = project.paths.root.join("backups");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut rows = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("backup-") && name.ends_with(".lorea-backup")) {
            continue;
        }
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        rows.push(BackupEntry {
            path: entry.path(),
            name,
            bytes: metadata.len(),
        });
    }
    // The filename timestamp sorts chronologically. / 文件名时间戳可按时间排序。
    rows.sort_by(|left, right| right.name.cmp(&left.name));
    Ok(rows)
}

/// Deletes one archive after proving it sits directly inside this project's
/// `backups/` directory and matches the backup naming pattern. Other files are
/// never touched. / 删除前确认文件直接位于本项目 `backups/` 且符合备份命名；
/// 绝不触碰其他文件。
pub fn delete_project_backup(project: &OpenedProject, archive: &Path) -> Result<(), BackupError> {
    let backups = project.paths.root.join("backups");
    let backups = backups
        .canonicalize()
        .map_err(|error| BackupError::Invalid(format!("backups folder: {error}")))?;
    let parent = archive
        .parent()
        .ok_or_else(|| BackupError::Invalid("backup has no parent".into()))?;
    let parent = parent
        .canonicalize()
        .map_err(|error| BackupError::Invalid(format!("backup folder: {error}")))?;
    if parent != backups {
        return Err(BackupError::Invalid(
            "backup is outside this project's backups folder".into(),
        ));
    }
    let name = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| BackupError::Invalid("backup name is not UTF-8".into()))?;
    if !(name.starts_with("backup-") && name.ends_with(".lorea-backup")) {
        return Err(BackupError::Invalid(format!(
            "not a Lorea backup archive: {name}"
        )));
    }
    fs::remove_file(archive)?;
    Ok(())
}

/// Keeps the newest `keep` project backups, deleting older ones. Returns the
/// number removed. / 保留最新的 keep 份项目备份并删除较旧的，返回删除数量。
pub fn prune_project_backups(project: &OpenedProject, keep: usize) -> Result<usize, BackupError> {
    let rows = project_backups(project)?;
    let mut removed = 0;
    for entry in rows.into_iter().skip(keep) {
        delete_project_backup(project, &entry.path)?;
        removed += 1;
    }
    Ok(removed)
}

// ---------------------------------------------------------------------------
// Workbench integration
// ---------------------------------------------------------------------------

/// Selection state for the backup manager dialog. / 备份管理对话框的选择状态。
struct BackupManagerState {
    entries: Vec<BackupEntry>,
    selected: HashSet<String>,
}

/// Reloads the manager list from disk and drops vanished selections.
/// / 从磁盘重载管理列表，并清理已不存在的选择。
fn refresh_backup_manager(
    state: &gpui_kit::Entity<BackupManagerState>,
    workbench: &gpui_kit::Entity<Workbench>,
    cx: &mut gpui_kit::App,
) {
    let entries = project_backups(&workbench.read(cx).project).unwrap_or_default();
    state.update(cx, |state, cx| {
        state.entries = entries;
        let live: HashSet<&str> = state
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        state.selected.retain(|name| live.contains(name.as_str()));
        cx.notify();
    });
}

impl Workbench {
    /// Manual backup (toolbar): flush, then write into the project's backups.
    /// / 手动备份（工具栏）：先保存，再写入项目 backups。
    pub fn backup_now(&mut self, cx: &mut Context<Self>) {
        self.flush_all(cx);
        if self.has_unsaved_changes() {
            self.set_status_message("保存未完成，未创建备份 / Save pending; backup refused", cx);
            return;
        }
        match create_backup(&mut self.project, None) {
            Ok(path) => self.set_status_message(
                format!(
                    "备份已创建 / Backup created: {}",
                    crate::project::display_path(&path)
                ),
                cx,
            ),
            Err(error) => self.set_status_message(format!("备份失败 / Backup failed: {error}"), cx),
        }
    }

    /// Opens the backup manager: list every archive with size, select several
    /// and delete them, or keep only the newest 7 with one click. Deleting a
    /// backup never touches the project, sources or assets.
    /// / 打开备份管理：列出每份归档与体积，可多选删除，或一键只留最新 7 份。
    /// 删除备份绝不影响项目、来源与资源。
    pub fn open_backup_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = project_backups(&self.project).unwrap_or_default();
        let state = cx.new(|_| BackupManagerState {
            entries,
            selected: HashSet::new(),
        });
        let workbench = cx.entity();
        window.open_dialog(cx, move |dialog, _window, _cx| {
            let state = state.clone();
            let workbench = workbench.clone();
            dialog
                .title("备份管理 / Backup manager")
                .w(px(560.))
                .content({
                    let state = state.clone();
                    move |content, _, cx| {
                        let snapshot = state.read(cx);
                        let total = snapshot.entries.len();
                        let selected = snapshot.selected.len();
                        let total_bytes: u64 = snapshot.entries.iter().map(|entry| entry.bytes).sum();
                        let rows = snapshot.entries.clone();
                        let mut list = div()
                            .id("backup-manager-list")
                            .v_flex()
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .gap_1();
                        if rows.is_empty() {
                            list = list.child(
                                div()
                                    .py_3()
                                    .text_size(px(12.))
                                    .child("暂无项目备份 / No project backups"),
                            );
                        }
                        for entry in rows {
                            let id = entry.name.clone();
                            let checked = snapshot.selected.contains(&id);
                            let toggle_state = state.clone();
                            let toggle_id = id.clone();
                            list = list.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .p_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        Button::new(format!("backup-manager-toggle-{id}"))
                                            .ghost()
                                            .xsmall()
                                            .label(if checked { "☑" } else { "☐" })
                                            .on_click(move |_, _, cx| {
                                                toggle_state.update(cx, |state, cx| {
                                                    if !state.selected.remove(&toggle_id) {
                                                        state.selected.insert(toggle_id.clone());
                                                    }
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.))
                                            .child(entry.name.clone())
                                            .child(
                                                div()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(entry.size_label()),
                                            ),
                                    ),
                            );
                        }
                        let select_all = state.clone();
                        let clear_selection = state.clone();
                        let delete_selected = state.clone();
                        let workbench_delete = workbench.clone();
                        let retain_recent = state.clone();
                        let workbench_retain = workbench.clone();
                        content
                            .v_flex()
                            .gap_2()
                            .text_size(px(12.))
                            .child(crate::ui_blocks::note_block(
                                &cx.theme().clone(),
                                format!(
                                    "共 {total} 份，合计 {:.1} MB，已选 {selected} 份。删除只移除归档文件，不影响当前项目 / Removing archives never touches the project.",
                                    total_bytes as f64 / (1024.0 * 1024.0)
                                ),
                            ))
                            .child(list)
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        Button::new("backup-manager-select-all")
                                            .ghost()
                                            .xsmall()
                                            .label("全选")
                                            .on_click(move |_, _, cx| {
                                                select_all.update(cx, |state, cx| {
                                                    state.selected = state
                                                        .entries
                                                        .iter()
                                                        .map(|entry| entry.name.clone())
                                                        .collect();
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("backup-manager-clear-selection")
                                            .ghost()
                                            .xsmall()
                                            .label("清除选择")
                                            .on_click(move |_, _, cx| {
                                                clear_selection.update(cx, |state, cx| {
                                                    state.selected.clear();
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("backup-manager-retain")
                                            .ghost()
                                            .xsmall()
                                            .label("只留最近 7 份")
                                            .on_click(move |_, _, cx| {
                                                let outcome = workbench_retain.update(cx, |this, _| {
                                                    prune_project_backups(&this.project, BACKUP_RETENTION)
                                                });
                                                refresh_backup_manager(&retain_recent, &workbench_retain, cx);
                                                workbench_retain.update(cx, |this, cx| {
                                                    this.status_message = match outcome {
                                                        Ok(removed) => format!(
                                                            "已删除 {removed} 份旧备份 / Removed {removed} old backups"
                                                        ),
                                                        Err(error) => format!(
                                                            "删除备份失败 / Delete backups failed: {error}"
                                                        ),
                                                    };
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new("backup-manager-delete")
                                            .ghost()
                                            .xsmall()
                                            .label("删除选中")
                                            .on_click(move |_, _, cx| {
                                                let paths: Vec<PathBuf> = {
                                                    let state = delete_selected.read(cx);
                                                    state
                                                        .entries
                                                        .iter()
                                                        .filter(|entry| {
                                                            state.selected.contains(&entry.name)
                                                        })
                                                        .map(|entry| entry.path.clone())
                                                        .collect()
                                                };
                                                let outcome = workbench_delete.update(cx, |this, _| {
                                                    let mut removed = 0;
                                                    let mut first_error = None;
                                                    for path in &paths {
                                                        match delete_project_backup(&this.project, path) {
                                                            Ok(()) => removed += 1,
                                                            Err(error) => {
                                                                if first_error.is_none() {
                                                                    first_error = Some(error.to_string());
                                                                }
                                                            }
                                                        }
                                                    }
                                                    (removed, first_error)
                                                });
                                                refresh_backup_manager(&delete_selected, &workbench_delete, cx);
                                                workbench_delete.update(cx, |this, cx| {
                                                    this.status_message = match outcome {
                                                        (removed, None) => format!(
                                                            "已删除 {removed} 份备份 / Removed {removed} backups"
                                                        ),
                                                        (removed, Some(error)) => format!(
                                                            "已删除 {removed} 份；部分失败 / partial: {error}"
                                                        ),
                                                    };
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            )
                    }
                })
                .footer(
                    div().h_flex().justify_end().child(
                        Button::new("backup-manager-close")
                            .label("关闭 / Close")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    /// Backup to a user-chosen folder (dialog flow). / 备份到用户选择的文件夹。
    pub fn backup_to_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择备份文件夹 / Choose a backup folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match selection.await {
                Ok(Ok(Some(paths))) => paths.first().cloned(),
                _ => None,
            };
            if let Some(dir) = picked {
                let _ = this.update(cx, |this, cx| {
                    this.flush_all(cx);
                    if this.has_unsaved_changes() {
                        this.set_status_message(
                            "保存未完成，未创建备份 / Save pending; backup refused",
                            cx,
                        );
                        return;
                    }
                    match create_backup(&mut this.project, Some(&dir)) {
                        Ok(path) => this.set_status_message(
                            format!(
                                "备份已创建 / Backup created: {}",
                                crate::project::display_path(&path)
                            ),
                            cx,
                        ),
                        Err(error) => this
                            .set_status_message(format!("备份失败 / Backup failed: {error}"), cx),
                    }
                });
            }
        })
        .detach();
        let _ = window;
    }

    /// Creates at most one backup per UTC day. The hourly cadence stays as
    /// the fallback check, and the day's backup fires ~2 minutes after the
    /// session's first text modification so short sessions still get one; the
    /// one-shot modification trigger is consumed as soon as a check runs, so
    /// the autosave tick never rescans the folder at 10 Hz. A failed backup
    /// is surfaced, never silent. The archive is written on the background
    /// executor with a second store connection, so the main thread only
    /// receives the outcome.
    /// / 每个 UTC 日至多一份备份。每小时一次的旧节拍保留为兜底检查，且当日备份
    /// 在会话首次正文修改约 2 分钟后触发，短会话也有备份；修改触发为一次性，
    /// 检查执行后立即消费，自动保存节拍不会以 10Hz 反复扫描目录。失败明确
    /// 提示。归档在后台执行器上用第二连接写出，主线程只接收结果。
    pub fn maybe_daily_backup(
        &mut self,
        cx: &mut Context<Self>,
        first_modification: Option<std::time::Instant>,
    ) {
        let hourly_due = self.last_backup_check.elapsed() >= std::time::Duration::from_secs(3600);
        // The day's backup fires ~2 minutes after the first modification so
        // short sessions still get one; / 当日备份在首次修改约 2 分钟后触发，
        // 短会话也有备份；
        let modification_due = first_modification
            .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(120));
        if !hourly_due && !modification_due {
            return;
        }
        self.last_backup_check = std::time::Instant::now();
        if self.has_unsaved_changes() {
            // Keep the trigger armed so the next tick retries once autosave
            // has caught up. / 保留触发状态，等自动保存跟上后下一拍重试。
            return;
        }
        // Consume the one-shot trigger before scanning: whatever this check
        // finds (day already backed up, or the archive gets scheduled now),
        // the modification path has nothing left to repeat next tick.
        // / 扫描前消费一次性触发：无论本次检查结果如何（当日已有备份，或归档
        // 即将写入），修改路径下一拍都无需再触发。
        self.session_first_modification = None;
        let backups = self.project.paths.root.join("backups");
        let today = Utc::now().format("%Y%m%d").to_string();
        let has_today = fs::read_dir(&backups)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok())
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("backup-{today}"))
            });
        if has_today {
            return;
        }
        let database = self.project.paths.database.clone();
        let root = self.project.paths.root.clone();
        let project_id = self.project.manifest.project_id.clone();
        let fallback_title = self.project.display_name();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    create_daily_backup(&database, &root, &project_id, &fallback_title)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.set_status_message(
                        format!("每日备份失败 / Daily backup failed: {error}"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_listing_and_batch_delete_stay_inside_project() {
        let parent = std::env::temp_dir().join(format!(
            "lorea-backup-manager-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&parent).unwrap();
        let project = crate::project::create_project(&parent, "Backup manager").unwrap();
        let backups = project.paths.root.join("backups");
        fs::create_dir_all(&backups).unwrap();
        let older = backups.join("backup-20260101-000000.lorea-backup");
        let newer = backups.join("backup-20260102-000000.lorea-backup");
        let unrelated = backups.join("notes.txt");
        fs::write(&older, b"older").unwrap();
        fs::write(&newer, b"newer").unwrap();
        fs::write(&unrelated, b"keep").unwrap();

        let rows = project_backups(&project).unwrap();
        assert_eq!(rows.len(), 2, "only backup archives are listed: {rows:?}");
        assert_eq!(rows[0].name, "backup-20260102-000000.lorea-backup");
        assert_eq!(rows[1].name, "backup-20260101-000000.lorea-backup");

        // A path outside `backups/` is refused even if it looks like an
        // archive. / 即使是备份命名，`backups/` 之外的路径也会被拒绝。
        let outside = project
            .paths
            .root
            .join("backup-20260103-000000.lorea-backup");
        fs::write(&outside, b"outside").unwrap();
        assert!(delete_project_backup(&project, &outside).is_err());
        assert!(outside.exists(), "outside file untouched");

        delete_project_backup(&project, &newer).unwrap();
        assert!(!newer.exists());
        assert!(older.exists());
        assert!(unrelated.exists(), "unrelated file untouched");

        let third = backups.join("backup-20260103-000000.lorea-backup");
        let fourth = backups.join("backup-20260104-000000.lorea-backup");
        fs::write(&third, b"third").unwrap();
        fs::write(&fourth, b"fourth").unwrap();
        let removed = prune_project_backups(&project, 1).unwrap();
        assert_eq!(removed, 2, "keep only the newest archive");
        assert!(fourth.exists());
        assert!(!third.exists());
        assert!(!older.exists());
        assert!(unrelated.exists());

        drop(project);
        let _ = std::fs::remove_dir_all(parent);
    }
}
