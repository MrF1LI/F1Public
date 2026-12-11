use super::*;
use anyhow::Context as _;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf};
#[derive(Clone)]
pub struct Store {
    pub path: PathBuf,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
impl Store {
    pub fn load(&self) -> Result<Keymap> {
        match fs::symlink_metadata(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Keymap::default()),
            Err(e) => return Err(e.into()),
            Ok(meta) => ensure!(
                meta.file_type().is_file() && meta.len() <= 128 * 1024,
                "Shortcuts must be a regular file smaller than 128 KiB"
            ),
        }
        let bytes = fs::read(&self.path)?;
        let mut map: Keymap = serde_json::from_slice(&bytes)
            .context("Invalid shortcuts configuration; original file preserved")?;
        map.migrate()?;
        map.validate()?;
        map.fingerprint = Some(hash(&bytes));
        Ok(map)
    }
    pub fn save(&self, map: &Keymap) -> Result<Keymap> {
        map.validate()?;
        let parent = self.path.parent().context("Invalid shortcuts path")?;
        fs::create_dir_all(parent)?;
        let _guard = crate::locking::Guard::try_acquire(&self.path.with_extension("lock"))?;
        ensure!(
            self.load()?.fingerprint == map.fingerprint,
            "Shortcuts changed in another F1 process; reload before saving"
        );
        let bytes = serde_json::to_vec_pretty(map)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(&self.path).map_err(|e| e.error)?;
        let mut saved = map.clone();
        saved.fingerprint = Some(hash(&bytes));
        Ok(saved)
    }
}
