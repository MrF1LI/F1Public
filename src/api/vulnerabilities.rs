use super::*;
use crate::vulnerabilities::{self, Evidence, Finding, Input, Inventory, ScanReport};
/// Exact source evidence used for a finding; coordinates are resolved and verified by Workspace.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceQuote {
    pub file: PathBuf,
    pub source_hash: String,
    pub quote: String,
}
impl SourceQuote {
    pub fn new(file: impl AsRef<Path>, source_hash: &str, quote: &str) -> Self {
        Self {
            file: file.as_ref().to_owned(),
            source_hash: source_hash.into(),
            quote: quote.into(),
        }
    }
}
impl Workspace {
    pub fn vulnerabilities(&self, app: &Application) -> Result<Inventory> {
        self.check_cancel()?;
        vulnerabilities::load(&app.base)
    }
    pub fn vulnerability_report(&self, app: &Application) -> Result<Option<ScanReport>> {
        vulnerabilities::latest_report(&app.base)
    }
    pub fn save_vulnerability(
        &self,
        app: &Application,
        input: Input,
        evidence: SourceQuote,
        origin: &str,
        update: Option<(u64, &str)>,
    ) -> Result<Finding> {
        self.check_cancel()?;
        let SourceQuote {
            file,
            source_hash,
            quote,
        } = evidence;
        input.validate()?;
        ensure!(quote.len() <= 16 * 1024, "Evidence quote exceeds 16 KiB");
        let source = self.source(app, &file)?;
        ensure!(
            source.source_hash() == source_hash,
            "Source changed; read current evidence"
        );
        let (start, end) = annotations::locate(&source.code, &quote)?;
        let file = source
            .path
            .strip_prefix(fs::canonicalize(app.decompiler())?)?
            .to_string_lossy()
            .replace('\\', "/");
        let evidence = Evidence {
            file,
            source_hash,
            quote,
            start_line: start.line + 1,
            end_line: end.line + usize::from(end.column > 0),
        };
        vulnerabilities::save(&app.base, input, evidence, origin, update)
    }
    pub fn remove_vulnerability(&self, app: &Application, id: u64, revision: &str) -> Result<()> {
        self.check_cancel()?;
        vulnerabilities::remove(&app.base, id, revision)
    }
    pub fn ai_vulnerability_context(&self, app: &Application) -> Result<AiTaskContext> {
        self.check_cancel()?;
        Ok(AiTaskContext {
            task: crate::ai::skills::TaskKind::ScanVulnerabilities,
            prompt: format!(
                "Scan application {} for source-supported vulnerabilities using only enabled F1 tools. Start with metadata/manifest, components and API configuration; prioritize reachable first-party code, then trace dependencies. Validate when supported under the configured execution policy, respecting missing inputs and target limits. Save findings using save_vulnerability. Finish with record_scan_coverage: report coverage limits and missing tools/functionality honestly; do not claim exhaustive coverage from partial inspection.",
                app.apk.package
            ),
            selection: None,
            source_hash: String::new(),
        })
    }
}
