//! Small, portable evidence snippets shared by all frontends.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
pub(crate) fn fence(code: &str) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(3.max(longest + 1))
}
pub fn save(
    project: &Path,
    title: &str,
    language: &str,
    _source: &str,
    code: &str,
) -> Result<PathBuf> {
    ensure!(
        !code.trim().is_empty() && code.len() <= 2 * 1024 * 1024,
        "Report snippet must contain 1 byte–2 MiB of text"
    );
    ensure!(
        matches!(language, "xml" | "java" | "javascript" | "text"),
        "Unsupported report snippet language"
    );
    let root = fs::canonicalize(project)?;
    let mut directory = root.clone();
    for part in ["Report", "Data"] {
        directory.push(part);
        match fs::create_dir(&directory) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            fs::symlink_metadata(&directory)?.file_type().is_dir(),
            "Report directory must be a real directory, not a symlink"
        );
    }
    let slug = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(70)
        .collect::<String>();
    let fence = fence(code);
    let markdown = format!(
        "{fence}{language}\n{code}{end}{fence}\n",
        end = if code.ends_with('\n') { "" } else { "\n" }
    );
    let mut file = tempfile::NamedTempFile::new_in(&directory)?;
    file.write_all(markdown.as_bytes())?;
    file.as_file().sync_all()?;
    for index in 0..1000 {
        let target = directory.join(format!(
            "{}-{}-{index}.md",
            if slug.is_empty() { "snippet" } else { &slug },
            chrono::Utc::now().format("%Y%m%dT%H%M%S%.9f")
        ));
        match file.persist_noclobber(&target) {
            Ok(_) => return Ok(target),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => file = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("Cannot allocate a unique report data filename")
}
pub fn manifest_snippet(
    base: &Path,
    package: &str,
    name: &str,
    permission: bool,
) -> Result<String> {
    use std::io::Read;
    let mut text = String::new();
    fs::File::open(base.join("Decompiler/resources/AndroidManifest.xml"))
        .context("Decoded manifest is missing; run JADX first")?
        .take(8 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() <= 8 * 1024 * 1024,
        "Decoded manifest is too large"
    );
    let doc = roxmltree::Document::parse(&text)?;
    let node = doc
        .descendants()
        .find(|n| {
            n.is_element()
                && if permission {
                    matches!(
                        n.tag_name().name(),
                        "uses-permission" | "uses-permission-sdk-23"
                    ) && n.attribute(("http://schemas.android.com/apk/res/android", "name"))
                        == Some(name)
                } else {
                    matches!(
                        n.tag_name().name(),
                        "activity" | "activity-alias" | "service" | "receiver" | "provider"
                    ) && n
                        .attribute(("http://schemas.android.com/apk/res/android", "name"))
                        .is_some_and(|value| crate::manifest::full_name(package, value) == name)
                }
        })
        .context("Item was not found in the decoded manifest")?;
    let range = node.range();
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let start = if text[start..range.start].trim().is_empty() {
        start
    } else {
        range.start
    };
    let code = &text[start..range.end];
    let indent = code
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    Ok(code
        .lines()
        .map(|line| line.get(indent..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snippets_are_unique_and_embedded_fences_are_safe() {
        let dir = tempfile::tempdir().unwrap();
        let a = save(dir.path(), "test", "java", "sources/Main.java", "x\n```\ny").unwrap();
        let b = save(dir.path(), "test", "java", "sources/Main.java", "other").unwrap();
        assert_ne!(a, b);
        assert_eq!(
            fs::read_to_string(a).unwrap(),
            "````java\nx\n```\ny\n````\n"
        );
        assert_eq!(fs::read_to_string(&b).unwrap(), "```java\nother\n```\n");
        assert!(b.starts_with(fs::canonicalize(dir.path()).unwrap().join("Report/Data")));
    }
    #[test]
    fn extracts_complete_component_and_permission_xml() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Decompiler/resources")).unwrap();
        fs::write(dir.path().join("Decompiler/resources/AndroidManifest.xml"),r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".Main" android:exported="true"><intent-filter><action android:name="a"/></intent-filter></activity></application></manifest>"#).unwrap();
        let code = manifest_snippet(dir.path(), "com.test", "com.test.Main", false).unwrap();
        assert!(code.contains("intent-filter"));
        assert!(code.ends_with("</activity>"));
        assert!(
            manifest_snippet(dir.path(), "com.test", "android.permission.CAMERA", true)
                .unwrap()
                .starts_with("<uses-permission")
        );
    }
}
