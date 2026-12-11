//! Source-backed findings and scan reports. No frontend or AI transport owns storage.
pub mod cvss;
mod storage;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
pub use storage::{latest_report, load, remove, save, save_report};
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}
impl Severity {
    pub fn for_score(score: f64) -> Self {
        if score >= 9. {
            Self::Critical
        } else if score >= 7. {
            Self::High
        } else if score >= 4. {
            Self::Medium
        } else if score > 0. {
            Self::Low
        } else {
            Self::Info
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Critical => "Critical",
        }
    }
}
impl std::str::FromStr for Severity {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_lowercase().as_str() {
            "info" => Ok(Self::Info),
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "critical" => Ok(Self::Critical),
            _ => anyhow::bail!("Severity must be info, low, medium, high or critical"),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    pub severity: Severity,
    pub cvss_score: f64,
    #[serde(default)]
    pub cvss_vector: Option<String>,
    pub description: String,
}
impl Input {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.trim().is_empty()
                && self.name.len() <= 160
                && !self.name.chars().any(char::is_control),
            "Use a finding name of 1–160 bytes"
        );
        ensure!(
            self.cvss_score.is_finite()
                && (0.0..=10.0).contains(&self.cvss_score)
                && (self.cvss_score * 10. - (self.cvss_score * 10.).round()).abs() < 0.0001,
            "CVSS score must be 0–10 with at most one decimal"
        );
        ensure!(
            self.severity == Severity::for_score(self.cvss_score),
            "Severity does not match the CVSS score band"
        );
        if let Some(vector) = &self.cvss_vector {
            ensure!(
                (cvss::base(vector)? - self.cvss_score).abs() < 0.001,
                "CVSS score does not match its v3.1 base vector"
            );
        }
        ensure!(
            !self.description.trim().is_empty()
                && self.description.len() <= 16 * 1024
                && !self.description.contains('\0'),
            "Markdown description must contain 1 byte–16 KiB"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub file: String,
    pub source_hash: String,
    pub quote: String,
    pub start_line: usize,
    pub end_line: usize,
}
impl Evidence {
    pub fn validate(&self) -> Result<()> {
        let path = std::path::Path::new(&self.file);
        ensure!(
            !self.file.is_empty()
                && self.file.len() <= 4096
                && !path.is_absolute()
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "Invalid evidence path"
        );
        ensure!(
            self.source_hash.len() == 64 && self.source_hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid evidence hash"
        );
        ensure!(
            !self.quote.is_empty()
                && self.quote.len() <= 16 * 1024
                && self.start_line > 0
                && self.end_line >= self.start_line,
            "Invalid evidence quote/range"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub id: u64,
    pub data: Input,
    pub evidence: Evidence,
    pub origin: String,
    pub created_at: String,
    pub updated_at: String,
}
impl Finding {
    pub fn revision(&self) -> String {
        crate::dynamic::script_hash(&serde_json::to_string(self).unwrap())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Inventory {
    pub version: u32,
    pub next_id: u64,
    pub findings: Vec<Finding>,
}
impl Default for Inventory {
    fn default() -> Self {
        Self {
            version: 1,
            next_id: 1,
            findings: vec![],
        }
    }
}
impl Inventory {
    /// One ordering for every frontend: severity, score, name, stable ID.
    pub fn ordered_indices(&self) -> Vec<usize> {
        let mut items = (0..self.findings.len()).collect::<Vec<_>>();
        items.sort_by(|&a, &b| {
            let a = &self.findings[a];
            let b = &self.findings[b];
            b.data
                .severity
                .cmp(&a.data.severity)
                .then_with(|| b.data.cvss_score.total_cmp(&a.data.cvss_score))
                .then_with(|| a.data.name.cmp(&b.data.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        items
    }
    pub fn sorted(&self) -> Vec<&Finding> {
        self.ordered_indices()
            .into_iter()
            .map(|i| &self.findings[i])
            .collect()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub name: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanReport {
    pub version: u32,
    pub id: String,
    pub package: String,
    pub status: String,
    pub coverage: String,
    pub files_read: usize,
    pub findings_saved: usize,
    pub missing_tools: Vec<Gap>,
    pub finished_at: String,
}
impl ScanReport {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.coverage.len() <= 8192 && self.missing_tools.len() <= 32,
            "Invalid scan report"
        );
        for gap in &self.missing_tools {
            ensure!(
                !gap.name.trim().is_empty()
                    && gap.name.len() <= 128
                    && !gap.reason.trim().is_empty()
                    && gap.reason.len() <= 2048,
                "Invalid missing-tool entry"
            );
        }
        Ok(())
    }
    pub fn markdown(&self) -> String {
        let clean = |s: &str| s.replace('|', "\\|").replace(['\n', '\r'], " ");
        let mut text = format!(
            "\n\n### Scan coverage\n\n{} · {} files read · {} findings saved\n\n{}\n\n### Missing Tools / Functionality\n\n| Tool / Functionality | Why it was needed |\n| --- | --- |\n",
            self.status, self.files_read, self.findings_saved, self.coverage
        );
        if self.missing_tools.is_empty() {
            text.push_str(
                "| None reported | No capability gaps were reported for the work completed. |\n",
            );
        }
        for gap in &self.missing_tools {
            text.push_str(&format!(
                "| {} | {} |\n",
                clean(&gap.name),
                clean(&gap.reason)
            ));
        }
        text
    }
}
#[cfg(test)]
mod tests;
