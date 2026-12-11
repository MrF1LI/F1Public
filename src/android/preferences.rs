use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Clone)]
pub struct Store {
    pub path: PathBuf,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    version: u32,
    selected: Option<String>,
}
impl Store {
    pub fn new(index: &std::path::Path) -> Self {
        Self {
            path: index.with_file_name("android-device.json"),
        }
    }
    pub fn selected(&self) -> Result<Option<String>> {
        if !self.path.exists() {
            return Ok(None);
        }
        ensure!(
            std::fs::metadata(&self.path)?.len() <= 16384,
            "Android settings are too large"
        );
        let prefs: Preferences = serde_json::from_slice(&std::fs::read(&self.path)?)?;
        ensure!(prefs.version == 1, "Unsupported Android settings version");
        if let Some(serial) = &prefs.selected {
            validate(serial)?;
        }
        Ok(prefs.selected)
    }
    pub fn select(&self, serial: Option<&str>) -> Result<()> {
        if let Some(s) = serial {
            validate(s)?;
        }
        let _lock = crate::locking::Guard::try_acquire(&self.path.with_extension("lock"))?;
        let parent = self.path.parent().unwrap();
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(
            &mut file,
            &Preferences {
                version: 1,
                selected: serial.map(str::to_owned),
            },
        )?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }
    pub fn resolve(&self, requested: Option<&str>) -> Result<Option<String>> {
        if let Some(serial) = requested {
            validate(serial)?;
            return Ok(Some(serial.into()));
        }
        if let Ok(serial) = std::env::var("ANDROID_SERIAL")
            && !serial.is_empty()
        {
            validate(&serial)?;
            return Ok(Some(serial));
        }
        self.selected()
    }
}
fn validate(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 256
            && !s.starts_with('-')
            && !s.chars().any(|c| c.is_whitespace() || c.is_control()),
        "Invalid Android serial"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persists_and_clears_selection() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("projects.json"));
        assert_eq!(store.selected().unwrap(), None);
        store.select(Some("emulator-5554")).unwrap();
        assert_eq!(store.selected().unwrap().as_deref(), Some("emulator-5554"));
        assert!(store.select(Some("-bad")).is_err());
        store.select(None).unwrap();
        assert_eq!(store.selected().unwrap(), None);
    }
}
