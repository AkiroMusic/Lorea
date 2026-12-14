//! Project bootstrap per plan §5.1: `<name>.lorea/` directory layout, manifest,
//! single-writer lock and user-level recents config.
//!
//! / 计划 §5.1 的项目引导：`<name>.lorea/` 目录结构、manifest、单写者锁与用户级最近项目配置。

use std::fmt;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use lorea_store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// On-disk project format version this application writes and accepts.
/// / 本应用写入并接受的项目格式版本。
pub const FORMAT_VERSION: u64 = 1;

/// Application identity recorded in the project manifest.
/// / 写入 project manifest 的应用标识。
pub const CREATED_WITH: &str = concat!("lorea-app ", env!("CARGO_PKG_VERSION"));

/// Maximum number of recent project paths kept in the user config.
/// / 用户配置中保留的最近项目数量上限。
pub const RECENT_LIMIT: usize = 10;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Project bootstrap failures with user-presentable messages.
/// / 项目引导失败；消息可直接展示给用户。
#[derive(Debug)]
pub enum ProjectError {
    /// Underlying filesystem error.
    Io(std::io::Error),
    /// The requested project name cannot become a directory name.
    InvalidName(String),
    /// The target directory or lock file already exists.
    AlreadyExists(PathBuf),
    /// The directory does not look like a Lorea project.
    NotAProject(PathBuf),
    /// `project.json` is present but unreadable or malformed.
    Manifest(String),
    /// `project.json` was written by a newer format version.
    UnsupportedFormat(u64),
    /// Another running instance holds the project lock.
    Locked(PathBuf),
    /// SQLite layer failure.
    Store(lorea_store::StoreError),
    /// User config could not be persisted (non-fatal, recents are advisory).
    Config(String),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "filesystem error: {error}"),
            Self::InvalidName(name) => {
                write!(f, "invalid project name: {name:?}")
            }
            Self::AlreadyExists(path) => {
                write!(f, "already exists: {}", path.display())
            }
            Self::NotAProject(path) => write!(
                f,
                "not a Lorea project (missing project.json or database): {}",
                path.display()
            ),
            Self::Manifest(reason) => write!(f, "unreadable project.json: {reason}"),
            Self::UnsupportedFormat(version) => {
                write!(
                    f,
                    "project format version {version} is newer than this app (supported: {FORMAT_VERSION})"
                )
            }
            Self::Locked(path) => write!(
                f,
                "project is already open in another instance ({})",
                path.display()
            ),
            Self::Store(error) => write!(f, "database error: {error}"),
            Self::Config(reason) => write!(f, "config error: {reason}"),
        }
    }
}

impl std::error::Error for ProjectError {}

impl From<std::io::Error> for ProjectError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<lorea_store::StoreError> for ProjectError {
    fn from(error: lorea_store::StoreError) -> Self {
        Self::Store(error)
    }
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

/// Contents of `project.json`. Editable business data lives in the database.
/// / `project.json` 内容；可编辑业务信息以数据库为准。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectManifest {
    pub format_version: u64,
    pub project_id: String,
    pub created_with: String,
}

/// Well-known paths inside an opened project directory. `root` (and every
/// path derived from it) keeps the verbatim `\\?\` form `fs::canonicalize`
/// produced so lock, database and export operations never lose the verbatim
/// guarantees on long or unusual paths; user-facing text must go through
/// [`ProjectPaths::display`] instead.
/// / 已打开项目目录内的固定路径。`root`（及其派生路径）保留 canonicalize 产生的
/// `\\?\` verbatim 形式，长路径与特殊名称下锁、数据库与导出操作不失去 verbatim
/// 保证；面向用户的文本必须经过 [`ProjectPaths::display`]。
#[derive(Debug, Clone)]
pub struct ProjectPaths {
    /// The `<name>.lorea` root directory, verbatim form.
    /// / `<name>.lorea` 根目录，verbatim 形式。
    pub root: PathBuf,
    /// `<root>/data.sqlite3`.
    pub database: PathBuf,
    /// `<root>/project.lock`.
    pub lock: PathBuf,
    /// `<root>/exports`.
    pub exports: PathBuf,
}

