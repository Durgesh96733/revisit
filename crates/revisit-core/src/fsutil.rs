use crate::error::{AppError, AppResult};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

/// Write a file that must not already exist: write to a temp sibling, fsync,
/// then rename into place. Fails if the target exists.
pub fn write_new_file_atomic(path: &Path, data: &[u8]) -> AppResult<()> {
    if path.exists() {
        return Err(AppError::Internal("target exists".into()));
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Exclusive lock held for the life of the process so two copies of the app
/// can never open the same database (defence in depth behind the Tauri
/// single-instance plugin).
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(dir: &Path) -> AppResult<Self> {
        std::fs::create_dir_all(dir)?;
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("revisit.lock"))?;
        match f.try_lock() {
            Ok(()) => Ok(Self { _file: f }),
            Err(std::fs::TryLockError::WouldBlock) => Err(AppError::AlreadyRunning),
            Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
}
