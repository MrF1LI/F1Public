//! Immutable, bounded request snapshots kept outside the endpoint inventory JSON.
use super::*;
use std::{fs, io::Write};
const MAX_FILE: u64 = 160 * 1024;
fn directory(base: &Path, create: bool) -> Result<PathBuf> {
    let dir = super::super::storage::directory(base, create)?.join("Requests");
    match fs::symlink_metadata(&dir) {
        Ok(m) => ensure!(
            m.is_dir() && !m.is_symlink(),
            "Requests must be a real directory"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if create {
                fs::create_dir(&dir)?;
            }
        }
        Err(e) => return Err(e.into()),
    };
    Ok(dir)
}
fn path(base: &Path, name: &str, create: bool) -> Result<PathBuf> {
    ensure!(
        name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid request snapshot reference"
    );
    Ok(directory(base, create)?.join(format!("{name}.json")))
}
pub(super) fn save(base: &Path, flow: &Observation) -> Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(flow)?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE,
        "Request snapshot exceeds limit"
    );
    let name = format!("{:x}", Sha256::digest(&bytes));
    let path = path(base, &name, true)?;
    if path.exists() {
        let _ = read(base, &name)?;
        return Ok(name);
    }
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing request folder")?)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    if let Err(e) = temp.persist_noclobber(&path)
        && e.error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.error.into());
    }
    Ok(name)
}
pub(super) fn read(base: &Path, name: &str) -> Result<Observation> {
    use sha2::{Digest, Sha256};
    let path = path(base, name, false)?;
    let m = fs::symlink_metadata(&path)?;
    ensure!(
        m.is_file() && !m.is_symlink() && m.len() <= MAX_FILE,
        "Invalid request snapshot"
    );
    let bytes = fs::read(path)?;
    ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == name,
        "Request snapshot changed"
    );
    let value: Observation = serde_json::from_slice(&bytes)?;
    value.validate()?;
    Ok(value)
}
pub(super) fn remove(base: &Path, name: &str) -> Result<()> {
    let path = path(base, name, false)?;
    let m = fs::symlink_metadata(&path)?;
    ensure!(m.is_file() && !m.is_symlink(), "Invalid request snapshot");
    fs::remove_file(path)?;
    Ok(())
}