impl ProjectPaths {
    /// The user-readable spelling of the root (verbatim prefix stripped).
    /// Display-only: never feed it back into filesystem operations.
    /// / 根目录的用户可读拼写（剥离 verbatim 前缀）。仅用于展示，不得回传给
    /// 文件系统操作。
    pub fn display(&self) -> String {
        display_path(&self.root)
    }
}

fn paths_for(root: &Path) -> ProjectPaths {
    ProjectPaths {
        root: root.to_path_buf(),
        database: root.join("data.sqlite3"),
        lock: root.join("project.lock"),
        exports: root.join("exports"),
    }
}

// ---------------------------------------------------------------------------
// Create / open
// ---------------------------------------------------------------------------

/// Validates a user-supplied project name: trimmed, nonempty, no path
/// separators or NUL, no leading dot.
/// 校验用户输入的项目名：去首尾空白、非空、无路径分隔符或 NUL、不以点开头。
pub fn validate_project_name(raw: &str) -> Result<String, ProjectError> {
    let name = raw.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'])
    {
        return Err(ProjectError::InvalidName(raw.to_owned()));
    }
    Ok(name.to_owned())
}

/// Creates `<parent>/<name>.lorea` with manifest, database and asset/backup
/// directories, returning the opened project. Creation is exclusive: an
/// existing path is refused before anything is written, and the single-writer
/// lock is taken before any content is initialized. A failed initialization
/// removes only the directory this call just created, never unrelated data.
/// 创建 `<parent>/<name>.lorea`（含 manifest、数据库与 assets/backups 目录）并返回已打开
/// 的项目。创建为独占操作：已存在的路径在写入任何内容前即被拒绝；写入内容前先取得
/// 单写者锁。初始化失败时仅清理本次独占创建的半成品目录，绝不触碰无关数据。
pub fn create_project(parent: &Path, raw_name: &str) -> Result<OpenedProject, ProjectError> {
    let name = validate_project_name(raw_name)?;
    // Canonicalize the parent (falling back to the raw input) so create and
    // open agree on one spelling of the same project, including recents.
    // / 规范化父目录（失败时用原值），让创建与打开对同一项目使用一致拼写，
    // 最近项目记录亦然。
    let parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    let root = parent.join(format!("{name}.lorea"));
    fs::create_dir_all(&parent)?;
    // Exclusive creation replaces the old exists()-then-create race: two
    // racing creators can never both populate the same directory.
    // / 独占创建取代 exists 再 mkdir 的竞态：并发创建不可能同时写入同一目录。
    if let Err(error) = fs::create_dir(&root) {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(ProjectError::AlreadyExists(root));
        }
        return Err(ProjectError::Io(error));
    }
    match initialize_new_project(&root, &name) {
        Ok(opened) => Ok(opened),
        Err(error) => {
            // The directory was created exclusively by this call and the lock
            // handle is already released by `initialize_new_project`, so
            // cleanup can only ever remove this half-initialized project.
            // / 目录为本次独占创建且锁已释放，清理只会移除本半成品项目。
            let _ = fs::remove_dir_all(&root);
            Err(error)
        }
    }
}

