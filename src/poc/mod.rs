//! Project-scoped reproducible notebooks, independent of terminal and AI frontends.
mod execution;
mod output;
pub use output::{OutputPage, http_response_text};
mod storage;
use anyhow::{Result, ensure};
pub use execution::{Event, Prepared, RunRecord, RunStatus};
use serde::{Deserialize, Serialize};
use std::path::Path;
pub use storage::{Catalog, Summary};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Markdown,
    Snippet,
    Python,
    Frida,
    Adb,
    Bash,
    Http,
}
impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Markdown,
        Self::Snippet,
        Self::Python,
        Self::Frida,
        Self::Adb,
        Self::Bash,
        Self::Http,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Snippet => "Code evidence",
            Self::Python => "Python",
            Self::Frida => "Frida",
            Self::Adb => "ADB",
            Self::Bash => "Bash",
            Self::Http => "HTTP request",
        }
    }
    pub fn language(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Snippet => "java",
            Self::Python => "python",
            Self::Frida => "javascript",
            Self::Adb | Self::Bash => "bash",
            Self::Http => "http",
        }
    }
    pub fn executable(self) -> bool {
        !matches!(self, Self::Markdown | Self::Snippet)
    }
}
impl std::str::FromStr for Kind {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|k| serde_json::to_value(k).unwrap() == s)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Cell type must be markdown, snippet, python, frida, adb, bash or http"
                )
            })
    }
}
fn timeout() -> u32 {
    60
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellInput {
    pub title: String,
    pub kind: Kind,
    pub source: String,
    #[serde(default)]
    pub language: String,
    #[serde(default = "timeout")]
    pub timeout_seconds: u32,
    #[serde(default)]
    pub spawn: bool,
    #[serde(default)]
    pub wait_seconds: u32,
}
impl CellInput {
    pub fn new(title: impl Into<String>, kind: Kind, source: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            kind,
            source: source.into(),
            language: kind.language().into(),
            timeout_seconds: timeout(),
            spawn: false,
            wait_seconds: 0,
        }
    }
    pub fn validate(&self) -> Result<()> {
        title(&self.title)?;
        ensure!(
            self.source.len() <= 256 * 1024 && !self.source.contains('\0'),
            "A cell may contain at most 256 KiB without NUL bytes"
        );
        ensure!(
            self.language.len() <= 32
                && self
                    .language
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_+-".contains(&c)),
            "Invalid code language"
        );
        ensure!(
            (1..=3600).contains(&self.timeout_seconds),
            "Timeout must be 1–3600 seconds"
        );
        ensure!(
            self.wait_seconds <= 60,
            "Wait at most 60 seconds for an application"
        );
        if self.kind == Kind::Frida {
            ensure!(
                self.timeout_seconds <= 120,
                "Frida cells run for at most 120 seconds"
            );
            ensure!(
                !self.spawn || self.wait_seconds == 0,
                "Spawn mode cannot wait for an existing process"
            );
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cell {
    pub id: u64,
    pub input: CellInput,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notebook {
    pub id: u64,
    pub name: String,
    pub package: Option<String>,
    pub cells: Vec<Cell>,
    pub next_cell_id: u64,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub notebook: Notebook,
    pub revision: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Rename {
        name: String,
    },
    SetPackage {
        package: Option<String>,
    },
    PutCell {
        id: Option<u64>,
        cell: CellInput,
        after: Option<u64>,
    },
    RemoveCell {
        id: u64,
    },
    MoveCell {
        id: u64,
        index: usize,
    },
}
fn title(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 160 && !s.chars().any(char::is_control),
        "Use a nonempty title of at most 160 bytes without control characters"
    );
    Ok(())
}
pub fn cell_hash(cell: &Cell) -> String {
    crate::dynamic::script_hash(&serde_json::to_string(cell).expect("Serializable cell"))
}
pub fn catalog(project: &Path) -> Result<Catalog> {
    storage::catalog(project)
}
pub fn read(project: &Path, id: u64) -> Result<Snapshot> {
    storage::read(project, id)
}
pub fn create(project: &Path, name: &str, package: Option<String>) -> Result<Snapshot> {
    storage::create(project, name, package)
}
pub fn edit(project: &Path, id: u64, revision: &str, change: Edit) -> Result<Snapshot> {
    storage::edit(project, id, revision, change)
}
pub fn select(project: &Path, id: u64) -> Result<()> {
    storage::select(project, id)
}
pub fn remove(project: &Path, id: u64, revision: &str) -> Result<()> {
    storage::remove(project, id, revision)
}
pub fn runs(project: &Path, id: u64) -> Result<Vec<RunRecord>> {
    execution::runs(project, id)
}
pub fn markdown(project: &Path, id: u64) -> Result<String> {
    let book = read(project, id)?.notebook;
    let runs = runs(project, id)?;
    let mut text = format!("# {}\n\n", book.name);
    if let Some(package) = &book.package {
        text.push_str(&format!("Package: `{package}`\n\n"));
    }
    for (index, cell) in book.cells.iter().enumerate() {
        text.push_str(&format!("## {}. {}\n\n", index + 1, cell.input.title));
        if cell.input.kind == Kind::Markdown {
            text.push_str(&cell.input.source);
            text.push_str("\n\n");
        } else {
            text.push_str(&fence(&cell.input.language, &cell.input.source));
        }
        if !cell.input.kind.executable() {
            continue;
        }
        if let Some(run) = runs.iter().rev().find(|r| {
            r.cell_id == cell.id && r.cell_hash == cell_hash(cell) && r.package == book.package
        }) {
            text.push_str(&format!(
                "Result: {:?} · {} · Device: {}\n\n",
                run.status,
                run.finished_at,
                run.serial.as_deref().unwrap_or("host")
            ));
            text.push_str(&fence(
                "text",
                &run.output
                    .iter()
                    .map(|e| format!("[{}] {}", e.kind, e.message))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
    }
    Ok(text)
}
fn fence(language: &str, code: &str) -> String {
    let fence = crate::report::fence(code);
    format!("{fence}{language}\n{code}\n{fence}\n\n")
}

pub(crate) use execution::execute as run;
pub(crate) use storage::directory;
