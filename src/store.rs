use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const MANIFEST: &str = "project.json";
const LEGACY: &str = "f1-project.json";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Apk {
    pub name: String,
    pub file: PathBuf,
    pub size: u64,
    #[serde(default)]
    pub package: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub path: PathBuf,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    pub apks: Vec<Apk>,
}
#[derive(Clone, Debug)]
pub struct Store {
    pub index: PathBuf,
    pub default_root: PathBuf,
}
impl Store {
    pub fn new() -> Result<Self> {
        let home = dirs::home_dir().context("Cannot determine home directory")?;
        Ok(Self {
            index: dirs::data_local_dir()
                .context("Cannot determine app data directory")?
                .join("f1tool/projects.json"),
            default_root: home.join("F1Projects"),
        })
    }
    fn paths(&self) -> Result<Vec<PathBuf>> {
        if !self.index.exists() {
            return Ok(vec![]);
        }
        serde_json::from_slice(&fs::read(&self.index)?)
            .with_context(|| format!("Cannot read project index: {}", self.index.display()))
    }
    pub fn load(&self) -> Result<(Vec<Project>, Vec<String>)> {
        let mut paths: Vec<_> = self
            .paths()?
            .into_iter()
            .map(|p| fs::canonicalize(&p).unwrap_or(p))
            .collect();
        if self.default_root.is_dir() {
            for entry in fs::read_dir(&self.default_root)?.flatten() {
                let path = fs::canonicalize(entry.path()).unwrap_or_else(|_| entry.path());
                if (path.join(MANIFEST).is_file() || path.join(LEGACY).is_file())
                    && !paths.contains(&path)
                {
                    paths.push(path);
                }
            }
        }
        let mut projects = vec![];
        let mut warnings = vec![];
        let ignored: Vec<PathBuf> = self.ignored()?;
        for path in paths {
            if ignored.contains(&path) {
                continue;
            }
            match read_project(&path) {
                Ok(p) => projects.push(p),
                Err(e) => warnings.push(format!("{}: {e}", path.display())),
            }
        }
        projects.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
        Ok((projects, warnings))
    }
    pub fn create(&self, name: &str, root: &Path, sources: &[PathBuf]) -> Result<Project> {
        self.create_progress(name, root, sources, &|_| {})
    }
    pub fn create_progress(
        &self,
        name: &str,
        root: &Path,
        sources: &[PathBuf],
        progress: &dyn Fn(Progress),
    ) -> Result<Project> {
        let _lock = crate::locking::Guard::acquire(&self.index.with_extension("lock"))?;
        let name = name.trim();
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.chars().any(|c| c.is_control() || "/\\:".contains(c))
        {
            bail!("Enter a project name without slashes, colons, or control characters.");
        }
        let mut paths = self.paths()?; // Never overwrite an unreadable registry.
        let mut ignored = self.ignored()?;
        for source in sources {
            validate_apk(source)?;
        }
        fs::create_dir_all(root).context("Cannot create project location")?;
        let root = fs::canonicalize(root)?;
        let destination = root.join(name);
        if destination.exists() {
            bail!("A folder named '{name}' already exists at this location.");
        }
        let staging = tempfile::Builder::new()
            .prefix(".f1-import-")
            .tempdir_in(&root)?;
        let apks = import_apks_progress(staging.path(), &destination, sources, progress)?;
        let now = Utc::now();
        let project = Project {
            version: 2,
            name: name.into(),
            path: destination.clone(),
            created_at: now,
            modified_at: now,
            apks,
        };
        atomic_json(&staging.path().join(MANIFEST), &project)?;
        // Reserve the final name without replacing an existing directory.
        fs::create_dir(&destination)
            .context("Project folder already exists or cannot be created")?;
        if let Err(error) = fs::rename(staging.path(), &destination) {
            let _ = fs::remove_dir(&destination);
            return Err(error.into());
        }
        paths.retain(|p| p != &destination);
        paths.push(destination.clone());
        ignored.retain(|p| p != &destination);
        if let Err(error) = atomic_json(&self.index.with_extension("ignored.json"), &ignored)
            .and_then(|_| atomic_json(&self.index, &paths))
        {
            let _ = fs::remove_dir_all(&destination);
            return Err(error.context("Cannot register project; creation rolled back"));
        }
        Ok(project)
    }
    pub fn add_apks(&self, project: &Project, sources: &[PathBuf]) -> Result<Project> {
        self.add_apks_progress(project, sources, &|_| {})
    }
    pub fn add_apks_progress(
        &self,
        project: &Project,
        sources: &[PathBuf],
        progress: &dyn Fn(Progress),
    ) -> Result<Project> {
        let _lock = crate::locking::Guard::acquire(&self.index.with_extension("lock"))?;
        if sources.is_empty() {
            bail!("Select at least one APK to import");
        }
        let mut updated = read_project(&project.path)?;
        if updated.version != 2 {
            bail!("Upgrade this project before adding APKs");
        }
        for source in sources {
            validate_apk(source)?;
        }
        let staging = tempfile::Builder::new()
            .prefix(".f1-import-")
            .tempdir_in(&project.path)?;
        let imported = import_apks_progress(staging.path(), &project.path, sources, progress)?;
        for apk in &imported {
            if project.path.join("Android").join(&apk.package).exists() {
                bail!("Package {} already exists in this project", apk.package);
            }
        }
        let mut published = vec![];
        let result = (|| -> Result<()> {
            fs::create_dir_all(project.path.join("Android"))?;
            for apk in &imported {
                let relative = PathBuf::from("Android").join(&apk.package);
                let destination = project.path.join(&relative);
                fs::rename(staging.path().join(&relative), &destination)?;
                published.push(destination);
            }
            updated.apks.extend(imported);
            updated.modified_at = Utc::now();
            atomic_json(&project.path.join(MANIFEST), &updated)?;
            Ok(())
        })();
        if let Err(error) = result {
            for path in published {
                let _ = fs::remove_dir_all(path);
            }
            return Err(error.context("APK import failed; existing project preserved"));
        }
        Ok(updated)
    }
    fn ignored(&self) -> Result<Vec<PathBuf>> {
        let path = self.index.with_extension("ignored.json");
        if path.exists() {
            Ok(serde_json::from_slice(&fs::read(path)?)?)
        } else {
            Ok(vec![])
        }
    }
    pub fn register(&self, path: &Path) -> Result<Project> {
        let _lock = crate::locking::Guard::acquire(&self.index.with_extension("lock"))?;
        let path = fs::canonicalize(path)?;
        let project = read_project(&path)?;
        let mut paths = self.paths()?;
        if !paths.contains(&path) {
            paths.push(path.clone());
        }
        let mut ignored = self.ignored()?;
        ignored.retain(|p| p != &path);
        atomic_json(&self.index.with_extension("ignored.json"), &ignored)?;
        atomic_json(&self.index, &paths)?;
        Ok(project)
    }
    /// Forget a registration without touching project contents. Default-root discovery honors this exclusion.
    pub fn remove(&self, project: &Project, delete_files: bool) -> Result<()> {
        let _lock = crate::locking::Guard::acquire(&self.index.with_extension("lock"))?;
        let path = fs::canonicalize(&project.path)?;
        let current = read_project(&path)?;
        ensure!(
            current.created_at == project.created_at,
            "Project changed; reload before removing"
        );
        let mut ignored = self.ignored()?;
        if !ignored.contains(&path) {
            ignored.push(path.clone());
        }
        let mut paths = self.paths()?;
        paths.retain(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()) != path);
        if delete_files {
            let default_root =
                fs::canonicalize(&self.default_root).unwrap_or_else(|_| self.default_root.clone());
            let home = dirs::home_dir().map(|p| fs::canonicalize(&p).unwrap_or(p));
            ensure!(
                path.parent().is_some()
                    && path.file_name().is_some()
                    && !default_root.starts_with(&path)
                    && home.is_none_or(|home| !home.starts_with(&path)),
                "Refusing unsafe project deletion"
            );
            fs::remove_dir_all(&path)
                .with_context(|| format!("Cannot delete {}", path.display()))?;
        }
        atomic_json(&self.index.with_extension("ignored.json"), &ignored)?;
        atomic_json(&self.index, &paths)?;
        Ok(())
    }
    pub fn rename(&self, project: &Project, name: &str) -> Result<Project> {
        let _lock = crate::locking::Guard::acquire(&self.index.with_extension("lock"))?;
        let name = name.trim();
        ensure!(
            !name.trim().is_empty() && !name.chars().any(char::is_control),
            "Enter a nonempty project name without control characters"
        );
        let (projects, _) = self.load()?;
        ensure!(
            !projects
                .iter()
                .any(|p| p.name == name && p.path != project.path),
            "Another registered project has that name"
        );
        let mut updated = read_project(&project.path)?;
        updated.name = name.trim().into();
        updated.modified_at = Utc::now();
        atomic_json(
            &updated.path.join(if updated.version == 1 {
                LEGACY
            } else {
                MANIFEST
            }),
            &updated,
        )?;
        Ok(updated)
    }
    pub fn touch(&self, project: &mut Project) -> Result<()> {
        let _lock = crate::locking::Guard::acquire(&self.index.with_extension("lock"))?;
        let now = Utc::now();
        let mut updated = project.clone();
        updated.modified_at = now;
        atomic_json(
            &project.path.join(if project.version == 1 {
                LEGACY
            } else {
                MANIFEST
            }),
            &updated,
        )?;
        project.modified_at = now;
        Ok(())
    }
}
pub fn read_project(path: &Path) -> Result<Project> {
    let manifest = if path.join(MANIFEST).exists() {
        MANIFEST
    } else {
        LEGACY
    };
    let mut p: Project = serde_json::from_slice(&fs::read(path.join(manifest))?)?;
    if p.version != 1 && p.version != 2 {
        bail!("Unsupported project format {}", p.version);
    }
    for apk in &p.apks {
        if apk.file.is_absolute()
            || apk
                .file
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            bail!("Invalid APK path in project metadata");
        }
    }
    p.path = path.to_path_buf();
    Ok(p)
}
#[derive(Clone, Debug)]
pub struct Progress {
    pub completed: usize,
    pub total: usize,
    pub stage: String,
    pub file: String,
}
fn import_apks_progress(
    staging: &Path,
    destination: &Path,
    sources: &[PathBuf],
    progress: &dyn Fn(Progress),
) -> Result<Vec<Apk>> {
    fs::create_dir_all(staging.join("Android"))?;
    let mut apks = vec![];
    for (index, source) in sources.iter().enumerate() {
        let update = |value: u8, stage: &str| {
            progress(Progress {
                completed: index * 100 + value as usize,
                total: sources.len() * 100 + 5,
                stage: stage.into(),
                file: source
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
            })
        };
        update(0, "Reading APK metadata");
        let info = crate::analysis::inspect(source)?;
        let relative = PathBuf::from("Android").join(&info.package);
        if staging.join(&relative).exists() {
            bail!(
                "Duplicate package {}: only one APK version per package is supported",
                info.package
            );
        }
        let package = crate::analysis::prepare_progress(
            source,
            &staging.join(&relative),
            &destination.join(&relative),
            info,
            &update,
        )?;
        apks.push(Apk {
            name: source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            file: relative.join("file.apk"),
            size: fs::metadata(source)?.len(),
            package,
        });
    }
    progress(Progress {
        completed: sources.len() * 100,
        total: sources.len() * 100 + 5,
        stage: "Publishing project data".into(),
        file: String::new(),
    });
    Ok(apks)
}
pub fn upgrade(project: Project) -> Result<Project> {
    upgrade_progress(project, &|_| {})
}
pub fn upgrade_progress(project: Project, progress: &dyn Fn(Progress)) -> Result<Project> {
    let _lock = crate::locking::Guard::acquire(&project.path.join(".f1-upgrade.lock"))?;
    let mut project = read_project(&project.path)?;
    if project.version == 2 {
        return Ok(project);
    }
    if project.path.join("Android").exists() {
        bail!("Cannot migrate: Android directory already exists; original project preserved");
    }
    let staging = tempfile::Builder::new()
        .prefix(".f1-upgrade-")
        .tempdir_in(&project.path)?;
    let sources: Vec<_> = project
        .apks
        .iter()
        .map(|a| project.path.join(&a.file))
        .collect();
    project.apks = import_apks_progress(staging.path(), &project.path, &sources, progress)?;
    project.version = 2;
    fs::rename(staging.path().join("Android"), project.path.join("Android"))?;
    if let Err(e) = atomic_json(&project.path.join(MANIFEST), &project) {
        let _ = fs::remove_dir_all(project.path.join("Android"));
        return Err(e);
    }
    Ok(project)
}
pub fn expand_path(value: &str) -> PathBuf {
    if value == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(value));
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return dirs::home_dir().unwrap_or_default().join(rest);
    }
    PathBuf::from(value)
}
pub fn is_apk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("apk"))
}
pub fn validate_apk(path: &Path) -> Result<()> {
    if !path.is_file() || !is_apk(path) {
        bail!("Choose an existing .apk file: {}", path.display());
    }
    let mut signature = [0; 4];
    fs::File::open(path)?
        .read_exact(&mut signature)
        .context("APK is empty or truncated")?;
    if signature != *b"PK\x03\x04" {
        bail!("File is not an APK / ZIP archive: {}", path.display());
    }
    Ok(())
}
fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("Missing parent directory")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, Store) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("data/index.json"),
            default_root: temp.path().join("projects"),
        };
        (temp, store)
    }
    #[test]
    fn permanent_removal_rejects_workspace_ancestors() {
        let (_temp, store) = setup();
        let mut project = store.create("Parent", &store.default_root, &[]).unwrap();
        project.path = fs::canonicalize(&store.default_root).unwrap();
        atomic_json(&project.path.join(MANIFEST), &project).unwrap();
        assert!(store.remove(&project, true).is_err());
        assert!(project.path.join("Parent/project.json").exists());
    }
    #[test]
    fn removed_projects_stay_forgotten_until_registered() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("data/projects.json"),
            default_root: temp.path().join("projects"),
        };
        let project = store
            .create("Keep files", &store.default_root, &[])
            .unwrap();
        store.remove(&project, false).unwrap();
        assert!(project.path.join(MANIFEST).exists());
        assert!(store.load().unwrap().0.is_empty());
        store.register(&project.path).unwrap();
        assert_eq!(store.load().unwrap().0.len(), 1);
        let renamed = store.rename(&project, "New name").unwrap();
        assert_eq!(renamed.path, project.path);
        assert_eq!(store.load().unwrap().0[0].name, "New name");
    }
    #[test]
    fn new_structure_and_duplicate_project_rejection() {
        let (_temp, store) = setup();
        let p = store.create("Audit", &store.default_root, &[]).unwrap();
        assert!(p.path.join("project.json").is_file());
        assert!(p.path.join("Android").is_dir());
        assert_eq!(read_project(&p.path).unwrap().version, 2);
        assert!(store.create("Audit", &store.default_root, &[]).is_err());
        assert_eq!(store.load().unwrap().0.len(), 1);
    }
    #[test]
    #[ignore = "requires aapt2, JADX and Java"]
    fn real_apk_import_and_legacy_upgrade() {
        let source = std::env::var_os("F1_TEST_APK")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/app.apk")
            });
        let (_temp, store) = setup();
        let project = store
            .create("Real", &store.default_root, std::slice::from_ref(&source))
            .unwrap();
        let apk = &project.apks[0];
        let base = project.path.join("Android").join(&apk.package);
        for file in [
            "file.apk",
            "Static/app_info.json",
            "Static/file_info.json",
            "Static/components.json",
            "Static/permissions.json",
            "Decompiler/resources/AndroidManifest.xml",
            "Decompiler/sources/com/f1/fixture/MainActivity.java",
        ] {
            assert!(base.join(file).is_file(), "Missing {file}");
        }
        assert_eq!(
            fs::read_to_string(base.join("Decompiler/status.txt")).unwrap(),
            "complete"
        );
        #[cfg(feature = "tui")]
        {
            let mut app = crate::app::App::new(store.clone());
            for (width, height) in [(120, 35), (64, 23)] {
                let mut terminal =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                        .unwrap();
                for page in [0, 1] {
                    app.page = page;
                    terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
                    let text: String = terminal
                        .backend()
                        .buffer()
                        .content
                        .iter()
                        .map(|c| c.symbol())
                        .collect();
                    assert!(text.contains(if page == 0 {
                        "Application Info"
                    } else {
                        "FILES"
                    }));
                }
            }
            let mut content = crate::content::Content::default();
            content.load(&project).unwrap();
            assert_eq!(content.info.package, "com.f1.fixture");
            assert!(content.code.iter().any(|l| l.contains("manifest")));
            content.key(0, crossterm::event::KeyCode::Tab).unwrap();
            content.key(0, crossterm::event::KeyCode::Down).unwrap();
            assert_eq!(content.focus, 1);
            assert_eq!(content.row[1], 1);
            let java = base.join("Decompiler/sources/com/f1/fixture/MainActivity.java");
            content.open(java).unwrap();
            assert!(content.code.iter().any(|l| l.contains("greeting")));
        }
        assert!(
            store
                .create(
                    "Duplicate",
                    &store.default_root,
                    &[source.clone(), source.clone()]
                )
                .is_err()
        );
        assert!(!store.default_root.join("Duplicate").exists());
        let legacy_path = store.default_root.join("Legacy");
        fs::create_dir_all(legacy_path.join("apks")).unwrap();
        fs::copy(&source, legacy_path.join("apks/original.apk")).unwrap();
        let mut legacy = project.clone();
        legacy.path = legacy_path.clone();
        legacy.version = 1;
        legacy.apks[0].file = "apks/original.apk".into();
        atomic_json(&legacy_path.join(LEGACY), &legacy).unwrap();
        let migrated = upgrade(read_project(&legacy_path).unwrap()).unwrap();
        assert_eq!(migrated.version, 2);
        assert!(legacy_path.join(MANIFEST).is_file());
        assert!(legacy_path.join(LEGACY).is_file());
        assert!(legacy_path.join("apks/original.apk").is_file());
        assert!(legacy_path.join(&migrated.apks[0].file).is_file());
    }
    #[test]
    fn invalid_input_does_not_create_project() {
        let (temp, store) = setup();
        for name in ["", "..", "../escape", "bad/name", "bad\nname"] {
            assert!(store.create(name, &store.default_root, &[]).is_err());
        }
        let invalid = temp.path().join("bad.apk");
        fs::write(&invalid, b"not an apk").unwrap();
        assert!(
            store
                .create("Audit", &store.default_root, &[invalid])
                .is_err()
        );
        assert!(!store.default_root.join("Audit").exists());
    }
    #[test]
    fn custom_locations_and_corrupt_index() {
        let (temp, store) = setup();
        let mut p = store
            .create("Custom", &temp.path().join("other"), &[])
            .unwrap();
        store.touch(&mut p).unwrap();
        assert_eq!(store.load().unwrap().0[0].path, p.path);
        fs::write(&store.index, b"broken").unwrap();
        assert!(store.create("Safe", &store.default_root, &[]).is_err());
        assert_eq!(fs::read(&store.index).unwrap(), b"broken");
    }
    #[test]
    fn failed_registration_rolls_back_project() {
        let (temp, mut store) = setup();
        let blocker = temp.path().join("not-a-directory");
        fs::write(&blocker, b"block").unwrap();
        store.index = blocker.join("index.json");
        assert!(store.create("Rollback", &store.default_root, &[]).is_err());
        assert!(!store.default_root.join("Rollback").exists());
    }
}