/// Writes the contents of a freshly created project directory under the held
/// single-writer lock. The lock is dropped explicitly on failure so the
/// caller's cleanup can remove the directory on Windows.
/// 在已持有的单写者锁下写入新项目内容；失败时显式释放锁，便于调用方清理目录。
fn initialize_new_project(root: &Path, title: &str) -> Result<OpenedProject, ProjectError> {
    let paths = paths_for(root);
    // Take the lock before writing any content: a racing second creator is
    // refused at `create_dir` already, and any other opener sees a locked,
    // incomplete project instead of a half-written one it might adopt.
    // / 先取锁再写内容：并发第二个创建在 create_dir 处已被拒绝。
    let lock = ProjectLock::acquire(&paths.lock)?;
    let built = (|| -> Result<(ProjectManifest, Store), ProjectError> {
        for dir in [
            paths.exports.clone(),
            root.join("assets"),
            root.join("backups"),
        ] {
            fs::create_dir_all(&dir)?;
        }
        let project_id = Uuid::new_v4().to_string();
        let manifest = ProjectManifest {
            format_version: FORMAT_VERSION,
            project_id: project_id.clone(),
            created_with: CREATED_WITH.to_owned(),
        };
        write_manifest(root, &manifest)?;

        let mut store = Store::open(&paths.database)?;
        store.create_project(&project_id, title)?;
        Ok((manifest, store))
    })();
    match built {
        Ok((manifest, store)) => Ok(OpenedProject {
            paths,
            manifest,
            store,
            _lock: lock,
        }),
        Err(error) => {
            // Release the lock file handle before the caller removes the
            // directory (Windows refuses removal while the file is open).
            // / 调用方删目录前先释放锁句柄（Windows 拒绝删除占用中的文件）。
            drop(lock);
            Err(error)
        }
    }
}

/// The user-readable spelling of a path: verbatim `\\?\` / `\\?\UNC\`
/// prefixes stripped. Display-only — the lossy conversion is acceptable for
/// text, never feed the result back into filesystem operations; the working
/// root stays verbatim.
/// / 路径的用户可读拼写：剥离 verbatim `\\?\` / `\\?\UNC\` 前缀。仅用于展示
/// ——有损转换对文本可接受，结果不得回传给文件系统操作；工作根保持 verbatim。
pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_string()
    }
}

/// The comparison key for recents entries: display spelling lowercased, so
/// drive-letter case and verbatim variants of one project collapse to one.
/// / 最近项目的比较键：展示拼写小写化，盘符大小写与 verbatim 变体归并为一。
pub fn recents_key(path: &str) -> String {
    let stripped = display_path(Path::new(path));
    stripped.to_lowercase()
}

/// Opens an existing `<name>.lorea` directory: validates the manifest,
/// refuses incomplete projects without creating anything, takes the
/// single-writer lock, then opens and identity-validates the database.
/// A missing database file never gets initialized here, and a database whose
/// project row is absent or disagrees with `project.json` is refused.
/// 打开已有 `<name>.lorea`：校验 manifest；缺库等不完整项目在创建任何内容前被拒绝；
/// 取得单写者锁后再打开并校验数据库。打开流程绝不创建数据库文件；库中无项目行或
/// ID 与 project.json 不一致时拒绝打开。
pub fn open_project(dir: &Path) -> Result<OpenedProject, ProjectError> {
    // The verbatim canonical form is the working root: lock, database and
    // export paths keep the `\\?\` guarantees; display goes through
    // `ProjectPaths::display`.
    // / verbatim 规范形式即工作根：锁、数据库与导出路径保留 `\\?\` 保证；
    // 展示走 `ProjectPaths::display`。
    let root = fs::canonicalize(dir)?;
    if !root.is_dir() {
        return Err(ProjectError::NotAProject(root));
    }
    let paths = paths_for(&root);
    let manifest = read_manifest(&root)?;
    // Opening never creates the database: an absent file means an incomplete
    // project, not a new one. / 打开绝不创建数据库：缺库即不完整项目。
    if !paths.database.exists() {
        return Err(ProjectError::NotAProject(root));
    }
    let lock = ProjectLock::acquire(&paths.lock)?;
    let mut store = Store::open(&paths.database)?;
    validate_database_identity(&mut store, &manifest)?;
    Ok(OpenedProject {
        paths,
        manifest,
        store,
        _lock: lock,
    })
}

