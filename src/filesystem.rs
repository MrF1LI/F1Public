//! Host filesystem data shared by frontends. No terminal formatting or cwd mutation.
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Directory,
    File,
    Symlink,
    Other,
}
#[derive(Debug, Serialize)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<DateTime<Utc>>,
    pub mode: Option<u32>,
    pub links: Option<u64>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub target: Option<PathBuf>,
}
#[derive(Debug, Serialize)]
pub struct Listing {
    pub path: PathBuf,
    pub directory: bool,
    pub entries: Vec<Entry>,
}

pub fn directory(input: &Path) -> Result<PathBuf> {
    let path = crate::store::expand_path(&input.to_string_lossy());
    let path =
        fs::canonicalize(&path).with_context(|| format!("Cannot access {}", path.display()))?;
    ensure!(path.is_dir(), "Not a directory: {}", path.display());
    Ok(path)
}
fn entry(path: PathBuf, name: String) -> Result<Entry> {
    let meta =
        fs::symlink_metadata(&path).with_context(|| format!("Cannot read {}", path.display()))?;
    let kind = if meta.is_symlink() {
        Kind::Symlink
    } else if meta.is_dir() {
        Kind::Directory
    } else if meta.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    #[cfg(unix)]
    let (mode, links, uid, gid) = {
        use std::os::unix::fs::MetadataExt;
        (
            Some(meta.mode()),
            Some(meta.nlink()),
            Some(meta.uid()),
            Some(meta.gid()),
        )
    };
    #[cfg(not(unix))]
    let (mode, links, uid, gid) = (None, None, None, None);
    Ok(Entry {
        name,
        target: meta
            .is_symlink()
            .then(|| fs::read_link(&path).ok())
            .flatten(),
        path,
        kind,
        size: meta.len(),
        modified: meta.modified().ok().map(Into::into),
        mode,
        links,
        uid,
        gid,
    })
}
pub fn list(paths: &[PathBuf], all: bool, cancel: &AtomicBool) -> Result<Vec<Listing>> {
    let paths = if paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        paths.to_vec()
    };
    let mut listings = vec![];
    for path in paths {
        ensure!(!cancel.load(Ordering::Relaxed), "Operation interrupted");
        let path = crate::store::expand_path(&path.to_string_lossy());
        let meta = fs::symlink_metadata(&path)
            .with_context(|| format!("Cannot access {}", path.display()))?;
        let directory = meta.is_dir();
        let mut entries = vec![];
        if directory {
            if all {
                for name in [".", ".."] {
                    entries.push(entry(path.join(name), name.into())?);
                }
            }
            for child in
                fs::read_dir(&path).with_context(|| format!("Cannot list {}", path.display()))?
            {
                ensure!(!cancel.load(Ordering::Relaxed), "Operation interrupted");
                let child = child?;
                let name = child.file_name().to_string_lossy().into_owned();
                if all || !name.starts_with('.') {
                    entries.push(entry(child.path(), name)?);
                }
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
        } else {
            entries.push(entry(path.clone(), path.to_string_lossy().into_owned())?);
        }
        listings.push(Listing {
            path,
            directory,
            entries,
        });
    }
    Ok(listings)
}
