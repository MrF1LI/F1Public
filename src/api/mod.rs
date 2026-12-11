//! Application API. Frontends resolve a workspace context, call these operations,
//! and render returned values/events. No terminal prompting or printing lives here.
mod actions;
mod ai_poc;
mod ai_poc_run;
mod android;
mod endpoints;
pub use ai_poc::{AiPocContext, AiPocScope, AiTaskContext};
mod dynamic_commands;
mod instrumentation;
mod poc;
mod renames;
use crate::{
    analysis, annotations, device, editor_session, manifest, source,
    store::{self, Apk, Project, Store},
};
use anyhow::{Context, Result, bail, ensure};
pub use instrumentation::{
    DynamicExecution, DynamicScriptInput, ExecutionResult, PreparedExecution, SavedScript,
};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
#[derive(Clone)]
pub struct Workspace {
    pub store: Store,
    pub cancel: Arc<AtomicBool>,
}
#[derive(Clone, Debug)]
pub struct Application {
    pub project: Project,
    pub apk: Apk,
    pub base: PathBuf,
}
impl Application {
    pub fn decompiler(&self) -> PathBuf {
        self.base.join("Decompiler")
    }
    pub fn apk_path(&self) -> PathBuf {
        self.project.path.join(&self.apk.file)
    }
}
#[derive(Debug, Serialize)]
pub struct ApplicationSelection {
    pub package: String,
}
#[derive(Debug, Serialize)]
pub struct StaticInfo {
    pub app: analysis::AppInfo,
    pub file: analysis::FileInfo,
    pub components: Vec<manifest::Component>,
    pub permissions: Vec<manifest::Permission>,
    pub manifest_error: Option<String>,
    pub webviews: Option<crate::webviews::Report>,
    pub webviews_error: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct AnalysisReport {
    pub package: String,
    pub completed: bool,
    pub status: String,
    pub components: usize,
    pub permissions: usize,
    pub webviews: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct SearchResult {
    pub file: PathBuf,
    pub line: Option<usize>,
    pub column: usize,
    pub text: String,
    pub annotation_id: Option<u64>,
    pub category: Option<annotations::Category>,
}
#[derive(Debug, Serialize)]
pub struct SearchResults {
    pub results: Vec<SearchResult>,
    pub limited: bool,
    pub skipped: usize,
}
#[derive(Debug, Serialize)]
pub struct AnnotationRecord {
    pub file: PathBuf,
    #[serde(flatten)]
    pub annotation: annotations::Annotation,
}
/// Evidence for an additive annotation. The excerpt must uniquely match this source version.
#[derive(Clone, Debug, serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedAnnotation {
    pub source_hash: String,
    pub quote: String,
    pub category: annotations::Category,
    pub description: String,
}
#[derive(Debug, Serialize)]
pub struct AnnotationChange {
    pub annotation: annotations::Annotation,
    pub created: bool,
}
impl Workspace {
    pub fn new() -> Result<Self> {
        Ok(Self::with_store(Store::new()?))
    }
    pub fn with_store(store: Store) -> Self {
        Self {
            store,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }
    pub fn check_cancel(&self) -> Result<()> {
        ensure!(
            !self.cancel.load(Ordering::Relaxed),
            "Operation interrupted"
        );
        Ok(())
    }
    pub fn list(&self) -> Result<(Vec<Project>, Vec<String>)> {
        self.store.load()
    }
    pub fn project(&self, selector: Option<&str>) -> Result<Project> {
        if let Some(selector) = selector {
            let path = store::expand_path(selector);
            if path.is_dir() {
                return store::read_project(&fs::canonicalize(path)?);
            }
            let (projects, _) = self.list()?;
            let mut matches = projects.into_iter().filter(|p| p.name == selector);
            let project = matches.next().with_context(|| {
                format!("Project '{selector}' was not found; use f1 project list")
            })?;
            ensure!(
                matches.next().is_none(),
                "Several projects have that name; pass the full project path"
            );
            return Ok(project);
        }
        let mut dir = std::env::current_dir()?;
        loop {
            if dir.join(store::MANIFEST).is_file() || dir.join("f1-project.json").is_file() {
                return store::read_project(&dir);
            }
            if !dir.pop() {
                break;
            }
        }
        self.list()?
            .0
            .into_iter()
            .next()
            .context("No project selected. Use --project NAME or f1 project use NAME")
    }
    pub fn create(&self, name: &str, path: &Path, apks: &[PathBuf]) -> Result<Project> {
        self.check_cancel()?;
        self.store.create(name, path, apks)
    }
    pub fn add_apks(&self, project: &Project, apks: &[PathBuf]) -> Result<Project> {
        self.check_cancel()?;
        self.store.add_apks(project, apks)
    }
    pub fn use_project(&self, project: &Project) -> Result<Project> {
        let mut project = project.clone();
        self.store.touch(&mut project)?;
        Ok(project)
    }
    /// Persist the selected APK independently of any frontend.
    pub fn select_application(
        &self,
        project: &Project,
        package: &str,
    ) -> Result<ApplicationSelection> {
        let app = self.application(project, Some(package))?;
        let state = editor_session::load_project(&project.path)?;
        let page = state.page;
        editor_session::save_project(
            &project.path,
            &editor_session::ProjectState {
                version: 2,
                package: app.apk.package.clone(),
                page,
                module_focus: state.module_focus,
            },
        )?;
        Ok(ApplicationSelection {
            package: app.apk.package,
        })
    }
    pub fn application(&self, project: &Project, package: Option<&str>) -> Result<Application> {
        let saved = editor_session::load_project(&project.path).ok();
        let package = package.or_else(|| {
            saved
                .as_ref()
                .map(|s| s.package.as_str())
                .filter(|s| !s.is_empty())
        });
        let apk = if let Some(package) = package {
            project
                .apks
                .iter()
                .find(|a| a.package == package)
                .with_context(|| format!("Package '{package}' is not in this project"))?
        } else {
            ensure!(
                project.apks.len() == 1,
                "Choose an APK with --package PACKAGE ({} applications in project)",
                project.apks.len()
            );
            &project.apks[0]
        };
        let base = project
            .path
            .join(&apk.file)
            .parent()
            .context("Invalid APK path")?
            .to_owned();
        Ok(Application {
            project: project.clone(),
            apk: apk.clone(),
            base,
        })
    }
    pub fn applications(
        &self,
        project: &Project,
        package: Option<&str>,
        all: bool,
    ) -> Result<Vec<Application>> {
        if all {
            project
                .apks
                .iter()
                .map(|a| self.application(project, Some(&a.package)))
                .collect()
        } else {
            Ok(vec![self.application(project, package)?])
        }
    }
    pub fn info(&self, app: &Application) -> Result<StaticInfo> {
        load_static(&app.base)
    }
    pub fn decompile(&self, app: &Application) -> Result<AnalysisReport> {
        self.check_cancel()?;
        analysis::decompile_cancellable(&app.apk_path(), &app.decompiler(), &self.cancel)?;
        let status = fs::read_to_string(app.decompiler().join("status.txt"))?;
        let (components, permissions) = manifest::load(&app.base).unwrap_or_default();
        Ok(AnalysisReport {
            package: app.apk.package.clone(),
            completed: status.trim() == "complete",
            status,
            components: components.len(),
            permissions: permissions.len(),
            webviews: crate::webviews::load(&app.base)?
                .map(|r| r.entries.len())
                .unwrap_or(0),
        })
    }
    pub fn analyze(&self, app: &Application) -> Result<AnalysisReport> {
        self.check_cancel()?;
        let info = analysis::inspect(&app.apk_path())?;
        let file = analysis::file_info(&app.apk_path(), app.apk_path(), app.apk.name.clone())?;
        write_json(&app.base.join("Static/app_info.json"), &info)?;
        write_json(&app.base.join("Static/file_info.json"), &file)?;
        let (components, permissions) = manifest::analyze(&app.base)?;
        self.scan_webviews(app)?;
        Ok(AnalysisReport {
            package: app.apk.package.clone(),
            completed: true,
            status: "Static metadata refreshed".into(),
            components: components.len(),
            permissions: permissions.len(),
            webviews: crate::webviews::load(&app.base)?
                .map(|r| r.entries.len())
                .unwrap_or(0),
        })
    }
    pub fn scan_webviews(&self, app: &Application) -> Result<crate::webviews::Report> {
        self.check_cancel()?;
        let root = app.decompiler();
        let _lock = if root.exists() {
            ensure!(
                fs::symlink_metadata(&root)?.is_dir()
                    && fs::canonicalize(&root)?.starts_with(fs::canonicalize(&app.base)?),
                "Decompiler is outside the application"
            );
            Some(crate::locking::Guard::acquire_cancellable(
                &root.join(".f1-analysis.lock"),
                &self.cancel,
            )?)
        } else {
            None
        };
        crate::webviews::analyze(&app.base, &self.cancel)
    }
    pub fn webviews(&self, app: &Application) -> Result<Option<crate::webviews::Report>> {
        self.check_cancel()?;
        crate::webviews::load(&app.base)
    }
    pub fn source(&self, app: &Application, path: &Path) -> Result<source::File> {
        source::read(&app.decompiler(), path)
    }
    pub fn files(&self, app: &Application) -> Result<Vec<source::Entry>> {
        source::list_cancellable(&app.decompiler(), &self.cancel)
    }
    pub fn annotations(
        &self,
        app: &Application,
        path: &Path,
    ) -> Result<Vec<annotations::Annotation>> {
        let file = self.source(app, path)?;
        let data = annotations::Annotations::load(&app.decompiler(), &file.path, &file.code);
        if let Some(error) = data.error {
            bail!(error);
        }
        Ok(data.items)
    }
    pub fn annotate(
        &self,
        app: &Application,
        path: &Path,
        category: annotations::Category,
        start: annotations::Position,
        end: annotations::Position,
        description: String,
    ) -> Result<annotations::Annotation> {
        let file = self.source(app, path)?;
        let mut data = annotations::Annotations::load(&app.decompiler(), &file.path, &file.code);
        data.apply_description(category, start, end, description, &file.code)?;
        data.items
            .into_iter()
            .find(|a| a.active && a.start == start && a.end == end)
            .context("Annotation was not saved")
    }
    /// Add a source-verified annotation through the same store as manual TUI/CLI actions.
    pub fn annotate_verified(
        &self,
        app: &Application,
        path: &Path,
        input: VerifiedAnnotation,
        origin: annotations::Origin,
    ) -> Result<AnnotationChange> {
        self.check_cancel()?;
        let file = self.source(app, path)?;
        ensure!(
            file.source_hash() == input.source_hash,
            "Source changed; read it again before annotating"
        );
        ensure!(
            !input.description.trim().is_empty() && input.description.len() <= 16384,
            "Annotation description must contain 1 byte–16 KiB"
        );
        ensure!(
            !input
                .description
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
            "Annotation description contains unsupported control characters"
        );
        let (start, end) = annotations::locate(&file.code, &input.quote)?;
        let mut data = annotations::Annotations::load(&app.decompiler(), &file.path, &file.code);
        if let Some(error) = &data.error {
            bail!("{error}");
        }
        self.check_cancel()?;
        let created = data.create_description(
            annotations::NewAnnotation {
                category: input.category,
                start,
                end,
                description: input.description,
                origin,
            },
            &file.code,
        )?;
        let annotation = data
            .items
            .into_iter()
            .find(|a| a.active && a.start == start && a.end == end)
            .context("Annotation was not saved")?;
        Ok(AnnotationChange {
            annotation,
            created,
        })
    }
    pub fn edit_annotation(
        &self,
        app: &Application,
        path: &Path,
        id: u64,
        category: Option<annotations::Category>,
        description: Option<String>,
    ) -> Result<annotations::Annotation> {
        let file = self.source(app, path)?;
        let mut data = annotations::Annotations::load(&app.decompiler(), &file.path, &file.code);
        let item = data
            .items
            .iter()
            .find(|a| a.id == id)
            .context("Annotation ID was not found")?
            .clone();
        ensure!(
            item.active,
            "Stale annotation cannot be edited until its selected text is restored"
        );
        data.apply_description(
            category.unwrap_or(item.category),
            item.start,
            item.end,
            description.unwrap_or(item.description),
            &file.code,
        )?;
        Ok(data.items.into_iter().find(|a| a.id == id).unwrap())
    }
    pub fn remove_annotation(&self, app: &Application, path: &Path, id: u64) -> Result<()> {
        let file = self.source(app, path)?;
        let mut data = annotations::Annotations::load(&app.decompiler(), &file.path, &file.code);
        let index = data
            .items
            .iter()
            .position(|a| a.id == id)
            .context("Annotation ID was not found")?;
        data.remove(index, &file.code)
    }
    pub fn undo_annotations(
        &self,
        app: &Application,
        path: &Path,
    ) -> Result<Vec<annotations::Annotation>> {
        let file = self.source(app, path)?;
        let mut data = annotations::Annotations::load(&app.decompiler(), &file.path, &file.code);
        data.undo(&file.code)?;
        Ok(data.items)
    }
    pub fn search(
        &self,
        project: &Project,
        package: Option<&str>,
        query: &str,
        names: bool,
    ) -> Result<SearchResults> {
        let roots: Vec<_> = project
            .apks
            .iter()
            .filter(|a| package.is_none_or(|p| p == a.package))
            .map(|a| {
                project
                    .path
                    .join(&a.file)
                    .parent()
                    .unwrap()
                    .join("Decompiler")
            })
            .collect();
        ensure!(!roots.is_empty(), "No APKs match this search");
        let batch = if let Some(filter) = crate::search::annotation_query(query) {
            annotations::search_all(&roots, filter, &self.cancel)
        } else {
            crate::search::scan(&roots, query, !names, &self.cancel)
        };
        Ok(search_results(batch))
    }
    pub fn device(&self, app: &Application, serial: Option<&str>) -> Result<device::Client> {
        device::Client::connect_with(
            device::adb_path(),
            &app.apk.package,
            self.device_selection(serial)?.as_deref(),
            &self.cancel,
        )
    }
    pub fn launch(
        &self,
        app: &Application,
        serial: Option<&str>,
        activity: Option<&str>,
    ) -> Result<String> {
        let info = self.info(app)?;
        let activity = activity
            .or(info.app.launcher.as_deref())
            .context("No launcher activity is available; pass --activity")?;
        crate::item_actions::launch_on(
            &device::adb_path(),
            &app.apk.package,
            activity,
            self.device_selection(serial)?.as_deref(),
            &self.cancel,
        )
    }
    /// Launch an exported manifest component using its type and default parameters.
    pub fn launch_component(
        &self,
        app: &Application,
        serial: Option<&str>,
        name: &str,
    ) -> Result<String> {
        self.check_cancel()?;
        let info = self.info(app)?;
        ensure!(
            info.manifest_error.is_none(),
            "Decoded manifest is unavailable or invalid"
        );
        let name = manifest::full_name(&app.apk.package, name);
        let component = info
            .components
            .iter()
            .find(|c| manifest::full_name(&app.apk.package, &c.name) == name)
            .context("Component not found in the selected APK")?;
        crate::dynamic::component::launch_default(
            &app.apk.package,
            component,
            self.device_selection(serial)?.as_deref(),
            &self.cancel,
        )
    }
    pub fn install(
        &self,
        app: &Application,
        serial: Option<&str>,
        events: &mpsc::Sender<crate::install::Event>,
    ) -> Result<String> {
        crate::install::run(
            &app.apk_path(),
            self.device_selection(serial)?.as_deref(),
            &self.cancel,
            events,
        )
    }
    pub fn memory(
        &self,
        app: &Application,
        serial: Option<&str>,
        text: &str,
        encoding: &str,
        events: &mpsc::Sender<crate::memory::Event>,
    ) -> Result<()> {
        ensure!(
            !text.is_empty() && text.len() <= 256,
            "Enter 1–256 UTF-8 bytes"
        );
        ensure!(
            ["both", "UTF-8", "UTF-16LE"].contains(&encoding),
            "Unknown encoding"
        );
        crate::memory::bridge(
            self.device_selection(serial)?.as_deref().unwrap_or(""),
            &app.apk.package,
            text,
            encoding,
            &self.cancel,
            events,
        )
    }
    pub fn dynamic(&self, app: &Application) -> Result<(crate::dynamic::Config, Option<String>)> {
        crate::dynamic::load(&app.base)
    }
    pub fn save_dynamic(
        &self,
        app: &Application,
        config: &crate::dynamic::Config,
        fingerprint: Option<&str>,
    ) -> Result<String> {
        self.check_cancel()?;
        crate::dynamic::save(&app.base, config, fingerprint)
    }
    pub fn dynamic_run(
        &self,
        app: &Application,
        tab: crate::dynamic::Tab,
        serial: Option<String>,
    ) -> Result<crate::dynamic::session::Run> {
        self.check_cancel()?;
        crate::dynamic::session::Run::start_with_options(
            tab,
            app.apk.package.clone(),
            self.device_selection(serial.as_deref())?,
            Some(self.cancel.clone()),
            crate::dynamic::session::RunOptions {
                event_capacity: None,
                wait_seconds: 0,
                library: Some(crate::scripts::Store::for_workspace(&self.store)),
            },
        )
    }
    pub fn tabs(&self, app: &Application) -> Result<editor_session::Session> {
        editor_session::load(&app.decompiler())
    }
    pub fn open_file(
        &self,
        app: &Application,
        path: &Path,
        cursor: annotations::Position,
    ) -> Result<editor_session::Session> {
        let file = self.source(app, path)?;
        let relative = file
            .path
            .strip_prefix(fs::canonicalize(app.decompiler())?)?
            .to_owned();
        let mut session = self.tabs(app)?;
        let mut cursor = cursor;
        cursor.line = cursor.line.min(file.code.len().saturating_sub(1));
        cursor.column = cursor.column.min(
            file.code
                .get(cursor.line)
                .map(|s| s.chars().count())
                .unwrap_or(0),
        );
        if let Some(buffer) = session.buffers.iter_mut().find(|b| b.file == relative) {
            buffer.cursor = cursor;
            buffer.scroll = cursor.line;
        } else {
            ensure!(session.buffers.len() < 100, "Maximum 100 open files");
            session.buffers.push(editor_session::Buffer {
                file: relative.clone(),
                cursor,
                scroll: cursor.line,
                column: 0,
            });
        }
        session.active = Some(relative);
        session.fingerprint = editor_session::save_checked(
            &app.decompiler(),
            &session.buffers,
            session.active.clone(),
            session.fingerprint.as_deref(),
        )?;
        editor_session::save_project(
            &app.project.path,
            &editor_session::ProjectState {
                version: 2,
                package: app.apk.package.clone(),
                page: 1,
                module_focus: editor_session::load_project(&app.project.path)?.module_focus,
            },
        )?;
        Ok(session)
    }
    pub fn close_file(&self, app: &Application, path: &Path) -> Result<editor_session::Session> {
        let path = source::path(&app.decompiler(), path)?
            .strip_prefix(fs::canonicalize(app.decompiler())?)?
            .to_owned();
        let mut session = self.tabs(app)?;
        let old = session.buffers.len();
        session.buffers.retain(|b| b.file != path);
        ensure!(session.buffers.len() != old, "File is not open");
        if session.active.as_ref() == Some(&path) {
            session.active = session.buffers.first().map(|b| b.file.clone());
        }
        session.fingerprint = editor_session::save_checked(
            &app.decompiler(),
            &session.buffers,
            session.active.clone(),
            session.fingerprint.as_deref(),
        )?;
        Ok(session)
    }
}
pub fn load_static(base: &Path) -> Result<StaticInfo> {
    load_static_inner(base, true)
}
fn load_static_inner(base: &Path, refresh: bool) -> Result<StaticInfo> {
    let mut app: analysis::AppInfo = serde_json::from_slice(
        &static_bytes(base, "app_info.json")
            .context("Application metadata is missing; run f1 analyze static")?,
    )?;
    let file = serde_json::from_slice(
        &static_bytes(base, "file_info.json")
            .context("File metadata is missing; run f1 analyze static")?,
    )?;
    let (components, permissions, manifest_error) = match if refresh {
        manifest::load(base)
    } else {
        manifest::inspect(base)
    } {
        Ok((c, p)) => (c, p, None),
        Err(e) => (vec![], vec![], Some(format!("{e:#}"))),
    };
    if app.launcher.as_ref().is_none_or(|s| s.trim().is_empty())
        && let Ok(Some(launcher)) = manifest::launcher(base)
    {
        app.launcher = Some(launcher);
        if refresh {
            write_json(&base.join("Static/app_info.json"), &app)?;
        }
    }
    let (webviews, webviews_error) = match crate::webviews::load(base) {
        Ok(report) => (report, None),
        Err(e) => (None, Some(e.to_string())),
    };
    Ok(StaticInfo {
        webviews,
        webviews_error,
        app,
        file,
        components,
        permissions,
        manifest_error,
    })
}
pub fn write_json<T: Serialize>(path: &Path, data: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _lock = crate::locking::Guard::acquire(&path.with_extension("lock"))?;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    use std::io::Write;
    file.write_all(&serde_json::to_vec_pretty(data)?)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub fn search_results(batch: crate::search::Batch) -> SearchResults {
    let results = batch
        .hits
        .into_iter()
        .filter_map(|hit| {
            use crate::search::Target;
            let (file, line, column, id) = match hit.target {
                Target::File(path, line, column) => (path, line.map(|l| l + 1), column + 1, None),
                Target::Annotation(path, id) => (path, None, 1, Some(id)),
                Target::Device(path, _, line, column) => {
                    (path.into(), line.map(|l| l + 1), column + 1, None)
                }
                _ => return None,
            };
            Some(SearchResult {
                file,
                line,
                column,
                text: hit.preview,
                annotation_id: id,
                category: hit.annotation,
            })
        })
        .collect();
    SearchResults {
        results,
        limited: batch.limited,
        skipped: batch.skipped,
    }
}

#[derive(Debug, Serialize)]
pub struct ToolStatus {
    pub name: String,
    pub available: bool,
    pub path: Option<PathBuf>,
    pub purpose: String,
}
pub fn doctor() -> Vec<ToolStatus> {
    fn locate(path: PathBuf) -> Option<PathBuf> {
        if path.components().count() > 1 {
            return path.is_file().then_some(path);
        }
        std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .map(|folder| folder.join(&path))
            .find(|p| p.is_file())
    }
    let tools = [
        (
            "adb",
            device::adb_path(),
            "Android device access, installation and Logcat",
        ),
        ("aapt2", analysis::aapt2(), "APK metadata"),
        (
            "sqlite3",
            crate::sqlite::cli(),
            "Read-only SQLite snapshot previews",
        ),
        (
            "jadx",
            std::env::var_os("F1_JADX")
                .map(PathBuf::from)
                .unwrap_or_else(|| "jadx".into()),
            "Java/resource decompilation",
        ),
        (
            "java",
            std::env::var_os("JAVA_HOME")
                .map(|p| PathBuf::from(p).join("bin/java"))
                .unwrap_or_else(|| "java".into()),
            "JADX runtime",
        ),
        (
            "vim",
            std::env::var_os("F1_VIM")
                .map(PathBuf::from)
                .unwrap_or_else(|| "vim".into()),
            "Source editing",
        ),
        (
            "frida",
            PathBuf::from("frida"),
            "Memory scanner Python environment and CLI",
        ),
    ];
    tools
        .into_iter()
        .map(|(name, path, purpose)| {
            let path = locate(path);
            ToolStatus {
                name: name.into(),
                available: path.is_some(),
                path,
                purpose: purpose.into(),
            }
        })
        .collect()
}

fn static_bytes(base: &Path, name: &str) -> Result<Vec<u8>> {
    let path = fs::canonicalize(base.join("Static").join(name))?;
    ensure!(
        path.starts_with(fs::canonicalize(base)?)
            && fs::metadata(&path)?.is_file()
            && fs::metadata(&path)?.len() <= 2 * 1024 * 1024,
        "Static metadata is outside the application or exceeds 2 MiB"
    );
    Ok(fs::read(path)?)
}
impl Workspace {
    pub fn info_readonly(&self, app: &Application) -> Result<StaticInfo> {
        self.check_cancel()?;
        load_static_inner(&app.base, false)
    }
}

mod vulnerabilities;
pub use vulnerabilities::SourceQuote;