/// Checks that the database carries a project row and its ID matches
/// `project.json`; a mismatch means the folder mixes files from different
/// projects and must never be edited.
/// 校验数据库含项目行且 ID 与 project.json 一致；不一致意味着目录混入了不同项目
/// 的文件，绝不可编辑。
fn validate_database_identity(
    store: &mut Store,
    manifest: &ProjectManifest,
) -> Result<(), ProjectError> {
    let row = store.project()?.ok_or_else(|| {
        ProjectError::Store(StoreError::InvalidDocument(
            "project database has no project row; the .lorea folder is incomplete".into(),
        ))
    })?;
    if row.id != manifest.project_id {
        return Err(ProjectError::Store(StoreError::InvalidDocument(format!(
            "database project id {:?} does not match project.json id {:?}",
            row.id, manifest.project_id
        ))));
    }
    Ok(())
}

fn write_manifest(root: &Path, manifest: &ProjectManifest) -> Result<(), ProjectError> {
    let path = root.join("project.json");
    let json = serde_json::to_string_pretty(manifest)
        .map_err(|error| ProjectError::Manifest(error.to_string()))?;
    let mut file = fs::File::create(&path)?;
    file.write_all(json.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

/// Reads and validates `<dir>/project.json`.
/// 读取并校验 `<dir>/project.json`。
pub fn read_manifest(dir: &Path) -> Result<ProjectManifest, ProjectError> {
    let path = dir.join("project.json");
    let bytes = fs::read(&path).map_err(|_| ProjectError::NotAProject(dir.to_path_buf()))?;
    let manifest: ProjectManifest = serde_json::from_slice(&bytes)
        .map_err(|error| ProjectError::Manifest(error.to_string()))?;
    if manifest.format_version > FORMAT_VERSION {
        return Err(ProjectError::UnsupportedFormat(manifest.format_version));
    }
    if manifest.format_version < FORMAT_VERSION {
        return Err(ProjectError::Manifest(format!(
            "format version {} is below the supported version {FORMAT_VERSION}",
            manifest.format_version
        )));
    }
    if manifest.project_id.is_empty() {
        return Err(ProjectError::Manifest("project_id is empty".to_owned()));
    }
    Ok(manifest)
}

// ---------------------------------------------------------------------------
// Single-writer lock
// ---------------------------------------------------------------------------

/// Exclusive lock on `<project>/project.lock`, held by an open file handle so
/// the OS releases it even after a crash.
/// `<project>/project.lock` 上的独占锁；由打开的文件句柄持有，崩溃后由操作系统自动释放。
#[derive(Debug)]
pub struct ProjectLock {
    _file: fs::File,
}

impl ProjectLock {
    /// Takes an exclusive, non-blocking lock. Fails with [`ProjectError::Locked`]
    /// when another instance holds it; the existing file is left untouched.
    /// 获取非阻塞独占锁；被其他实例占用时报错，且不破坏已有内容。
    pub fn acquire(path: &Path) -> Result<Self, ProjectError> {
        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .read(true)
            .truncate(false)
            .open(path)?;
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => Ok(Self { _file: file }),
            Err(fs4::TryLockError::WouldBlock) => Err(ProjectError::Locked(path.to_path_buf())),
            Err(fs4::TryLockError::Error(error)) => Err(ProjectError::Io(error)),
        }
    }
}

// ---------------------------------------------------------------------------
// Opened project
// ---------------------------------------------------------------------------

/// A fully opened project: validated manifest, held lock and open database.
/// The lock releases when this value is dropped.
/// 完整打开的项目：已校验 manifest、已持有锁、数据库已打开。Drop 时释放锁。
pub struct OpenedProject {
    pub paths: ProjectPaths,
    pub manifest: ProjectManifest,
    pub store: Store,
    _lock: ProjectLock,
}

impl OpenedProject {
    /// The directory title (the folder name without the `.lorea` suffix) used
    /// as the initial database title at creation time.
    /// / 创建时写入数据库的初始标题（目录名去掉 `.lorea` 后缀）。
    pub fn display_name(&self) -> String {
        self.paths
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.strip_suffix(".lorea").unwrap_or(name).to_owned())
            .unwrap_or_else(|| "Untitled".to_owned())
    }
}

