//! Exact declaration lookup using JADX nodes, shared by all frontends.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub file: PathBuf,
    /// 1-based Unicode character coordinates, matching the displayed source.
    pub line: usize,
    pub column: usize,
    pub source_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Definition {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub name: String,
    pub full_name: String,
    pub kind: String,
    pub origin: Position,
    pub origin_end: Position,
    pub target: serde_json::Value,
    #[serde(default)]
    pub source_hash: String,
}
pub fn resolve(
    apk: &Path,
    root: &Path,
    input: &Request,
    cancel: &AtomicBool,
) -> Result<Definition> {
    let result = crate::renames::inspect_cursor(apk, root, input, "definition", cancel)?;
    let value = &result["definition"];
    let mut definition: Definition = serde_json::from_value(value.clone())?;
    ensure!(
        !definition.file.is_absolute()
            && definition.file.starts_with("sources")
            && definition
                .file
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Invalid definition path from JADX"
    );
    let source = crate::source::read(root, &definition.file)?;
    ensure!(
        value["code"].as_str() == Some(source.code.join("\n").as_str()),
        "Definition source differs from JADX output: {}. Reopen or re-decompile this source before navigating.",
        definition.file.display()
    );
    ensure!(
        definition.line > 0
            && definition.column > 0
            && source
                .code
                .get(definition.line - 1)
                .is_some_and(|s| definition.column <= s.chars().count() + 1),
        "Invalid definition position from JADX"
    );
    definition.source_hash = source.source_hash();
    Ok(definition)
}
