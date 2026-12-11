//! Offline API inventory. Discovery, persistence and source evidence have no UI or AI dependency.
pub mod capture;
mod discovery;
mod export;
pub mod http;
mod request;
mod storage;
#[cfg(test)]
mod tests;
pub mod view;
use anyhow::{Result, ensure};
pub use discovery::scan;
pub use export::{BurpExport, export_burp, export_burp_current};
pub use request::{RequestFormat, request};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
pub use storage::{load, merge_scan, put, remove};
pub use storage::{remove_reviewed, update};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    Code,
    Manual,
    Ai,
    Traffic,
}
impl Origin {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Manual => "Manual",
            Self::Ai => "AI",
            Self::Traffic => "Traffic",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub file: PathBuf,
    pub line: usize,
    pub source_hash: String,
    pub quote: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub id: String,
    pub method: String,
    pub path: String,
    pub base_urls: Vec<String>,
    pub urls: Vec<String>,
    pub origin: Origin,
    pub kind: String,
    pub evidence: Option<Evidence>,
    pub notes: String,
    #[serde(default)]
    pub validation: Option<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured: Option<capture::Reference>,
}
impl Endpoint {
    pub fn revision(&self) -> String {
        identity(&serde_json::to_string(self).expect("endpoint serialization"))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adjustment {
    pub original_revision: String,
    pub replacement: Option<Endpoint>,
    pub reason: String,
    pub evidence: Option<Evidence>,
}
#[derive(Clone, Debug)]
pub struct Edit {
    pub input: Input,
    pub expected_revision: String,
    pub validation: Option<Evidence>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BaseUrl {
    pub url: Option<String>,
    pub expression: String,
    pub evidence: Evidence,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Inventory {
    pub version: u32,
    pub endpoints: Vec<Endpoint>,
    pub base_urls: Vec<BaseUrl>,
    pub scanned_at: Option<String>,
    pub files_scanned: usize,
    pub skipped_files: usize,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub enrichment_incomplete: bool,
    #[serde(default)]
    pub adjustments: std::collections::BTreeMap<String, Adjustment>,
}
impl Default for Inventory {
    fn default() -> Self {
        Self {
            version: 1,
            endpoints: vec![],
            base_urls: vec![],
            scanned_at: None,
            files_scanned: 0,
            skipped_files: 0,
            warnings: vec![],
            enrichment_incomplete: false,
            adjustments: Default::default(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub notes: String,
}
pub fn endpoint(input: Input, origin: Origin, evidence: Option<Evidence>) -> Result<Endpoint> {
    let method = input.method.trim().to_ascii_uppercase();
    ensure!(
        !method.is_empty()
            && method.len() <= 32
            && method.bytes().all(|b| b.is_ascii_uppercase() || b == b'-'),
        "Invalid HTTP method"
    );
    let path = input.path.trim().to_owned();
    ensure!(
        !path.is_empty() && path.len() <= 4096 && !path.chars().any(char::is_control),
        "Endpoint path must contain 1–4096 characters without controls"
    );
    ensure!(
        input.notes.len() <= 4096
            && !input
                .notes
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t'),
        "Endpoint notes are invalid"
    );
    let base_urls = input
        .base_url
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            valid_url(&s)?;
            Ok::<_, anyhow::Error>(vec![s])
        })
        .transpose()?
        .unwrap_or_default();
    let urls = resolve_urls(&path, &base_urls);
    let id = identity(&format!(
        "{}|{}|{}|{}|{}",
        origin.label(),
        method,
        path,
        base_urls.join("|"),
        evidence
            .as_ref()
            .map(|e| e.file.display().to_string() + &format!(":{}", e.line))
            .unwrap_or_default()
    ));
    Ok(Endpoint {
        id,
        method,
        path,
        base_urls,
        urls,
        origin,
        kind: "manual".into(),
        evidence,
        notes: input.notes,
        validation: None,
        captured: None,
    })
}
fn identity(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(text))[..20].to_owned()
}
fn valid_url(text: &str) -> Result<()> {
    let url = url::Url::parse(text)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && !text.chars().any(char::is_control),
        "Use an HTTP(S) URL without embedded credentials"
    );
    Ok(())
}
fn resolve_urls(path: &str, bases: &[String]) -> Vec<String> {
    if valid_url(path).is_ok() {
        return vec![path.into()];
    }
    if path.starts_with('<') {
        return vec![];
    }
    // Url::join implements Retrofit/OkHttp leading-slash and relative-path behavior.
    // Protect Retrofit placeholders from URL percent encoding, keeping templates readable.
    bases
        .iter()
        .filter_map(|base| {
            url::Url::parse(base)
                .ok()?
                .join(path)
                .ok()
                .map(|u| u.to_string().replace("%7B", "{").replace("%7D", "}"))
        })
        .collect()
}
pub fn verify(root: &Path, file: &Path, source_hash: &str, quote: &str) -> Result<Evidence> {
    ensure!(
        file.components()
            .next()
            .is_some_and(|c| matches!(c.as_os_str().to_str(), Some("sources" | "resources")))
            && !file.is_absolute()
            && file
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Use a relative sources/ or resources/ file"
    );
    ensure!(
        !quote.is_empty() && quote.len() <= 32768,
        "Evidence quote must contain 1–32768 bytes"
    );
    let source = crate::source::read(root, file)?;
    ensure!(
        source.source_hash() == source_hash,
        "Source changed; read it again"
    );
    let code = source.code.join("\n");
    let mut matches = code.match_indices(quote);
    let (offset, _) = matches
        .next()
        .ok_or_else(|| anyhow::anyhow!("Evidence quote was not found in source"))?;
    ensure!(
        matches.next().is_none(),
        "Evidence quote must uniquely identify its source"
    );
    Ok(Evidence {
        file: file.into(),
        line: code[..offset].bytes().filter(|b| *b == b'\n').count() + 1,
        source_hash: source_hash.into(),
        quote: quote.into(),
    })
}
pub(crate) fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(
        !cancel.load(std::sync::atomic::Ordering::Relaxed),
        "API discovery cancelled"
    );
    Ok(())
}

mod http_document;