impl fmt::Debug for OpenedProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedProject")
            .field("root", &self.paths.root)
            .field("project_id", &self.manifest.project_id)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// User config (recents + window size)
// ---------------------------------------------------------------------------

/// User-level config stored outside any project; only recents and window
/// geometry, never document content.
/// / 存放在项目之外的用户配置；仅最近项目与窗口尺寸，不含任何正文。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AppConfig {
    /// Most-recent-first project directory paths, deduplicated, capped.
    pub recent_projects: Vec<String>,
    /// Last known window size in logical pixels `(width, height)`.
    pub window_size: Option<[f32; 2]>,
    /// Prose typography preferences (§3.2); `None` keeps the defaults.
    /// / 正文排版偏好（§3.2）；None 表示使用默认值。
    pub typography: Option<Typography>,
    /// UI theme spelling: `"light"` (paper) or `"dark"`. Anything else falls
    /// back to light. / 界面主题拼写："light"（纸张浅色）或 "dark"；其他值回落浅色。
    pub theme_mode: Option<String>,
}

/// Prose typography (plan §3.2): body 18–22 dp, line height 1.7–1.9, content
/// width 680–820 dp. Out-of-range values clamp to the ranges.
/// / 正文排版（计划 §3.2）：正文 18–22dp、行高 1.7–1.9、正文宽 680–820dp，
/// 越界值 clamp 回区间。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Typography {
    pub font_size: f32,
    pub line_height: f32,
    pub content_width: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            font_size: 20.0,
            line_height: 1.8,
            content_width: 800.0,
        }
    }
}

impl Typography {
    /// Clamps every field into its §3.2 range.
    /// / 把每个字段 clamp 回 §3.2 区间。
    pub fn clamped(mut self) -> Self {
        self.font_size = self.font_size.clamp(18.0, 22.0);
        self.line_height = self.line_height.clamp(1.7, 1.9);
        self.content_width = self.content_width.clamp(680.0, 820.0);
        self
    }
}

/// `%APPDATA%/lorea/config.json` on Windows, `~/.config/lorea/config.json`
/// elsewhere. Tests may point `LOREA_CONFIG_PATH` at a scratch file so they
/// never touch the real user config.
/// / Windows 下为 `%APPDATA%/lorea/config.json`，其他平台回退到 `~/.config/lorea`。
/// 测试可通过 `LOREA_CONFIG_PATH` 指向临时文件，避免触碰真实用户配置。
pub fn config_path() -> PathBuf {
    if let Ok(path) = std::env::var("LOREA_CONFIG_PATH")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    let base = if cfg!(target_os = "windows") {
        std::env::var("APPDATA")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|home| PathBuf::from(home).join(".config"))
            })
            .unwrap_or_else(|| PathBuf::from("."))
    };
    base.join("lorea").join("config.json")
}

