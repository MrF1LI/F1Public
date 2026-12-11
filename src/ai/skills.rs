//! Declarative, user-managed task skills. Skills grant access only to existing F1 tools;
//! they cannot add executable handlers, bypass write policy, or authorize execution.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_FILE: u64 = 512 * 1024;
const MAX_INSTRUCTIONS: usize = 16 * 1024;
const MAX_CUSTOM: usize = 32;
pub const ENDPOINT_REVIEW_PROMPT: &str = "Analyze and clean the complete saved API endpoint inventory using the endpoint-review skill. Inspect every page, read declaration and configuration evidence, apply justified corrections and removals with the project tools, preserve unresolved uncertainty, and report completed changes and unreviewed items. Do not make network requests.";
const BUILTINS: &[&str] = &[
    include_str!("skills/analysis.json"),
    include_str!("skills/vulnerability-scan.json"),
    include_str!("skills/endpoints.json"),
    include_str!("skills/endpoint-review.json"),
    include_str!("skills/dynamic.json"),
    include_str!("skills/poc.json"),
    include_str!("skills/poc-run.json"),
    include_str!("skills/deobfuscation.json"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskKind {
    #[default]
    Chat,
    Analyze,
    WritePoc,
    RunPoc,
    Deobfuscate,
    DiscoverApi,
    CleanApi,
    ScanVulnerabilities,
}
impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Analyze => "analyze",
            Self::WritePoc => "write-poc",
            Self::RunPoc => "run-poc",
            Self::Deobfuscate => "deobfuscate",
            Self::DiscoverApi => "discover-api",
            Self::CleanApi => "clean-api",
            Self::ScanVulnerabilities => "scan-vulnerabilities",
        }
    }
    fn defaults(self) -> &'static [&'static str] {
        match self {
            Self::Chat => &["analysis", "dynamic", "poc", "deobfuscation"],
            Self::Analyze => &["analysis"],
            Self::WritePoc => &["analysis", "dynamic", "poc"],
            Self::RunPoc => &["poc-run"],
            Self::Deobfuscate => &["analysis", "deobfuscation"],
            Self::DiscoverApi => &["endpoints"],
            Self::CleanApi => &["endpoint-review"],
            Self::ScanVulnerabilities => &["analysis", "dynamic", "vulnerability-scan"],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skill {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub tools: Vec<String>,
}
impl Skill {
    fn validate(&self, known: &BTreeSet<String>) -> Result<()> {
        ensure!(self.version == 1, "Unsupported AI skill version");
        valid_id(&self.id)?;
        for (label, value, limit) in [
            ("name", &self.name, 120),
            ("description", &self.description, 1024),
            ("instructions", &self.instructions, MAX_INSTRUCTIONS),
        ] {
            ensure!(
                !value.trim().is_empty() && value.len() <= limit,
                "AI skill {label} must contain 1–{limit} bytes"
            );
            ensure!(
                !value
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
                "AI skill {label} contains unsupported control characters"
            );
            if label != "instructions" {
                ensure!(
                    !value.chars().any(char::is_control),
                    "AI skill {label} must be a single line"
                );
            }
        }
        ensure!(
            self.tools.len() <= 64,
            "AI skills may reference at most 64 tools"
        );
        let mut seen = BTreeSet::new();
        for tool in &self.tools {
            ensure!(
                !tool.is_empty()
                    && tool.len() <= 80
                    && tool.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
                "AI skill tool names must contain 1–80 letters, digits or underscores"
            );
            ensure!(
                known.contains(tool),
                "AI skill '{}' references unknown tool '{tool}'",
                self.id
            );
            ensure!(
                seen.insert(tool),
                "AI skill '{}' repeats tool '{tool}'",
                self.id
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    #[serde(flatten)]
    pub skill: Skill,
    pub enabled: bool,
    pub built_in: bool,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Resolved {
    pub ids: Vec<String>,
    pub instructions: String,
    pub tools: BTreeSet<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    skills: Vec<Skill>,
    disabled: Vec<String>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            skills: Vec::new(),
            disabled: Vec::new(),
        }
    }
}

/// Installed skill state is separate from provider credentials and project data.
/// Mutations use a lock plus revision comparison so concurrent writers cannot lose changes.
pub struct Catalog {
    pub path: PathBuf,
    known: BTreeSet<String>,
    state: State,
    fingerprint: Option<String>,
    entries: Vec<Entry>,
}
impl Catalog {
    pub fn load(store: &super::Store, known_names: &[&str]) -> Result<Self> {
        let path = store.path.with_file_name("ai-skills.json");
        Self::read(path, known_names.iter().map(|s| (*s).to_owned()).collect())
    }
    fn read(path: PathBuf, known: BTreeSet<String>) -> Result<Self> {
        let (state, fingerprint) = match read_regular(&path, MAX_FILE)? {
            Some(bytes) => (
                serde_json::from_slice(&bytes).map_err(|_| {
                    anyhow::anyhow!(
                        "AI skill catalog is invalid; the original file has been preserved"
                    )
                })?,
                Some(hash(&bytes)),
            ),
            None => (State::default(), None),
        };
        let mut catalog = Self {
            path,
            known,
            state,
            fingerprint,
            entries: Vec::new(),
        };
        catalog.rebuild()?;
        Ok(catalog)
    }
    fn rebuild(&mut self) -> Result<()> {
        ensure!(
            self.state.version == 1,
            "Unsupported AI skill catalog version"
        );
        ensure!(
            self.state.skills.len() <= MAX_CUSTOM,
            "At most {MAX_CUSTOM} custom AI skills may be installed"
        );
        let mut ids = BTreeSet::new();
        let mut entries = Vec::new();
        // The built-in manifests and installed manifests follow the same schema and validation.
        for text in BUILTINS {
            entries.push(Entry {
                skill: serde_json::from_str(text).context("Invalid bundled AI skill")?,
                enabled: true,
                built_in: true,
            });
        }
        entries.extend(self.state.skills.iter().cloned().map(|skill| Entry {
            skill,
            enabled: true,
            built_in: false,
        }));
        for entry in &mut entries {
            entry.skill.validate(&self.known)?;
            ensure!(
                ids.insert(entry.skill.id.clone()),
                "Duplicate or reserved AI skill ID '{}'",
                entry.skill.id
            );
            entry.enabled = !self.state.disabled.contains(&entry.skill.id);
        }
        let mut disabled = BTreeSet::new();
        for id in &self.state.disabled {
            valid_id(id)?;
            ensure!(
                ids.contains(id),
                "Disabled AI skill '{id}' is not installed"
            );
            ensure!(disabled.insert(id), "Duplicate disabled AI skill '{id}'");
        }
        self.entries = entries;
        Ok(())
    }
    pub fn list(&self) -> Vec<Entry> {
        self.entries.clone()
    }
    pub fn show(&self, id: &str) -> Result<&Entry> {
        valid_id(id)?;
        self.entries
            .iter()
            .find(|s| s.skill.id == id)
            .with_context(|| format!("AI skill '{id}' is not installed"))
    }
    /// Explicit extra skills supplement the task defaults. A disabled requested capability is
    /// an actionable error; casual chat simply omits disabled default skills.
    pub fn resolve(&self, task: TaskKind, explicit: &[String]) -> Result<Resolved> {
        ensure!(
            explicit.len() <= MAX_CUSTOM,
            "Select at most {MAX_CUSTOM} extra AI skills"
        );
        let mut ids = Vec::new();
        for id in task
            .defaults()
            .iter()
            .copied()
            .chain(explicit.iter().map(String::as_str))
        {
            if ids.iter().any(|existing| existing == id) {
                continue;
            }
            let entry = self.show(id)?;
            if !entry.enabled {
                ensure!(
                    task == TaskKind::Chat && !explicit.iter().any(|s| s == id),
                    "AI skill '{id}' is disabled; enable it with f1 ai skill enable {id}"
                );
                continue;
            }
            ids.push(id.to_owned());
        }
        let mut resolved = Resolved::default();
        for id in ids {
            let entry = self.show(&id)?;
            resolved.instructions.push_str(&format!(
                "\nSkill: {} ({})\n{}\n",
                entry.skill.name, id, entry.skill.instructions
            ));
            resolved.tools.extend(entry.skill.tools.iter().cloned());
            resolved.ids.push(id);
        }
        ensure!(
            resolved.instructions.len() <= 64 * 1024,
            "Selected AI skill instructions exceed 64 KiB; select fewer skills"
        );
        Ok(resolved)
    }
    pub fn install(&mut self, file: &Path, replace: bool) -> Result<Entry> {
        let bytes = read_regular(file, 32 * 1024)?.context("AI skill manifest not found")?;
        let skill: Skill = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!("AI skill manifest is invalid; expected F1 skill JSON version 1")
        })?;
        skill.validate(&self.known)?;
        if let Ok(entry) = self.show(&skill.id) {
            ensure!(!entry.built_in, "Built-in AI skills cannot be replaced");
            ensure!(
                replace,
                "AI skill '{}' is already installed; pass --replace to update it",
                skill.id
            );
        }
        let id = skill.id.clone();
        let mut state = self.state.clone();
        if let Some(old) = state.skills.iter_mut().find(|s| s.id == id) {
            *old = skill;
        } else {
            state.skills.push(skill);
        }
        self.commit(state)?;
        Ok(self.show(&id)?.clone())
    }
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<Entry> {
        self.show(id)?;
        let mut state = self.state.clone();
        state.disabled.retain(|s| s != id);
        if !enabled {
            state.disabled.push(id.to_owned());
        }
        self.commit(state)?;
        Ok(self.show(id)?.clone())
    }
    pub fn remove(&mut self, id: &str) -> Result<Entry> {
        let removed = self.show(id)?.clone();
        ensure!(
            !removed.built_in,
            "Built-in AI skills cannot be removed; disable the skill instead"
        );
        let mut state = self.state.clone();
        state.skills.retain(|s| s.id != id);
        state.disabled.retain(|s| s != id);
        self.commit(state)?;
        Ok(removed)
    }
    fn commit(&mut self, state: State) -> Result<()> {
        let parent = self
            .path
            .parent()
            .context("Invalid AI skill catalog path")?;
        fs::create_dir_all(parent)?;
        ensure!(
            fs::symlink_metadata(parent)?.file_type().is_dir(),
            "AI skill catalog directory must be a real directory"
        );
        let lock = self.path.with_extension("lock");
        if let Ok(metadata) = fs::symlink_metadata(&lock) {
            ensure!(
                metadata.file_type().is_file(),
                "AI skill lock must be a regular file"
            );
        }
        let _guard = crate::locking::Guard::try_acquire(&lock)?;
        let current = Self::read(self.path.clone(), self.known.clone())?;
        ensure!(
            current.fingerprint == self.fingerprint,
            "AI skills changed in another F1 process; reload before saving"
        );
        let mut next = Self {
            path: self.path.clone(),
            known: self.known.clone(),
            state,
            fingerprint: self.fingerprint.clone(),
            entries: Vec::new(),
        };
        next.rebuild()?;
        let bytes = serde_json::to_vec_pretty(&next.state)?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE,
            "AI skill catalog exceeds 512 KiB"
        );
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(&self.path).map_err(|e| e.error)?;
        next.fingerprint = Some(hash(&bytes));
        *self = next;
        Ok(())
    }
}
fn valid_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id.bytes().next().is_some_and(|c| c.is_ascii_lowercase())
            && id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
        "AI skill IDs must start with a lowercase letter and contain at most 64 lowercase letters, digits or hyphens"
    );
    Ok(())
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn read_regular(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) => ensure!(
            m.file_type().is_file() && m.len() <= limit,
            "AI skill input must be a regular file no larger than {limit} bytes"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut bytes = Vec::new();
    options
        .open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "AI skill input exceeds {limit} bytes"
    );
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, super::super::Store, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let store = super::super::Store {
            path: dir.path().join("ai-settings.json"),
        };
        let names: BTreeSet<String> = BUILTINS
            .iter()
            .flat_map(|s| serde_json::from_str::<Skill>(s).unwrap().tools)
            .collect();
        (dir, store, names.into_iter().collect())
    }
    fn load(store: &super::super::Store, names: &[String]) -> Catalog {
        Catalog::load(store, &names.iter().map(String::as_str).collect::<Vec<_>>()).unwrap()
    }
    fn custom() -> Skill {
        Skill {
            version: 1,
            id: "ctf-helper".into(),
            name: "CTF helper".into(),
            description: "Follow app dependencies".into(),
            instructions: "Inspect source evidence and explain the next step.".into(),
            tools: vec!["read_file".into()],
        }
    }
    #[test]
    fn task_defaults_are_explicit_and_skills_are_deduplicated() {
        let (_dir, store, names) = fixture();
        let catalog = load(&store, &names);
        assert!(!catalog.path.exists());
        let chat = catalog.resolve(TaskKind::Chat, &[]).unwrap();
        assert!(chat.tools.contains("put_poc_cell") && chat.tools.contains("rename_symbol"));
        let analyze = catalog
            .resolve(TaskKind::Analyze, &["analysis".into()])
            .unwrap();
        assert_eq!(analyze.ids, ["analysis"]);
        assert!(
            !analyze.tools.contains("put_poc_cell")
                && !analyze.tools.contains("run_dynamic_script")
        );
        assert!(
            catalog
                .resolve(TaskKind::WritePoc, &[])
                .unwrap()
                .tools
                .contains("put_poc_cell")
        );
    }
    #[test]
    fn install_update_disable_remove_and_reload_are_atomic() {
        let (dir, store, names) = fixture();
        let mut catalog = load(&store, &names);
        let source = dir.path().join("custom.json");
        let mut skill = custom();
        fs::write(&source, serde_json::to_vec(&skill).unwrap()).unwrap();
        assert!(catalog.install(&source, false).unwrap().enabled);
        assert!(catalog.install(&source, false).is_err());
        skill.instructions = "Read manifest before conclusions.".into();
        fs::write(&source, serde_json::to_vec(&skill).unwrap()).unwrap();
        assert_eq!(
            catalog.install(&source, true).unwrap().skill.instructions,
            skill.instructions
        );
        catalog.set_enabled("ctf-helper", false).unwrap();
        assert!(
            catalog
                .resolve(TaskKind::Chat, &["ctf-helper".into()])
                .is_err()
        );
        let mut reloaded = load(&store, &names);
        assert!(!reloaded.show("ctf-helper").unwrap().enabled);
        reloaded.set_enabled("ctf-helper", true).unwrap();
        assert!(
            reloaded
                .resolve(TaskKind::Analyze, &["ctf-helper".into()])
                .unwrap()
                .tools
                .contains("read_file")
        );
        reloaded.remove("ctf-helper").unwrap();
        assert!(load(&store, &names).show("ctf-helper").is_err());
    }
    #[test]
    fn stale_catalog_cannot_overwrite_another_writer() {
        let (_dir, store, names) = fixture();
        let mut first = load(&store, &names);
        let mut stale = load(&store, &names);
        first.set_enabled("dynamic", false).unwrap();
        assert!(
            stale
                .set_enabled("poc", false)
                .unwrap_err()
                .to_string()
                .contains("another F1 process")
        );
        assert!(load(&store, &names).show("poc").unwrap().enabled);
    }
    #[test]
    fn protected_builtins_unknown_tools_and_disabled_tasks_are_rejected() {
        let (dir, store, names) = fixture();
        let mut catalog = load(&store, &names);
        assert!(catalog.remove("analysis").is_err());
        let source = dir.path().join("bad.json");
        fs::write(&source, BUILTINS[0]).unwrap();
        assert!(catalog.install(&source, true).is_err());
        let mut skill = custom();
        skill.tools.push("shell_exec".into());
        fs::write(&source, serde_json::to_vec(&skill).unwrap()).unwrap();
        assert!(
            catalog
                .install(&source, false)
                .unwrap_err()
                .to_string()
                .contains("unknown tool")
        );
        catalog.set_enabled("poc", false).unwrap();
        assert!(
            !catalog
                .resolve(TaskKind::Chat, &[])
                .unwrap()
                .tools
                .contains("create_poc")
        );
        assert!(catalog.resolve(TaskKind::WritePoc, &[]).is_err());
        assert!(catalog.resolve(TaskKind::Chat, &["poc".into()]).is_err());
        assert!(
            catalog
                .resolve(TaskKind::Chat, &["missing".into()])
                .is_err()
        );
    }
    #[test]
    fn malformed_catalog_and_traversal_ids_are_preserved_and_rejected() {
        let (dir, store, names) = fixture();
        let mut catalog = load(&store, &names);
        let source = dir.path().join("bad.json");
        let mut skill = custom();
        skill.id = "../outside".into();
        fs::write(&source, serde_json::to_vec(&skill).unwrap()).unwrap();
        assert!(catalog.install(&source, false).is_err());
        fs::write(&catalog.path, b"{invalid").unwrap();
        assert!(
            Catalog::load(
                &store,
                &names.iter().map(String::as_str).collect::<Vec<_>>()
            )
            .is_err()
        );
        assert_eq!(fs::read(&catalog.path).unwrap(), b"{invalid");
    }
    #[cfg(unix)]
    #[test]
    fn symlinked_catalog_and_imports_are_rejected() {
        use std::os::unix::fs::symlink;
        let (dir, store, names) = fixture();
        let mut catalog = load(&store, &names);
        let source = dir.path().join("skill.json");
        fs::write(&source, serde_json::to_vec(&custom()).unwrap()).unwrap();
        let link = dir.path().join("link.json");
        symlink(&source, &link).unwrap();
        assert!(catalog.install(&link, false).is_err());
        symlink(&source, &catalog.path).unwrap();
        assert!(
            Catalog::load(
                &store,
                &names.iter().map(String::as_str).collect::<Vec<_>>()
            )
            .is_err()
        );
    }
}
