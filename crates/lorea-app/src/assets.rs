//! Immutable content-addressed project assets (plan §7.3): copy to a temporary
//! file, verify hash, flush, publish under `assets/<prefix>/<sha>.<ext>`, then
//! reference it from the database. / 不可变内容寻址资源（计划 §7.3）：先写临时
//! 文件、校验哈希、落盘，再发布到 `assets/<前缀>/<sha>.<扩展名>`，最后写数据库
//! 引用。

use std::fs::{self, File};
use std::io::Write as _;
use std::path::Path;

use chrono::Utc;
use lorea_store::AssetRow;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::project::OpenedProject;

#[derive(Debug)]
pub enum AssetError {
    Io(std::io::Error),
    Store(String),
    TooLarge(u64),
}

impl std::fmt::Display for AssetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "asset IO failed: {error}"),
            Self::Store(reason) => write!(f, "asset database failed: {reason}"),
            Self::TooLarge(bytes) => write!(f, "asset is too large: {bytes} bytes"),
        }
    }
}

impl std::error::Error for AssetError {}

impl From<std::io::Error> for AssetError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Imports one immutable asset; importing the same bytes again reuses the
/// existing row/path. Limits the file size to 100 MiB. / 导入不可变资源；相同
/// 字节复用已有行/路径；单文件上限 100MiB。
pub fn import_asset(
    project: &mut OpenedProject,
    source: &Path,
    mime: &str,
) -> Result<AssetRow, AssetError> {
    const MAX_BYTES: u64 = 100 * 1024 * 1024;
    let bytes = fs::read(source)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(AssetError::TooLarge(bytes.len() as u64));
    }
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    if let Some(existing) = project
        .store
        .asset_by_sha(&sha256)
        .map_err(|error| AssetError::Store(error.to_string()))?
    {
        return Ok(existing);
    }
    let extension = source
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!(".{}", value.to_ascii_lowercase()))
        .unwrap_or_default();
    let relative_path = format!("assets/{}/{}{}", &sha256[..2], sha256, extension);
    let destination = project.paths.root.join(&relative_path);
    if !destination.exists() {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = destination.with_file_name(format!(".asset-{}.partial", Uuid::new_v4()));
        {
            let mut file = File::create(&temporary)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&temporary, &destination)?;
    }
    let row = AssetRow {
        id: Uuid::new_v4().to_string(),
        sha256,
        relative_path,
        mime: mime.to_owned(),
        bytes: bytes.len() as u64,
        width: None,
        height: None,
        created_at: Utc::now().timestamp().max(0) as u64,
    };
    project
        .store
        .upsert_asset(&row)
        .map_err(|error| AssetError::Store(error.to_string()))?;
    Ok(row)
}
