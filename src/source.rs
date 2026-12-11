//! Source filesystem operations shared by the TUI and CLI.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}
#[derive(Debug, Serialize)]
pub struct File {
    pub path: PathBuf,
    pub code: Vec<String>,
}
impl File {
    pub fn source_hash(&self) -> String {
        crate::annotations::source_hash(&self.code)
    }
}
pub fn path(root: &Path, input: &Path) -> Result<PathBuf> {
    let root =
        fs::canonicalize(root).context("Decompiler directory is missing; run f1 decompile run")?;
    let path = fs::canonicalize(if input.is_absolute() {
        input.into()
    } else {
        root.join(input)
    })?;
    ensure!(
        path.starts_with(&root),
        "Source path must stay inside {}",
        root.display()
    );
    let relative = path.strip_prefix(&root)?;
    ensure!(
        relative
            .components()
            .next()
            .is_none_or(|c| c.as_os_str() != "Annotations"),
        "Use annotation commands to manage annotation metadata"
    );
    Ok(path)
}
pub fn read(root: &Path, input: &Path) -> Result<File> {
    let path = path(root, input)?;
    let metadata = fs::metadata(&path)?;
    ensure!(
        metadata.is_file() && metadata.len() <= 2 * 1024 * 1024,
        "Source must be a regular file no larger than 2 MiB"
    );
    let mut bytes = vec![];
    fs::File::open(&path)?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 2 * 1024 * 1024,
        "File exceeds the 2 MiB viewer limit"
    );
    ensure!(!bytes.contains(&0), "Binary source cannot be shown as text");
    let text = String::from_utf8(bytes).context("File is not UTF-8 text")?;
    Ok(File {
        path,
        code: crate::annotations::normalize(&text),
    })
}
pub fn entries(root: &Path, dir: &Path) -> Result<Vec<Entry>> {
    let directory = path(root, dir)?;
    let root = fs::canonicalize(root)?;
    let mut out = vec![];
    for entry in fs::read_dir(&directory)?.flatten() {
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if name == "jadx.log"
            || name == "status.txt"
            || name == "editor-state.json"
            || name == ".editor-state.lock"
            || name.to_string_lossy().starts_with(".f1-")
            || (directory == root && name == "Annotations")
        {
            continue;
        }
        out.push(Entry {
            path: entry.path(),
            directory: kind.is_dir(),
        });
    }
    out.sort_by_key(|e| {
        (
            !e.directory,
            e.path.file_name().unwrap_or_default().to_ascii_lowercase(),
        )
    });
    Ok(out)
}
pub fn list(root: &Path) -> Result<Vec<Entry>> {
    list_cancellable(root, &std::sync::atomic::AtomicBool::new(false))
}
pub fn list_cancellable(root: &Path, cancel: &std::sync::atomic::AtomicBool) -> Result<Vec<Entry>> {
    fn walk(
        root: &Path,
        dir: &Path,
        depth: usize,
        out: &mut Vec<Entry>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        ensure!(
            depth <= 64 && out.len() < 50_000,
            "Source tree limit reached"
        );
        for entry in entries(root, dir)? {
            ensure!(
                !cancel.load(std::sync::atomic::Ordering::Relaxed),
                "Source listing cancelled"
            );
            let child = entry.path.clone();
            let directory = entry.directory;
            out.push(entry);
            if directory {
                walk(root, &child, depth + 1, out, cancel)?;
            }
        }
        Ok(())
    }
    let mut entries = vec![];
    walk(root, root, 0, &mut entries, cancel)?;
    for entry in &mut entries {
        entry.path = entry
            .path
            .strip_prefix(std::fs::canonicalize(root)?)
            .unwrap_or(&entry.path)
            .into();
    }
    Ok(entries)
}