/// Loads the user config leniently: missing file or parse failure returns the
/// default and never overwrites the file here.
/// 宽松加载用户配置：文件缺失或解析失败时返回默认值，不在此处覆写文件。
pub fn load_config() -> AppConfig {
    match fs::read(config_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

/// Persists the user config; failures are reported but never fatal.
/// 持久化用户配置；失败仅上报，不致命。
pub fn save_config(config: &AppConfig) -> Result<(), ProjectError> {
    let json = serde_json::to_string_pretty(config)
        .map_err(|error| ProjectError::Config(error.to_string()))?;
    atomic_write(&config_path(), json.as_bytes())
}

/// Writes `contents` to `path` so a crash mid-write can never corrupt the
/// destination: a sibling `.<filename>.tmp` file is written and flushed in the
/// same directory first, then renamed over `path`. On Windows `fs::rename`
/// replaces an existing destination (MoveFileEx with
/// MOVEFILE_REPLACE_EXISTING), so the rename is the atomic commit; a failed
/// rename removes the leftover temporary file best-effort.
/// / 原子写入 `path`：先在同目录写好并 flush 兄弟临时文件 `.<filename>.tmp`，
/// 再 rename 覆盖目标，写一半崩溃不会损坏原文件。Windows 的 `fs::rename` 会
/// 替换已存在的目标（MoveFileEx + MOVEFILE_REPLACE_EXISTING），rename 即原子
/// 提交；rename 失败时尽力删除残留临时文件。
pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), ProjectError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| ProjectError::Config(error.to_string()))?;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ProjectError::Config(format!("invalid config path: {}", path.display())))?;
    let temporary = path.with_file_name(format!(".{name}.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    written.map_err(|error| {
        // Best-effort cleanup; the destination is untouched either way.
        // / 尽力清理；无论成败目标文件都未被破坏。
        let _ = fs::remove_file(&temporary);
        ProjectError::Config(error.to_string())
    })
}

/// Moves `path` to the front of the recents list, deduplicating and capping.
/// Entries are stored in display spelling; dedup compares via [`recents_key`]
/// so case or verbatim variants of one project collapse to a single entry.
/// 将 path 置于最近列表首位，去重并截断。条目以展示拼写存储；去重经
/// [`recents_key`] 比较，大小写或 verbatim 变体归并为一条。
pub fn push_recent(config: &mut AppConfig, path: &Path) {
    let entry = display_path(path);
    let key = recents_key(&entry);
    config
        .recent_projects
        .retain(|item| recents_key(item) != key);
    config.recent_projects.insert(0, entry);
    config.recent_projects.truncate(RECENT_LIMIT);
}

#[cfg(test)]
mod typography_tests {
    use super::{AppConfig, Typography};
    use crate::theme::PaperTheme;

    #[test]
    fn clamped_keeps_in_range_values_and_fixes_outliers() {
        let default = Typography::default();
        assert_eq!(
            default,
            Typography::clamped(default),
            "defaults are in range"
        );
        let fixed = Typography::clamped(Typography {
            font_size: 30.0,
            line_height: 1.2,
            content_width: 400.0,
        });
        assert_eq!(
            fixed,
            Typography {
                font_size: 22.0,
                line_height: 1.7,
                content_width: 680.0,
            }
        );
        let fixed_low = Typography::clamped(Typography {
            font_size: 10.0,
            line_height: 3.0,
            content_width: 2000.0,
        });
        assert_eq!(
            fixed_low,
            Typography {
                font_size: 18.0,
                line_height: 1.9,
                content_width: 820.0,
            }
        );
    }

    #[test]
    fn config_roundtrips_typography_and_theme() {
        let json = serde_json::json!({
            "recent_projects": [],
            "typography": {"font_size": 21.0, "line_height": 1.9, "content_width": 760.0},
            "theme_mode": "dark"
        });
        let config: AppConfig = serde_json::from_value(json).unwrap();
        assert_eq!(
            config.typography,
            Some(Typography {
                font_size: 21.0,
                line_height: 1.9,
                content_width: 760.0
            })
        );
        assert_eq!(
            PaperTheme::from_config(config.theme_mode.as_deref()),
            PaperTheme::Dark
        );
        // Old configs without the new fields still load.
        // / 旧配置缺少新字段时同样可加载。
        let legacy: AppConfig = serde_json::from_str("{\"recent_projects\":[]}").unwrap();
        assert_eq!(legacy.typography, None);
        assert_eq!(
            PaperTheme::from_config(legacy.theme_mode.as_deref()),
            PaperTheme::Light
        );
    }
}
