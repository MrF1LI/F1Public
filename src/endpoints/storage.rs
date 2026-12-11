use super::*;
use anyhow::Context;
use std::{fs, io::Write};
const MAX_SIZE: u64 = 16 * 1024 * 1024;
pub(super) fn directory(base: &Path, create: bool) -> Result<PathBuf> {
    let base = fs::canonicalize(base)?;
    let dir = base.join("API");
    match fs::symlink_metadata(&dir) {
        Ok(m) => ensure!(
            m.is_dir() && !m.is_symlink(),
            "API folder must be a real directory"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if create {
                fs::create_dir(&dir)?
            }
        }
        Err(e) => return Err(e.into()),
    };
    Ok(dir)
}
fn regular(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            ensure!(
                m.is_file() && !m.is_symlink() && m.len() <= MAX_SIZE,
                "Invalid API inventory file"
            );
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
pub fn load(base: &Path) -> Result<Inventory> {
    let path = directory(base, false)?.join("endpoints.json");
    if !regular(&path)? {
        return Ok(Inventory::default());
    }
    let value: Inventory = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        value.version == 1
            && value.endpoints.len() <= 20000
            && value.base_urls.len() <= 20000
            && value.adjustments.len() <= 20000,
        "Unsupported API inventory"
    );
    Ok(value)
}
pub(super) fn transaction(
    base: &Path,
    cancel: &AtomicBool,
    edit: impl FnOnce(&mut Inventory) -> Result<()>,
) -> Result<Inventory> {
    let dir = directory(base, true)?;
    let lock = dir.join(".endpoints.lock");
    regular(&lock)?;
    let _guard = crate::locking::Guard::acquire_cancellable(&lock, cancel)?;
    check(cancel)?;
    let mut data = load(base)?;
    edit(&mut data)?;
    ensure!(
        data.endpoints.len() <= 20000 && data.adjustments.len() <= 20000,
        "API inventory limit reached"
    );
    let bytes = serde_json::to_vec_pretty(&data)?;
    ensure!(
        bytes.len() as u64 <= MAX_SIZE,
        "API inventory exceeds 16 MiB"
    );
    let dest = dir.join("endpoints.json");
    regular(&dest)?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    check(cancel)?;
    temp.persist(dest).map_err(|e| e.error)?;
    Ok(data)
}
pub fn merge_scan(base: &Path, scan: Inventory, cancel: &AtomicBool) -> Result<Inventory> {
    transaction(base, cancel, |current| {
        let preserved: Vec<_> = current
            .endpoints
            .iter()
            .filter(|e| e.origin != Origin::Code)
            .cloned()
            .collect();
        let mut adjustments = std::mem::take(&mut current.adjustments);
        let mut scan = scan;
        let mut applied = std::collections::BTreeSet::new();
        scan.endpoints = scan
            .endpoints
            .into_iter()
            .filter_map(|entry| {
                if let Some(edit) = adjustments.get(&entry.id)
                    && edit.original_revision == entry.revision()
                {
                    applied.insert(entry.id.clone());
                    edit.replacement.clone()
                } else {
                    Some(entry)
                }
            })
            .collect();
        adjustments.retain(|id, _| applied.contains(id));
        scan.adjustments = adjustments;
        *current = scan;
        current.endpoints.extend(preserved);
        Ok(())
    })
}
pub fn put(base: &Path, entry: Endpoint, cancel: &AtomicBool) -> Result<Inventory> {
    transaction(base, cancel, |data| {
        if let Some(existing) = data.endpoints.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            data.endpoints.push(entry);
        }
        Ok(())
    })
}
pub fn remove(base: &Path, id: &str, cancel: &AtomicBool) -> Result<Inventory> {
    delete(base, id, None, "Removed by user", None, cancel)
}
pub(super) fn remember(
    data: &mut Inventory,
    old: &Endpoint,
    replacement: Option<Endpoint>,
    reason: &str,
    evidence: Option<Evidence>,
) {
    if old.origin == Origin::Code {
        let original_revision = data
            .adjustments
            .get(&old.id)
            .map(|e| e.original_revision.clone())
            .unwrap_or_else(|| old.revision());
        data.adjustments.insert(
            old.id.clone(),
            Adjustment {
                original_revision,
                replacement,
                reason: reason.into(),
                evidence,
            },
        );
    }
}
pub fn update(base: &Path, id: &str, edit: Edit, cancel: &AtomicBool) -> Result<Inventory> {
    let mut entry = endpoint(edit.input, Origin::Manual, None)?;
    transaction(base, cancel, |data| {
        let i = data
            .endpoints
            .iter()
            .position(|e| e.id == id)
            .context("Endpoint not found")?;
        let old = data.endpoints[i].clone();
        ensure!(
            old.revision() == edit.expected_revision,
            "Endpoint changed; reload before editing"
        );
        entry.id = old.id.clone();
        entry.origin = old.origin.clone();
        entry.kind = old.kind.clone();
        entry.evidence = old.evidence.clone();
        entry.validation = edit.validation;
        entry.captured = old.captured.clone().filter(|_| {
            entry.method == old.method && entry.path == old.path && entry.base_urls == old.base_urls
        });
        remember(
            data,
            &old,
            Some(entry.clone()),
            "Endpoint edited",
            entry.validation.clone(),
        );
        data.endpoints[i] = entry;
        Ok(())
    })
}
pub fn remove_reviewed(
    base: &Path,
    id: &str,
    expected: &str,
    reason: &str,
    evidence: Evidence,
    cancel: &AtomicBool,
) -> Result<Inventory> {
    ensure!(
        !reason.trim().is_empty() && reason.len() <= 4096,
        "Explain why this finding is incorrect"
    );
    delete(base, id, Some(expected), reason, Some(evidence), cancel)
}
fn delete(
    base: &Path,
    id: &str,
    expected: Option<&str>,
    reason: &str,
    evidence: Option<Evidence>,
    cancel: &AtomicBool,
) -> Result<Inventory> {
    transaction(base, cancel, |data| {
        let i = data
            .endpoints
            .iter()
            .position(|e| e.id == id)
            .context("Endpoint not found")?;
        let old = data.endpoints[i].clone();
        ensure!(
            expected.is_none_or(|v| v == old.revision()),
            "Endpoint changed; reload before removing"
        );
        remember(data, &old, None, reason, evidence);
        data.endpoints.remove(i);
        Ok(())
    })
}
