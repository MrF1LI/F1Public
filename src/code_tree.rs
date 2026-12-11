//! Source discovery is independent of the bounded interactive file-browser listing.
use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "Source scan cancelled");
    Ok(())
}
use anyhow::Context;
use std::fs;
pub(crate) fn visit(
    root: &Path,
    cancel: &AtomicBool,
    file: impl FnMut(PathBuf) -> Result<()>,
) -> Result<()> {
    let root = fs::canonicalize(root).context("Decompiler directory is missing; run JADX first")?;
    visit_under(&root, "sources", &["java", "kt"], cancel, file)
}
pub(crate) fn visit_under(
    root: &Path,
    folder: &str,
    extensions: &[&str],
    cancel: &AtomicBool,
    mut file: impl FnMut(PathBuf) -> Result<()>,
) -> Result<()> {
    let root = fs::canonicalize(root)?;
    let source = root.join(folder);
    let kind = fs::symlink_metadata(&source)
        .context("Decompiled sources/ directory is missing; run JADX first")?;
    ensure!(
        kind.is_dir() && !kind.is_symlink(),
        "Decompiled sources/ must be a real directory"
    );
    // Paths, not recursive calls or open directory handles, form the work stack.
    let mut pending = vec![source.clone()];
    while let Some(directory) = pending.pop() {
        check(cancel)?;
        ensure!(
            fs::canonicalize(&directory)?.starts_with(&source),
            "Source directory resolves outside sources/"
        );
        let mut children = Vec::new();
        for entry in fs::read_dir(&directory)
            .with_context(|| format!("Cannot read source directory {}", directory.display()))?
        {
            check(cancel)?;
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir()
                || kind.is_file()
                    && matches!(
                        path.extension().and_then(|s| s.to_str()),
                        Some(ext) if extensions.contains(&ext)
                    )
            {
                children.push((path, kind.is_dir()));
            }
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));
        let mut directories = vec![];
        for (path, directory) in children {
            check(cancel)?;
            if directory {
                directories.push(path)
            } else {
                file(path.strip_prefix(&root)?.into())?
            }
        }
        pending.extend(directories.into_iter().rev());
    }
    Ok(())
}
