//! Frontend-independent Dynamic workspaces, script storage and instrumentation.
pub mod component;
pub mod proxy;
pub mod session;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const TEMPLATE: &str = "// Custom Frida script. Console output appears in Output.\nJava.perform(function () {\n    console.log('Custom script ready');\n});\n";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Script {
    pub name: String,
    pub enabled: bool,
    pub source: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tab {
    #[serde(default)]
    pub target: Option<component::Target>,
    pub id: u64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub spawn: bool,
    pub builtins: Vec<String>,
    pub scripts: Vec<Script>,
    pub selected_script: usize,
}
impl Tab {
    pub fn new(id: u64, name: String) -> Self {
        Self {
            id,
            name,
            target: None,
            host: "127.0.0.1".into(),
            port: 8080,
            spawn: false,
            builtins: vec![],
            scripts: vec![Script {
                name: "custom.js".into(),
                enabled: false,
                source: TEMPLATE.into(),
            }],
            selected_script: 0,
        }
    }
    pub fn add_script(&mut self, name: String, source: String) -> Result<()> {
        let name = script_name(&name)?;
        ensure!(self.scripts.len() < 30, "Maximum 30 custom scripts");
        ensure!(source.len() <= 256 * 1024, "Script exceeds 256 KiB");
        ensure!(
            !self.scripts.iter().any(|s| s.name == name),
            "Script name already exists"
        );
        self.scripts.push(Script {
            name,
            source,
            enabled: true,
        });
        self.selected_script = self.scripts.len() - 1;
        Ok(())
    }
    pub fn remove_script(&mut self, index: usize) -> Result<()> {
        ensure!(self.scripts.len() > 1, "Keep at least one custom script");
        ensure!(index < self.scripts.len(), "Custom script was not found");
        self.scripts.remove(index);
        if index < self.selected_script {
            self.selected_script -= 1;
        }
        self.selected_script = self.selected_script.min(self.scripts.len() - 1);
        Ok(())
    }
    pub fn set_builtin(&mut self, id: &str, enabled: bool) -> Result<()> {
        ensure!(
            crate::scripts::valid_id(id),
            "Unknown built-in '{id}'; use dynamic builtin list"
        );
        self.builtins.retain(|s| s != id);
        if enabled {
            self.builtins.push(id.into());
        }
        Ok(())
    }
    pub fn toggle_builtin(&mut self, id: &str) {
        if self.builtins.iter().any(|s| s == id) {
            self.builtins.retain(|s| s != id);
        } else {
            self.builtins.push(id.into());
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub next_id: u64,
    pub version: u8,
    pub active: usize,
    pub tabs: Vec<Tab>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            next_id: 1,
            active: 0,
            tabs: vec![Tab::new(0, "Global".into())],
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unsupported Dynamic workspace version");
        ensure!(
            !self.tabs.is_empty() && self.tabs.len() <= 20 && self.active < self.tabs.len(),
            "Invalid Dynamic tabs"
        );
        ensure!(
            self.tabs[0].id == 0 && self.tabs[0].name == "Global",
            "Global must be the first Dynamic tab"
        );
        let mut ids = std::collections::HashSet::new();
        for tab in &self.tabs {
            ensure!(ids.insert(tab.id), "Duplicate Dynamic tab ID");
            valid_name(&tab.name)?;
            proxy::validate(&tab.host, tab.port)?;
            ensure!(
                tab.builtins.iter().all(|b| crate::scripts::valid_id(b)),
                "Unknown built-in script"
            );
            ensure!(
                !tab.scripts.is_empty()
                    && tab.scripts.len() <= 30
                    && tab.selected_script < tab.scripts.len(),
                "Invalid scripts"
            );
            let mut names = std::collections::HashSet::new();
            for script in &tab.scripts {
                valid_name(&script.name)?;
                ensure!(names.insert(&script.name), "Duplicate script name");
                ensure!(script.source.len() <= 256 * 1024, "Script exceeds 256 KiB");
            }
        }
        Ok(())
    }
    pub fn add_tab(&mut self, name: String) -> Result<()> {
        valid_name(&name)?;
        ensure!(self.tabs.len() < 20, "Maximum 20 Dynamic tabs");
        ensure!(
            !self.tabs.iter().any(|t| t.name == name),
            "Tab name already exists"
        );
        let id = self
            .tabs
            .iter()
            .map(|t| t.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .context("Tab ID exhausted")?
            .max(self.next_id);
        self.next_id = id.checked_add(1).context("Tab ID exhausted")?;
        self.tabs.push(Tab::new(id, name));
        self.active = self.tabs.len() - 1;
        Ok(())
    }
    pub fn send_component(
        &mut self,
        package: &str,
        component: &crate::manifest::Component,
    ) -> Result<()> {
        if let Some(index) = self.tabs.iter().position(|t| {
            t.target.as_ref().is_some_and(|target| {
                target.package == package && target.component.name == component.name
            })
        }) {
            self.active = index;
            return Ok(());
        }
        let short = component
            .name
            .rsplit('.')
            .next()
            .unwrap_or(&component.name)
            .to_string();
        let mut name = short.clone();
        let mut suffix = 2;
        while self.tabs.iter().any(|t| t.name == name) {
            name = format!("{short} ({suffix})");
            suffix += 1;
        }
        self.add_tab(name)?;
        self.tabs[self.active].target = Some(component::Target {
            package: package.into(),
            component: component.clone(),
            intent: component::Intent::from_component(component),
        });
        Ok(())
    }
    pub fn close_tab(&mut self, index: usize) -> Result<()> {
        ensure!(
            index > 0 && index < self.tabs.len(),
            "Global cannot be closed"
        );
        self.tabs.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        Ok(())
    }
}
pub fn script_name(name: &str) -> Result<String> {
    let name = name.trim();
    valid_name(name)?;
    ensure!(
        !name.contains(['/', '\\']) && name != ".js" && !name.starts_with('.'),
        "Enter a script filename without directories"
    );
    let name = if name.ends_with(".js") {
        name.to_string()
    } else {
        format!("{name}.js")
    };
    valid_name(&name)?;
    Ok(name)
}
pub fn script_path(base: &Path, tab: u64, name: &str) -> Result<PathBuf> {
    Ok(base
        .join("Dynamic/Scripts")
        .join(tab.to_string())
        .join(script_name(name)?))
}
pub fn valid_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && name.chars().count() <= 64
            && !name.chars().any(char::is_control),
        "Names must contain 1–64 printable characters"
    );
    Ok(())
}
pub fn script_hash(source: &str) -> String {
    digest(source.as_bytes())
}
pub struct ImportedScript {
    pub config: Config,
    pub revision: String,
    pub name: String,
}
/// Import reviewed code as a separate, disabled script, preserving all existing files.
pub fn import_script(base: &Path, tab_id: u64, name: &str, source: &str) -> Result<ImportedScript> {
    ensure!(
        !source.trim().is_empty() && source.len() <= 256 * 1024 && !source.contains('\0'),
        "Script must contain 1 byte–256 KiB of JavaScript"
    );
    let name = script_name(name)?;
    let stem = name.strip_suffix(".js").unwrap();
    let (mut config, fingerprint) = load(base)?;
    config.active = config
        .tabs
        .iter()
        .position(|t| t.id == tab_id)
        .context("Dynamic tab was not found")?;
    let tab = &mut config.tabs[config.active];
    let mut name = name.clone();
    let mut suffix = 2;
    while tab.scripts.iter().any(|s| s.name == name) {
        name = format!("{stem}-{suffix}.js");
        suffix += 1;
    }
    tab.add_script(name.clone(), source.into())?;
    tab.scripts[tab.selected_script].enabled = false;
    let revision = save(base, &config, fingerprint.as_deref())?;
    Ok(ImportedScript {
        config,
        revision,
        name,
    })
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn path(base: &Path) -> PathBuf {
    base.join("Dynamic/workspace.json")
}
pub fn load(base: &Path) -> Result<(Config, Option<String>)> {
    if let Ok(meta) = fs::metadata(path(base)) {
        ensure!(meta.is_file(), "Dynamic workspace must be a regular file");
    }
    let file = match fs::File::open(path(base)) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Config::default(), None)),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        fs::canonicalize(path(base))?.starts_with(fs::canonicalize(base)?),
        "Dynamic workspace resolves outside this application"
    );
    let mut bytes = Vec::new();
    file.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "Dynamic workspace exceeds 16 MiB"
    );
    let mut config: Config =
        serde_json::from_slice(&bytes).context("Cannot read Dynamic workspace")?;
    for tab in &mut config.tabs {
        for script in &mut tab.scripts {
            script.name = script_name(&script.name)?;
        }
    }
    config.validate()?;
    let mut revision = bytes;
    for tab in &mut config.tabs {
        for script in &mut tab.scripts {
            let path = script_path(base, tab.id, &script.name)?;
            if path.exists() {
                ensure!(
                    fs::metadata(&path)?.is_file(),
                    "Dynamic script must be a regular file"
                );
                ensure!(
                    fs::canonicalize(&path)?.starts_with(fs::canonicalize(base)?),
                    "Dynamic script resolves outside this application"
                );
                let mut contents = String::new();
                fs::File::open(path)?
                    .take(256 * 1024 + 1)
                    .read_to_string(&mut contents)?;
                ensure!(contents.len() <= 256 * 1024, "Script exceeds 256 KiB");
                revision.extend_from_slice(&serde_json::to_vec(&contents)?);
                script.source = contents;
            }
        }
    }
    Ok((config, Some(digest(&revision))))
}
fn checked_destination(base: &Path, destination: &Path) -> Result<()> {
    let root = fs::canonicalize(base)?;
    let mut ancestor = destination;
    while !ancestor.try_exists()? {
        ancestor = ancestor.parent().context("Invalid Dynamic destination")?;
    }
    ensure!(
        fs::canonicalize(ancestor)?.starts_with(root),
        "Dynamic destination resolves outside this application"
    );
    Ok(())
}
/// Compare-and-swap prevents a TUI and command session silently overwriting edits.
pub fn save(base: &Path, config: &Config, expected: Option<&str>) -> Result<String> {
    config.validate()?;
    fs::create_dir_all(base)?;
    let target = path(base);
    checked_destination(base, &target)?;
    let _lock = crate::locking::Guard::acquire(&target.with_extension("transaction.lock"))?;
    save_locked(base, config, expected)
}
fn save_locked(base: &Path, config: &Config, expected: Option<&str>) -> Result<String> {
    config.validate()?;
    for tab in &config.tabs {
        for script in &tab.scripts {
            checked_destination(base, &script_path(base, tab.id, &script.name)?)?;
        }
    }
    let target = path(base);
    let (_, actual) = load(base)?;
    ensure!(
        actual.as_deref() == expected,
        "Dynamic workspace changed in another session; reload before saving"
    );
    let bytes = serde_json::to_vec_pretty(config)?;
    ensure!(
        bytes.len() <= 16 * 1024 * 1024,
        "Dynamic workspace exceeds 16 MiB"
    );
    for tab in &config.tabs {
        for script in &tab.scripts {
            let path = script_path(base, tab.id, &script.name)?;
            if fs::read(&path).is_ok_and(|bytes| bytes == script.source.as_bytes()) {
                continue;
            }
            fs::create_dir_all(path.parent().unwrap())?;
            let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            use std::io::Write;
            file.write_all(script.source.as_bytes())?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|e| e.error)?;
        }
    }
    crate::api::write_json(&target, config)?;
    load(base)?.1.context("Saved Dynamic workspace is missing")
}
pub fn delete_script(base: &Path, tab_id: u64, name: &str, hash: &str) -> Result<(Config, String)> {
    let _lock = crate::locking::Guard::acquire(&path(base).with_extension("transaction.lock"))?;
    let (mut config, revision) = load(base)?;
    let index = config
        .tabs
        .iter()
        .position(|t| t.id == tab_id)
        .context("Dynamic tab was not found")?;
    let tab = &mut config.tabs[index];
    let selected = tab
        .scripts
        .iter()
        .position(|s| s.name == name)
        .context("Script was not found")?;
    ensure!(
        script_hash(&tab.scripts[selected].source) == hash,
        "Script changed; review it before deleting"
    );
    let file = script_path(base, tab_id, name)?;
    checked_destination(base, &file)?;
    tab.remove_script(selected)?;
    let revision = save_locked(base, &config, revision.as_deref())?;
    if file.exists() {
        fs::remove_file(file)?;
    }
    Ok((config, revision))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_imports_preserve_sources_and_always_start_disabled() {
        let temp = tempfile::tempdir().unwrap();
        let first = import_script(
            temp.path(),
            0,
            "codeshare-fixture.js",
            "console.log('one');",
        )
        .unwrap();
        let second = import_script(
            temp.path(),
            0,
            "codeshare-fixture.js",
            "console.log('two');",
        )
        .unwrap();
        assert_ne!(first.name, second.name);
        let (config, _) = load(temp.path()).unwrap();
        let tab = &config.tabs[0];
        assert_eq!(tab.scripts[0].source, TEMPLATE);
        assert_eq!(tab.scripts[1].source, "console.log('one');");
        assert!(!tab.scripts[1].enabled);
        assert_eq!(tab.scripts[2].source, "console.log('two');");
        assert!(!tab.scripts[2].enabled);
        assert!(import_script(temp.path(), 0, "../../escape", "test").is_err());
    }
    #[test]
    fn workspace_roundtrip_conflict_and_protected_global() {
        let dir = tempfile::tempdir().unwrap();
        let (mut c, f) = load(dir.path()).unwrap();
        c.add_tab("Second".into()).unwrap();
        c.tabs[1].scripts[0].source = "console.log('λ');".into();
        let rev = save(dir.path(), &c, f.as_deref()).unwrap();
        assert!(save(dir.path(), &c, None).is_err());
        assert_eq!(
            load(dir.path()).unwrap().0.tabs[1].scripts[0].source,
            c.tabs[1].scripts[0].source
        );
        assert!(c.close_tab(0).is_err());
        c.close_tab(1).unwrap();
        save(dir.path(), &c, Some(&rev)).unwrap();
    }
}
