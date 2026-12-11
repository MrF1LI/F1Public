//! Bounded, resumable AI naming workflow. Frontends only configure, observe, and stop it.
mod model;
mod plan;
mod run;
mod storage;
#[cfg(test)]
mod tests;
use crate::{
    api::{Application, Workspace},
    renames::Change,
};
use anyhow::{Result, ensure};
pub use plan::build_plan;
pub use run::Run;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub priorities: Vec<String>,
    pub max_depth: usize,
    pub max_classes: usize,
    pub max_renames: usize,
    pub max_rounds: usize,
    pub confidence: f64,
    pub include_libraries: bool,
    pub dry_run: bool,
    pub profile: Option<String>,
    pub resume: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            priorities: vec![],
            max_depth: 3,
            max_classes: 30,
            max_renames: 60,
            max_rounds: 3,
            confidence: 0.85,
            include_libraries: false,
            dry_run: false,
            profile: None,
            resume: false,
        }
    }
}
impl Options {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.max_depth <= 16
                && (1..=500).contains(&self.max_classes)
                && (1..=1000).contains(&self.max_renames),
            "Limits: depth 0–16, classes 1–500, renames 1–1000"
        );
        ensure!(
            (1..=20).contains(&self.max_rounds),
            "Rounds per class must be 1–20"
        );
        ensure!(
            self.confidence.is_finite() && (0.5..=1.).contains(&self.confidence),
            "Confidence must be between 0.5 and 1"
        );
        ensure!(
            self.priorities.len() <= 100
                && self.priorities.iter().all(|p| !p.trim().is_empty()
                    && p.len() <= 512
                    && !p.chars().any(char::is_control)),
            "Specify at most 100 valid priorities"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Running,
    Complete,
    Cancelled,
    Failed,
    Limited,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub class: String,
    pub file: PathBuf,
    pub depth: usize,
    pub reason: String,
    pub methods: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
    pub status: Status,
    pub summary: String,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub apk_hash: String,
    pub tasks: Vec<Task>,
    pub missing: Vec<String>,
    pub limited: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dependency {
    pub class: String,
    pub file: PathBuf,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub class: String,
    pub symbol: String,
    pub target: serde_json::Value,
    pub old_name: String,
    pub new_name: String,
    pub reason: String,
    pub confidence: f64,
    pub applied: bool,
    pub error: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    pub version: u32,
    pub job: String,
    pub package: String,
    pub apk_hash: String,
    pub options: Options,
    pub status: Status,
    pub tasks: Vec<Task>,
    pub decisions: Vec<Decision>,
    pub missing: Vec<String>,
    pub limited: bool,
    pub updated_at: String,
    pub message: String,
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Progress {
        message: String,
        completed: usize,
        total: usize,
        renamed: usize,
    },
    Renamed {
        change: Box<Change>,
    },
    Finished {
        status: Status,
        message: String,
    },
}
impl Workspace {
    pub fn plan_deobfuscation(&self, app: &Application, options: &Options) -> Result<Plan> {
        options.validate()?;
        self.check_cancel()?;
        let graph = self.class_graph(app)?;
        build_plan(app, &graph, options)
    }
    pub fn start_deobfuscation(&self, app: &Application, options: Options) -> Result<Run> {
        Run::start(self.clone(), app.clone(), options)
    }
    pub fn deobfuscation_status(&self, app: &Application) -> Result<Option<Checkpoint>> {
        storage::load(&app.decompiler())
    }
    pub fn stop_deobfuscation(&self, app: &Application) -> Result<String> {
        storage::stop(&app.decompiler())
    }
}