/// Resolve a manifest component to its package-qualified JADX source, without
/// falling back to an unrelated class with the same short name.
pub fn component(
    root: &Path,
    package: &str,
    component: &crate::manifest::Component,
) -> Result<PathBuf> {
    let name = crate::manifest::full_name(
        package,
        component
            .attributes
            .get("targetActivity")
            .unwrap_or(&component.name),
    );
    ensure!(
        name.split('.').all(|part| !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')),
        "Invalid component class name"
    );
    let mut names = vec![name.clone()];
    if let Some((outer, _)) = name.split_once('$') {
        names.push(outer.into());
    }
    for name in &names {
        if let Some(file) = crate::renames::class_file(root, name) {
            return path(root, &file);
        }
    }
    let candidates = names
        .iter()
        .flat_map(|name| {
            ["java", "kt"]
                .map(|extension| PathBuf::from(name.replace('.', "/")).with_extension(extension))
        })
        .collect::<Vec<_>>();
    for relative in &candidates {
        let direct = root.join("sources").join(relative);
        if direct.is_file() {
            return path(root, &direct);
        }
    }
    let entries = list(root)?;
    for relative in candidates {
        let matches = entries
            .iter()
            .filter(|entry| !entry.directory && entry.path.ends_with(&relative))
            .collect::<Vec<_>>();
        ensure!(
            matches.len() <= 1,
            "Several source files match {name}; choose one in Decompiler"
        );
        if let Some(file) = matches.first() {
            return path(root, &file.path);
        }
    }
    anyhow::bail!(
        "No decompiled source found for {name}. Run JADX/decompile first; renamed classes may need manual lookup"
    )
}
#[cfg(test)]
mod component_tests {
    use super::*;
    #[test]
    fn full_names_nested_classes_aliases_and_missing_sources() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("sources/com/test")).unwrap();
        fs::write(root.join("sources/com/test/Main.java"), "class Main {}").unwrap();
        let mut c:crate::manifest::Component=serde_json::from_value(serde_json::json!({"type":"activity","name":"com.test.Main$Inner","isExported":"Yes","exportedSource":"explicit","intentFilters":[],"attributes":{},"notes":[]})).unwrap();
        assert!(
            component(root, "com.test", &c)
                .unwrap()
                .ends_with("com/test/Main.java")
        );
        c.name = "com.other.Main".into();
        assert!(component(root, "com.other", &c).is_err());
        c.attributes
            .insert("targetActivity".into(), "com.test.Main".into());
        assert!(component(root, "com.other", &c).is_ok());
        c.attributes
            .insert("targetActivity".into(), "../Main".into());
        assert!(component(root, "com.test", &c).is_err());
    }
}

/// Decode supported raster previews within the same project boundary as source reads.
pub fn read_image(root: &Path, input: &Path) -> Result<image::DynamicImage> {
    let path = path(root, input)?;
    let file = fs::File::open(&path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= 16 * 1024 * 1024,
        "Image must be a regular file no larger than 16 MiB"
    );
    let mut reader =
        image::ImageReader::new(std::io::BufReader::new(file)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().context("Cannot decode image preview")
}

#[cfg(test)]
mod image_tests {
    use super::*;
    #[test]
    fn image_decoder_rejects_corruption_and_project_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Decompiler");
        fs::create_dir(&root).unwrap();
        let outside = tmp.path().join("outside.png");
        image::RgbaImage::new(2, 3).save(&outside).unwrap();
        assert!(read_image(&root, &outside).is_err());
        let corrupt = root.join("bad.png");
        fs::write(&corrupt, b"not png data").unwrap();
        assert!(read_image(&root, &corrupt).is_err());
        let png = root.join("ok.png");
        fs::copy(&outside, &png).unwrap();
        assert_eq!(read_image(&root, &png).unwrap().height(), 3);
        let too_wide = root.join("wide.png");
        image::RgbaImage::new(8193, 1).save(&too_wide).unwrap();
        assert!(read_image(&root, &too_wide).is_err());
    }
}
