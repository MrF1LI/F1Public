//! App-wide disk-backed script library. Bundled templates seed new installations once.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub file: PathBuf,
    #[serde(default)]
    pub helpers: Vec<PathBuf>,
}
#[derive(Serialize, Deserialize)]
struct Catalog {
    version: u8,
    entries: Vec<Entry>,
}
#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}
const MANIFEST: &str = include_str!("../assets/builtins/manifest.json");
const SEEDS: [(&str, &str); 6] = [
    ("ssl.js", include_str!("../assets/builtins/ssl.js")),
    ("okhttp.js", include_str!("../assets/builtins/okhttp.js")),
    ("frida.js", include_str!("../assets/builtins/frida.js")),
    ("root.js", include_str!("../assets/builtins/root.js")),
    ("debug.js", include_str!("../assets/builtins/debug.js")),
    (
        "support/common.js",
        include_str!("../assets/builtins/support/common.js"),
    ),
];
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub fn bundled() -> Vec<Entry> {
    serde_json::from_str::<Catalog>(MANIFEST)
        .expect("bundled script manifest")
        .entries
}
impl Store {
    pub fn for_workspace(store: &crate::store::Store) -> Self {
        Self {
            root: store
                .index
                .parent()
                .unwrap_or(Path::new("."))
                .join("Scripts"),
        }
    }
    fn path(&self) -> PathBuf {
        self.root.join("library.json")
    }
    fn safe(&self, path: &Path) -> Result<PathBuf> {
        ensure!(
            !path.is_absolute()
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "Invalid library path"
        );
        let path = self.root.join(path);
        let mut existing = path.as_path();
        while !existing.try_exists()? {
            existing = existing.parent().context("Invalid library path")?;
        }
        ensure!(
            fs::canonicalize(existing)?.starts_with(fs::canonicalize(&self.root)?),
            "Library file resolves outside its folder"
        );
        Ok(path)
    }
    pub fn entries(&self) -> Result<Vec<Entry>> {
        fs::create_dir_all(&self.root)?;
        ensure!(
            !fs::symlink_metadata(&self.root)?.file_type().is_symlink(),
            "Script library folder cannot be a symlink"
        );
        let _lock = crate::locking::Guard::acquire(&self.root.join("library.transaction.lock"))?;
        if !self.path().exists() {
            for (name, source) in SEEDS {
                let path = self.safe(Path::new(name))?;
                if !path.exists() {
                    fs::create_dir_all(path.parent().unwrap())?;
                    write_source(&path, source)?;
                }
            }
            crate::api::write_json(&self.path(), &serde_json::from_str::<Catalog>(MANIFEST)?)?;
        }
        self.load()
    }
    fn load(&self) -> Result<Vec<Entry>> {
        ensure!(
            !fs::symlink_metadata(self.path())?.file_type().is_symlink(),
            "Library manifest cannot be a symlink"
        );
        let mut bytes = Vec::new();
        fs::File::open(self.path())?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 1024 * 1024, "Library manifest exceeds 1 MiB");
        let catalog: Catalog = serde_json::from_slice(&bytes)?;
        ensure!(
            catalog.version == 1 && catalog.entries.len() <= 256,
            "Invalid script library"
        );
        let mut ids = std::collections::HashSet::new();
        for entry in &catalog.entries {
            ensure!(
                valid_id(&entry.id) && ids.insert(&entry.id),
                "Invalid or duplicate library ID"
            );
            validate_name(&entry.name)?;
            ensure!(entry.helpers.len() <= 8, "Too many library script helpers");
            self.safe(&entry.file)?;
            for helper in &entry.helpers {
                self.safe(helper)?;
            }
        }
        Ok(catalog.entries)
    }
    pub fn add(&self, name: &str, source: &str) -> Result<Entry> {
        validate_name(name)?;
        ensure!(
            !source.trim().is_empty() && source.len() <= 256 * 1024 && !source.contains('\0'),
            "Script must contain 1 byte–256 KiB of JavaScript"
        );
        self.entries()?;
        let _lock = crate::locking::Guard::acquire(&self.root.join("library.transaction.lock"))?;
        let mut entries = self.load()?;
        ensure!(entries.len() < 256, "Maximum 256 library scripts");
        ensure!(
            !entries
                .iter()
                .any(|e| e.name.eq_ignore_ascii_case(name.trim())),
            "A built-in script with this name already exists"
        );
        let id = format!(
            "user-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos(),
            std::process::id()
        );
        let entry = Entry {
            file: PathBuf::from(format!("{id}.js")),
            id,
            name: name.trim().into(),
            helpers: vec![],
        };
        write_source(&self.safe(&entry.file)?, source)?;
        entries.push(entry.clone());
        crate::api::write_json(
            &self.path(),
            &Catalog {
                version: 1,
                entries,
            },
        )?;
        Ok(entry)
    }
    pub fn bundle(&self, ids: &[String]) -> Result<String> {
        let entries = self.entries()?;
        let mut source = String::new();
        let mut helpers = std::collections::HashSet::new();
        for id in ids {
            let entry = entries.iter().find(|e| &e.id == id).with_context(|| {
                format!(
                    "Built-in script {id} is missing from {}",
                    self.root.display()
                )
            })?;
            for helper in &entry.helpers {
                if helpers.insert(helper.clone()) {
                    source.push_str(&self.read(helper)?);
                    source.push('\n');
                    ensure!(
                        source.len() <= 2 * 1024 * 1024,
                        "Selected built-in scripts exceed 2 MiB"
                    );
                }
            }
            source.push_str("\n(function () {\n");
            source.push_str(&self.read(&entry.file)?);
            source.push_str("\n})();\n");
            ensure!(
                source.len() <= 2 * 1024 * 1024,
                "Selected built-in scripts exceed 2 MiB"
            );
        }
        Ok(source)
    }
    fn read(&self, file: &Path) -> Result<String> {
        let path = self.safe(file)?;
        ensure!(
            fs::metadata(&path)?.is_file(),
            "Library script is not a file"
        );
        let mut source = String::new();
        fs::File::open(path)?
            .take(256 * 1024 + 1)
            .read_to_string(&mut source)?;
        ensure!(source.len() <= 256 * 1024, "Library script exceeds 256 KiB");
        Ok(source)
    }
}
fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && name.chars().count() <= 64
            && !name.chars().any(char::is_control),
        "Enter 1–64 printable characters for the script name"
    );
    Ok(())
}
fn write_source(path: &Path, source: &str) -> Result<()> {
    use std::io::Write;
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing script folder")?)?;
    file.write_all(source.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_library_seeds_once_preserves_edits_and_loads_new_scripts_from_disk() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            root: temp.path().join("Scripts"),
        };
        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), 5);
        let root = entries.iter().find(|e| e.id == "root").unwrap();
        let path = store.root.join(&root.file);
        fs::write(&path, "console.log('edited default');").unwrap();
        let saved = store
            .add("CTF helper", "console.log('shared snippet');")
            .unwrap();
        assert_eq!(store.entries().unwrap().len(), 6);
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "console.log('edited default');"
        );
        assert!(
            store
                .bundle(std::slice::from_ref(&saved.id))
                .unwrap()
                .contains("shared snippet")
        );
        let reopened = Store {
            root: store.root.clone(),
        };
        assert!(reopened.entries().unwrap().iter().any(|e| e.id == saved.id));
        assert!(store.add("ctf HELPER", "test").is_err());
        assert!(store.bundle(&["missing".into()]).is_err());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), store.root.join("escape")).unwrap();
            assert!(store.safe(Path::new("escape/new.js")).is_err());
        }
    }
}
