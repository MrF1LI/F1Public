use super::*;
use anyhow::{Context, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
pub(super) fn directory(root: &Path) -> Result<PathBuf> {
    ensure!(
        root.is_dir(),
        "Decompiler directory is missing; decompile the APK first"
    );
    let path = root.join(".f1-deobfuscation");
    if let Ok(meta) = fs::symlink_metadata(&path) {
        ensure!(
            meta.is_dir(),
            "De-obfuscation state must be a real directory"
        );
    } else {
        fs::create_dir_all(&path)?;
    }
    Ok(path)
}
fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= 8 * 1024 * 1024,
        "Invalid de-obfuscation checkpoint"
    );
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub(super) fn load(root: &Path) -> Result<Option<Checkpoint>> {
    let dir = root.join(".f1-deobfuscation");
    let path = dir.join("state.json");
    if !path.exists() {
        return Ok(None);
    }
    ensure!(
        fs::symlink_metadata(&dir)?.is_dir(),
        "Invalid checkpoint directory"
    );
    let data: Checkpoint = read(&path)?;
    ensure!(
        data.version == 1 && data.tasks.len() <= 500 && data.decisions.len() <= 2000,
        "Unsupported checkpoint"
    );
    data.options.validate()?;
    Ok(Some(data))
}
fn atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        ensure!(meta.is_file(), "State destination must be a regular file");
    }
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Invalid state path")?)?;
    temp.write_all(&serde_json::to_vec_pretty(value)?)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub(super) fn save(root: &Path, state: &mut Checkpoint) -> Result<()> {
    state.updated_at = chrono::Utc::now().to_rfc3339();
    atomic(&directory(root)?.join("state.json"), state)
}
pub(super) fn stop(root: &Path) -> Result<String> {
    let state = load(root)?.context("No de-obfuscation run exists for this APK")?;
    if state.status != Status::Running {
        return Ok("No de-obfuscation job is running".into());
    }
    atomic(&directory(root)?.join("stop.json"), &state.job)?;
    Ok("Stop requested; completed aliases will be retained".into())
}
pub(super) fn stopped(root: &Path, job: &str) -> bool {
    read::<String>(&root.join(".f1-deobfuscation/stop.json")).is_ok_and(|id| id == job)
}
