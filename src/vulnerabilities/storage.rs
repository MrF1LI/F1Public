use super::*;
use anyhow::Context;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
fn folder(base: &Path) -> Result<PathBuf> {
    let root = fs::canonicalize(base)?;
    let path = root.join("Vulnerabilities");
    if path.exists() {
        ensure!(
            fs::symlink_metadata(&path)?.file_type().is_dir(),
            "Invalid Vulnerabilities directory"
        );
    } else {
        fs::create_dir(&path)?;
    }
    Ok(path)
}
fn path(base: &Path) -> Result<PathBuf> {
    Ok(folder(base)?.join("findings.json"))
}
fn read(path: &Path) -> Result<Inventory> {
    if !path.exists() {
        return Ok(Inventory::default());
    }
    ensure!(
        fs::symlink_metadata(path)?.file_type().is_file()
            && fs::metadata(path)?.len() <= 8 * 1024 * 1024,
        "Invalid findings file"
    );
    let inventory: Inventory = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        inventory.version == 1 && inventory.findings.len() <= 2000,
        "Unsupported findings inventory"
    );
    let mut ids = std::collections::BTreeSet::new();
    for finding in &inventory.findings {
        ensure!(ids.insert(finding.id), "Duplicate finding ID");
        finding.data.validate()?;
        finding.evidence.validate()?;
        ensure!(
            finding.id > 0 && finding.id < inventory.next_id,
            "Invalid finding ID"
        );
    }
    Ok(inventory)
}
pub fn load(base: &Path) -> Result<Inventory> {
    let path = base.join("Vulnerabilities/findings.json");
    if !path.exists() {
        return Ok(Inventory::default());
    }
    let _ = folder(base)?;
    read(&path)
}
fn write(path: &Path, data: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(data)?;
    ensure!(
        bytes.len() <= 8 * 1024 * 1024,
        "Vulnerability data exceeds 8 MiB"
    );
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Invalid vulnerability path")?)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub fn save(
    base: &Path,
    input: Input,
    evidence: Evidence,
    origin: &str,
    update: Option<(u64, &str)>,
) -> Result<Finding> {
    input.validate()?;
    evidence.validate()?;
    ensure!(
        !origin.is_empty() && origin.len() <= 32 && !origin.chars().any(char::is_control),
        "Invalid finding origin"
    );
    let path = path(base)?;
    let _lock = crate::locking::Guard::try_acquire(&path.with_extension("lock"))?;
    let mut inventory = read(&path)?;
    let now = chrono::Utc::now().to_rfc3339();
    let saved = if let Some((id, revision)) = update {
        let finding = inventory
            .findings
            .iter_mut()
            .find(|f| f.id == id)
            .context("Finding not found")?;
        ensure!(
            finding.revision() == revision,
            "Finding changed; reload before editing"
        );
        finding.data = input;
        finding.evidence = evidence;
        finding.updated_at = now;
        finding.clone()
    } else {
        if let Some(existing) = inventory.findings.iter().find(|f| {
            f.data.name.eq_ignore_ascii_case(&input.name)
                && f.evidence.file == evidence.file
                && f.evidence.quote == evidence.quote
        }) {
            return Ok(existing.clone());
        }
        ensure!(inventory.findings.len() < 2000, "Finding limit reached");
        let id = inventory.next_id;
        inventory.next_id = id.checked_add(1).context("Finding IDs exhausted")?;
        let finding = Finding {
            id,
            data: input,
            evidence,
            origin: origin.into(),
            created_at: now.clone(),
            updated_at: now,
        };
        inventory.findings.push(finding.clone());
        finding
    };
    write(&path, &inventory)?;
    Ok(saved)
}
pub fn remove(base: &Path, id: u64, revision: &str) -> Result<()> {
    let path = path(base)?;
    let _lock = crate::locking::Guard::try_acquire(&path.with_extension("lock"))?;
    let mut inventory = read(&path)?;
    let finding = inventory
        .findings
        .iter()
        .find(|f| f.id == id)
        .context("Finding not found")?;
    ensure!(
        finding.revision() == revision,
        "Finding changed; reload before removing"
    );
    inventory.findings.retain(|f| f.id != id);
    write(&path, &inventory)
}
pub fn save_report(base: &Path, report: &ScanReport) -> Result<()> {
    report.validate()?;
    ensure!(
        serde_json::to_vec_pretty(report)?.len() <= 128 * 1024,
        "Scan report exceeds 128 KiB"
    );
    let path = folder(base)?.join("scan-report.json");
    let _lock = crate::locking::Guard::try_acquire(&path.with_extension("lock"))?;
    write(&path, report)
}
pub fn latest_report(base: &Path) -> Result<Option<ScanReport>> {
    let path = base.join("Vulnerabilities/scan-report.json");
    if !path.exists() {
        return Ok(None);
    }
    let _ = folder(base)?;
    ensure!(
        fs::symlink_metadata(&path)?.file_type().is_file()
            && fs::metadata(&path)?.len() <= 128 * 1024,
        "Invalid scan report"
    );
    let report: ScanReport = serde_json::from_slice(&fs::read(path)?)?;
    report.validate()?;
    Ok(Some(report))
}
