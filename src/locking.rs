use anyhow::{Context, Result};
use fs2::FileExt;
use std::{
    fs::{File, OpenOptions},
    path::Path,
};
/// An advisory process lock. All F1 writers take the same lock before a transaction.
pub struct Guard(File);
impl Guard {
    /// Wait for an analysis lock without making cancellation wait for another process.
    pub fn acquire_cancellable(
        path: &Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        loop {
            anyhow::ensure!(
                !cancel.load(std::sync::atomic::Ordering::Relaxed),
                "Operation cancelled while waiting for analysis lock"
            );
            match file.try_lock_exclusive() {
                Ok(()) => return Ok(Self(file)),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(40))
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    /// Fail promptly when another writer owns the transaction; useful on the UI thread.
    pub fn try_acquire(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        file.try_lock_exclusive()
            .context("Another F1 process is updating these settings; retry when it finishes")?;
        Ok(Self(file))
    }
    pub fn acquire(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .with_context(|| format!("Cannot open lock {}", path.display()))?;
        file.lock_exclusive()
            .with_context(|| format!("Cannot lock {}", path.display()))?;
        Ok(Self(file))
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}
