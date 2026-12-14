//! Crash-recovery snapshots. Dirty buffers are mirrored into `recovery/`
//! inside the project, so an abnormal exit loses at most one snapshot interval
//! instead of the session since the last database commit. Files are written
//! atomically, removed after a real commit, and never silently overwrite the
//! database: on open, newer snapshots surface in a dialog for the author to
//! preview, restore or discard.
//! / 崩溃恢复快照。脏缓冲镜像到项目内 `recovery/` 目录，异常退出最多损失一个
//! 快照间隔而非上次提交后的全部会话。文件原子写入、提交成功后删除，且绝不静默
//! 覆盖数据库：打开项目时发现更新的快照，弹窗交由作者预览、恢复或丢弃。

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use lorea_store::Store;

/// Snapshot cadence while a document stays dirty. / 文档保持脏态时的快照间隔。
pub const RECOVERY_INTERVAL: Duration = Duration::from_secs(5);

/// Refuse absurd buffers instead of mirroring them. / 拒绝异常大缓冲，不做镜像。
pub const MAX_RECOVERY_BYTES: u64 = 8 * 1024 * 1024;

const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySnapshot {
    pub format_version: u32,
    pub document_id: String,
    /// The document revision the snapshot was captured on top of.
    /// / 快照基于的文档版本。
    pub base_revision: u64,
    /// RFC 3339 UTC capture time. / RFC 3339 UTC 捕获时间。
    pub captured_at: String,
    pub text: String,
    /// SHA-256 hex of `text`, verified on read. / `text` 的 SHA-256 hex，读取时校验。
    pub checksum: String,
}

/// One snapshot that is newer than the stored document. / 比已存正文更新的快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleSnapshot {
    pub snapshot: RecoverySnapshot,
    /// Where the snapshot file lives, for discard. / 快照文件路径，用于丢弃。
    pub path: PathBuf,
    /// The document row is gone (chapter deleted while the snapshot existed);
    /// only discarding is offered. / 文档行已不存在（快照存续期间章节被删）；
    /// 仅提供丢弃。
    pub orphan: bool,
}

/// The recovery directory of a project. / 项目的恢复目录。
pub fn recovery_dir(project_root: &Path) -> PathBuf {
    project_root.join("recovery")
}

/// Where one document's snapshot lives. / 单个文档快照的落点。
pub fn snapshot_path(project_root: &Path, document_id: &str) -> PathBuf {
    recovery_dir(project_root).join(format!("{}.json", sanitize(document_id)))
}

fn sanitize(document_id: &str) -> String {
    document_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn checksum(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Mirrors a dirty buffer into `recovery/` via temp-file + rename. Best
/// effort: any failure is reported but never blocks the main save path.
/// / 以临时文件加重命名把脏缓冲镜像到 `recovery/`。尽力而为：任何失败只上报，
/// 绝不阻塞主保存路径。
pub fn write_snapshot(
    project_root: &Path,
    document_id: &str,
    base_revision: u64,
    text: &str,
) -> io::Result<()> {
    if text.len() as u64 > MAX_RECOVERY_BYTES {
        return Ok(());
    }
    let dir = recovery_dir(project_root);
    fs::create_dir_all(&dir)?;
    let snapshot = RecoverySnapshot {
        format_version: FORMAT_VERSION,
        document_id: document_id.to_owned(),
        base_revision,
        captured_at: chrono::Utc::now().to_rfc3339(),
        text: text.to_owned(),
        checksum: checksum(text),
    };
    let json = serde_json::to_string(&snapshot)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    let target = snapshot_path(project_root, document_id);
    let temp = dir.join(format!(".{}.tmp", sanitize(document_id)));
    fs::write(&temp, json)?;
    // std::fs::rename replaces an existing destination on Windows
    // (MoveFileExW + MOVEFILE_REPLACE_EXISTING), so this is the atomic step.
    // / std::fs::rename 在 Windows 上替换既有目标（MoveFileExW +
    // MOVEFILE_REPLACE_EXISTING），因此这是原子步骤。
    match fs::rename(&temp, &target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Removes one document's snapshot after a real commit. Best effort.
/// / 真正提交后删除该文档的快照。尽力而为。
pub fn clear_snapshot(project_root: &Path, document_id: &str) {
    let _ = fs::remove_file(snapshot_path(project_root, document_id));
}

/// Reads and verifies one snapshot file. / 读取并校验一个快照文件。
pub fn read_snapshot(path: &Path) -> Result<RecoverySnapshot, io::Error> {
    let raw = fs::read_to_string(path)?;
    let snapshot: RecoverySnapshot = serde_json::from_str(&raw)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    if snapshot.format_version != FORMAT_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported recovery snapshot version",
        ));
    }
    if checksum(&snapshot.text) != snapshot.checksum {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "recovery snapshot checksum mismatch",
        ));
    }
    Ok(snapshot)
}

/// Collects snapshots that are newer than the stored document, or whose
/// document row is gone. Unreadable files are left in place and skipped.
/// / 收集比已存正文更新的快照，以及文档行已消失的快照。无法解析的文件原地保留
/// 并跳过。
pub fn collect_stale(
    project_root: &Path,
    store: &mut Store,
) -> Result<Vec<StaleSnapshot>, io::Error> {
    let dir = recovery_dir(project_root);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut stale = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let snapshot = match read_snapshot(&path) {
            Ok(snapshot) => snapshot,
            Err(_) => continue,
        };
        let persisted = match store.load(&snapshot.document_id) {
            Ok(persisted) => persisted,
            Err(_) => continue,
        };
        let (orphan, newer) = match persisted {
            Some(document) => (false, snapshot.base_revision > document.revision),
            None => (true, true),
        };
        if newer {
            stale.push(StaleSnapshot {
                snapshot,
                path,
                orphan,
            });
        }
    }
    stale.sort_by(|a, b| a.snapshot.captured_at.cmp(&b.snapshot.captured_at));
    Ok(stale)
}

/// Deletes one stale snapshot after the author chose to discard it.
/// / 作者选择丢弃后删除该快照。
pub fn discard(path: &Path) {
    let _ = fs::remove_file(path);
}
