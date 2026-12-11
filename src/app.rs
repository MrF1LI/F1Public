use crate::store::{Project, Store, expand_path, is_apk, read_project, validate_apk};
use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::{fs, path::PathBuf};

pub const API: usize = 4;
pub const VULNERABILITIES: usize = 5;
pub const POC: usize = 6;
pub const SETTINGS: usize = 7;
pub const PAGES: [&str; 8] = [
    "Static",
    "Decompiler",
    "Dynamic",
    "Device",
    "API",
    "Vulnerabilities",
    "PoC",
    "Settings",
];
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Screen {
    #[default]
    Projects,
    Create,
    Workspace,
}
pub use crate::input::Input;
#[derive(Default)]
pub struct Form {
    pub name: Input,
    pub location: Input,
    pub apks: Vec<PathBuf>,
    pub focus: usize,
    pub selected: usize,
}
pub struct Browser {
    pub directory: PathBuf,
    pub entries: Vec<PathBuf>,
    pub selected: usize,
    pub chosen: Vec<PathBuf>,
    pub path: Input,
    pub editing: bool,
}
impl Browser {
    fn new(directory: PathBuf, chosen: Vec<PathBuf>) -> Result<Self> {
        let mut browser = Self {
            directory,
            entries: vec![],
            selected: 0,
            chosen,
            path: Input::default(),
            editing: false,
        };
        browser.reload()?;
        Ok(browser)
    }
    fn reload(&mut self) -> Result<()> {
        let directory = fs::canonicalize(&self.directory)?;
        let mut entries: Vec<_> = fs::read_dir(&directory)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir() || is_apk(p))
            .collect();
        entries.sort_by_key(|p| {
            (
                !p.is_dir(),
                p.file_name().unwrap_or_default().to_ascii_lowercase(),
            )
        });
        if let Some(parent) = directory.parent() {
            entries.insert(0, parent.to_path_buf());
        }
        self.directory = directory;
        self.entries = entries;
        self.selected = 0;
        self.path = Input::new(self.directory.display().to_string());
        Ok(())
    }
    fn activate(&mut self) -> Result<()> {
        if let Some(path) = self.entries.get(self.selected).cloned() {
            if path.is_dir() {
                let old = self.directory.clone();
                self.directory = path;
                if let Err(e) = self.reload() {
                    self.directory = old;
                    return Err(e);
                }
            } else {
                self.toggle()?;
            }
        }
        Ok(())
    }
    fn toggle(&mut self) -> Result<()> {
        if let Some(path) = self
            .entries
            .get(self.selected)
            .filter(|p| p.is_file())
            .cloned()
        {
            if let Some(index) = self.chosen.iter().position(|p| p == &path) {
                self.chosen.remove(index);
            } else {
                validate_apk(&path)?;
                self.chosen.push(path);
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
pub enum Action {
    Poc(crate::poc_tui::Command),
    Endpoints(crate::endpoints_tui::Command),
    WebviewOpen(usize),
    VulnerabilityFocus(usize),
    VulnerabilityRow(usize),
    Ai(crate::ai_tui::Command),
    Settings(crate::settings_tui::Command),
    Dynamic(crate::dynamic_tui::Command),
    New,
    DeleteProject,
    WorkflowChoice(usize),
    DeobfuscationChoice(usize),
    Open(usize),
    Focus(usize),
    Browse,
    AddApks,
    Create,
    Back,
    ProjectMenu,
    DismissProjectMenu,
    ContentFocus(usize),
    ContentRow(usize, usize),
    StaticRow(usize, usize),
    ClosePermission,
    SearchResult(usize),
    CloseSearch,
    SearchStay,
    SearchEdit,
    Buffer(usize),
    CloseFile,
    AnnotationSave,
    AnnotationPoc(usize),
    AnnotationJump(usize),
    AnnotationDismiss,
    TreeRow(usize),
    DeviceRow(usize),
    DeviceRefresh,
    MemoryEdit,
    MemoryScan,
    MemoryStop,
    MemoryEncoding,
    MemoryCopy,
    MemoryRow(usize),
    LogToggle,
    LogFocus,
    LogEdit,
    LogPause,
    LogClear,
    LogFollow,
    LogRestart,
    LogLevelMenu,
    LogLevel(usize),
    LogRow(usize),
    InstallCancel,
    ExecuteItem(usize),
    ItemRoot(usize),
    Page(usize),
    BrowserRow(usize),
    BrowserAccept,
    BrowserPath,
}
pub struct AnnotationDraft {
    pub source: Option<crate::code_menu::SourcePin>,
    pub category: crate::annotations::Category,
    pub start: crate::annotations::Position,
    pub end: crate::annotations::Position,
    pub input: Input,
}
pub struct ItemMenu {
    pub child: Option<usize>,
    pub child_focus: bool,
    pub module: usize,
    pub row: usize,
    pub selected: usize,
    pub x: u16,
    pub y: u16,
}
impl ItemMenu {
    fn select_root(&mut self, index: usize, content: &crate::content::Content) {
        self.selected = index;
        self.child = (self.module == crate::item_actions::DECOMPILER_FILE
            && crate::item_actions::available(self.module, self.row, content).get(index)
                == Some(&crate::item_actions::ItemAction::AiMenu))
        .then_some(0);
        self.child_focus = false;
    }
    fn active_actions(
        &self,
        content: &crate::content::Content,
    ) -> Vec<crate::item_actions::ItemAction> {
        if self.module == crate::item_actions::DECOMPILER_FILE
            && self.child_focus
            && self.child.is_some()
        {
            crate::item_actions::FILE_AI_ACTIONS.to_vec()
        } else {
            crate::item_actions::available(self.module, self.row, content)
        }
    }
}
pub struct App {
    pub store: Store,
    pub projects: Vec<Project>,
    pub screen: Screen,
    pub selected: usize,
    pub form: Form,
    pub current: Option<Project>,
    pub page: usize,
    pub(crate) page_focus: std::collections::BTreeMap<String, usize>,
    pub menu: Option<usize>,
    pub project_menu: Option<usize>,
    pub item_menu: Option<ItemMenu>,
    pub static_menu: Option<crate::static_tui::TableMenu>,
    pub code_menu: Option<crate::code_menu::Menu>,
    pub permission_popup: bool,
    pub permission_scroll: usize,
    pub action_job: Option<std::sync::mpsc::Receiver<String>>,
    pub browser: Option<Browser>,
    pub import_into: Option<Project>,
    pub message: String,
    pub quit: bool,
    pub hits: Vec<(Rect, Action)>,
    pub content: crate::content::Content,
    pub(crate) webviews: crate::webviews_tui::State,
    pub device: crate::device::Device,
    pub endpoints: crate::endpoints_tui::State,
    pub(crate) vulnerabilities: crate::vulnerabilities_tui::State,
    pub device_override: Option<String>,
    pub memory: crate::memory::Scanner,
    pub dynamic: crate::dynamic_tui::State,
    pub settings: crate::settings_tui::State,
    pub poc: crate::poc_tui::State,
    pub ai: crate::ai_tui::State,
    pub(crate) settings_from_projects: bool,
    pub workflow: crate::workflow_tui::State,
    pub rename: crate::rename_tui::State,
    pub deobfuscation: crate::deobfuscation_tui::State,
    pub definitions: crate::definition_tui::State,
    pub logcat: crate::logcat::Logcat,
    pub install: crate::install::Install,
    pub file_logo: Option<image::RgbaImage>,
    pub file_logo_protocol: Option<ratatui_image::protocol::StatefulProtocol>,
    pub logcat_area: Rect,
    pub code_area: Rect,
    pub code_drag: bool,
    pub annotation_draft: Option<AnnotationDraft>,
    pub image_picker: Option<ratatui_image::picker::Picker>,
    pub open_in_vim: Option<PathBuf>,
    pub search: Option<crate::search::Search>,
    pub last_hits: Vec<crate::search::Hit>,
    pub last_hit: usize,
    pub last_query: String,
    pub last_scope: Option<crate::search::Scope>,
    pub search_regions: Vec<(crate::search::Scope, Rect)>,
    pub import_progress: Option<crate::store::Progress>,
    progress_receiver: Option<std::sync::mpsc::Receiver<crate::store::Progress>>,
    pub job: Option<std::sync::mpsc::Receiver<Result<Project, String>>>,
    pub decompile_task: Option<crate::analysis::DecompileTask>,
}
impl App {
    pub fn new(store: Store) -> Self {
        let mut app = Self {
            poc: Default::default(),
            ai: crate::ai_tui::State::default(),
            settings_from_projects: false,
            workflow: Default::default(),
            rename: Default::default(),
            deobfuscation: Default::default(),
            definitions: Default::default(),
            settings: crate::settings_tui::State::new(crate::ai::Store::for_workspace(&store)),
            device_override: crate::android::preferences::Store::new(&store.index)
                .resolve(None)
                .ok()
                .flatten(),
            store,
            projects: vec![],
            screen: Screen::Projects,
            selected: 0,
            form: Form::default(),
            current: None,
            page: 0,
            page_focus: Default::default(),
            menu: None,
            project_menu: None,
            item_menu: None,
            static_menu: None,
            code_menu: None,
            permission_popup: false,
            permission_scroll: 0,
            action_job: None,
            browser: None,
            import_into: None,
            message: String::new(),
            quit: false,
            hits: vec![],
            content: crate::content::Content::default(),
            webviews: Default::default(),
            device: crate::device::Device::default(),
            endpoints: crate::endpoints_tui::State::default(),
            vulnerabilities: Default::default(),
            memory: crate::memory::Scanner::default(),
            dynamic: crate::dynamic_tui::State::default(),
            logcat: crate::logcat::Logcat::default(),
            install: crate::install::Install::default(),
            file_logo: crate::icon::file_logo().ok(),
            file_logo_protocol: None,
            logcat_area: Rect::default(),
            code_area: Rect::default(),
            code_drag: false,
            annotation_draft: None,
            image_picker: None,
            open_in_vim: None,
            search: None,
            last_hits: vec![],
            last_hit: 0,
            last_query: String::new(),
            last_scope: None,
            search_regions: vec![],
            import_progress: None,
            progress_receiver: None,
            job: None,
            decompile_task: None,
        };
        let library = crate::scripts::Store::for_workspace(&app.store);
        app.dynamic.library = Some(library.clone());
        let library_error = match library.entries() {
            Ok(entries) => {
                app.dynamic.builtins = entries;
                None
            }
            Err(error) => Some(format!("Script library: {error:#}")),
        };
        app.refresh();
        if let Some(project) = app.projects.first().cloned() {
            app.activate(project);
        }
        if let Some(error) = library_error {
            app.message = error;
        }
        app
    }
    fn refresh(&mut self) {
        match self.store.load() {
            Ok((projects, warnings)) => {
                self.projects = projects;
                self.selected = self.selected.min(self.projects.len().saturating_sub(1));
                self.message = warnings
                    .first()
                    .map(|w| format!("Unavailable project: {w}"))
                    .unwrap_or_default();
            }
            Err(error) => self.message = format!("{error:#}"),
        }
    }
    pub fn poll_job(&mut self) {
        if !self.has_project_context()
            && (self.ai.visible
                || self.ai.run.is_some()
                || self.logcat.visible
                || self.logcat.running)
        {
            self.close_project_panels();
        }
        self.poll_poc();
        self.poll_workflow();
        self.poll_rename();
        self.poll_deobfuscation();
        self.poll_definitions();
        let ai_was_running = self.ai.run.is_some();
        self.ai.poll();
        if ai_was_running && self.ai.run.is_none() {
            self.endpoints.reload = true;
        }
        self.poll_endpoints();
        self.poll_webviews();
        self.poll_vulnerabilities();
        for (package, change) in std::mem::take(&mut self.ai.rename_changes) {
            if package == self.content.info.package {
                self.accept_rename(&change);
            }
        }
        if self.settings.secret_input() {
            self.ai.focused = false;
        }
        let dynamic_changes = std::mem::take(&mut self.ai.dynamic_changes);
        for package in dynamic_changes {
            if let Some(project) = &self.current
                && project
                    .apks
                    .get(self.content.app)
                    .is_some_and(|a| a.package == package)
            {
                if self.dynamic.run.is_some() || self.dynamic.proxy_busy {
                    self.ai.dynamic_changes.push(package);
                    continue;
                }
                let base = project
                    .path
                    .join(&project.apks[self.content.app].file)
                    .parent()
                    .unwrap()
                    .to_owned();
                let already_loaded = self.dynamic.base == base;
                let result = self.dynamic.load(base).and_then(|()| {
                    if already_loaded {
                        self.dynamic.reload()
                    } else {
                        Ok(())
                    }
                });
                if let Err(error) = result {
                    self.message = format!("AI saved a Dynamic script; reload failed: {error}");
                }
            }
        }
        for (package, _, event) in std::mem::take(&mut self.ai.dynamic_output) {
            if self.current.as_ref().is_some_and(|p| {
                p.apks
                    .get(self.content.app)
                    .is_some_and(|a| a.package == package)
            }) {
                self.dynamic.log(event);
            }
        }
        let changes = std::mem::take(&mut self.ai.annotation_changes);
        if let Some(project) = &self.current {
            let package = project
                .apks
                .get(self.content.app)
                .map(|a| a.package.as_str());
            if let Some(opened) = &self.content.opened
                && changes.iter().any(|(apk, file)| {
                    package == Some(apk.as_str())
                        && std::fs::canonicalize(self.content.root.join(file))
                            .is_ok_and(|path| path == *opened)
                })
            {
                self.content.annotations = crate::annotations::Annotations::load(
                    &self.content.root,
                    opened,
                    &self.content.code,
                );
            }
        }
        if !changes.is_empty() {
            self.message = format!("AI saved {} annotation(s)", changes.len());
        }
        self.settings.poll();
        if let Some(selected) = self.settings.android.changed.take() {
            self.device_override = std::env::var("ANDROID_SERIAL")
                .ok()
                .filter(|v| !v.is_empty())
                .or(selected);
            self.device = crate::device::Device::default();
            self.device.requested = self.device_override.clone();
            self.install.requested = self.device_override.clone();
            self.logcat.shutdown();
            self.logcat.requested = self.device_override.clone();
            self.message = "Default device changed · applies to new operations".into();
        }
        if let Some(receiver) = &self.progress_receiver {
            for progress in receiver.try_iter() {
                self.import_progress = Some(progress);
            }
        }

        if let Some(task) = &mut self.decompile_task
            && let Some(result) = task.poll()
        {
            let apk = task.apk.clone();
            self.decompile_task = None;
            match result {
                Ok(()) => {
                    if let Some(project) = self.current.clone()
                        && project
                            .apks
                            .get(self.content.app)
                            .is_some_and(|a| project.path.join(&a.file) == apk)
                    {
                        let focus = self.content.focus;
                        if let Err(error) = self.content.load(&project) {
                            self.message = format!("Cannot refresh JADX output: {error:#}");
                        } else {
                            self.content.focus = focus;
                            self.message = format!("JADX: {}", self.content.status.trim());
                        }
                    } else {
                        self.message = format!("JADX finished: {}", apk.display());
                    }
                }
                Err(error) => self.message = error,
            }
        }

        let packages = self
            .current
            .as_ref()
            .filter(|_| self.has_project_context())
            .map(|p| p.apks.iter().map(|a| a.package.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        if self.logcat.packages != packages {
            self.logcat.packages = packages;
            self.logcat.apply();
        }
        self.logcat.poll();
        if let Some(project) = &self.current
            && let Some(apk) = project.apks.get(self.content.app)
            && let Some(base) = project.path.join(&apk.file).parent()
            && (self.page == 2 || !self.dynamic.base.as_os_str().is_empty())
            && self.dynamic.base != base
        {
            let result = self.dynamic.load(base.to_owned()).and_then(|()| {
                if self.dynamic.config.tabs[self.dynamic.config.active]
                    .target
                    .is_some()
                {
                    self.dynamic.prepare_component(self.device_override.clone())
                } else {
                    Ok(())
                }
            });
            if let Err(error) = result {
                self.message = format!("Cannot load Dynamic workspace: {error:#}");
            }
            if self.page == 2 {
                self.restore_page_focus();
            }
        }
        if let Some(message) = self.dynamic.poll() {
            self.message = message;
        }
        if let Some(message) = self.install.poll() {
            self.message = message;
        }
        if let Some(status) = self.memory.poll() {
            self.message = status;
        }
        if self.screen == Screen::Workspace
            && self.page == 3
            && !self.content.info.package.is_empty()
            && self.device.package != self.content.info.package
        {
            self.device.connect(self.content.info.package.clone());
        }
        if let Some(status) = self.device.poll() {
            self.message = status;
        }
        if self.search.as_ref().is_some_and(|s| s.filter_due()) {
            self.run_search(true);
        }
        if let Some(search) = &mut self.search {
            search.poll();
        }
        self.preview_search_selection();
        if let Some(receiver) = &self.action_job {
            match receiver.try_recv() {
                Ok(message) => {
                    self.message = message;
                    self.action_job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.message = "Action worker stopped unexpectedly".into();
                    self.action_job = None;
                }
                _ => {}
            }
        }
        if let Some(receiver) = &self.job {
            match receiver.try_recv() {
                Ok(result) => {
                    self.job = None;
                    match result {
                        Ok(project) => {
                            self.refresh();
                            self.message.clear();
                            self.activate(project);
                        }
                        Err(error) => self.message = error,
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.message = "Import worker stopped unexpectedly".into();
                }
                _ => {}
            }
        }
    }
    fn start_job(
        &mut self,
        work: impl FnOnce(std::sync::mpsc::Sender<crate::store::Progress>) -> anyhow::Result<Project>
        + Send
        + 'static,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.job = Some(receiver);
        let (progress, updates) = std::sync::mpsc::channel();
        self.progress_receiver = Some(updates);
        self.import_progress = Some(crate::store::Progress {
            completed: 0,
            total: 100,
            stage: "Preparing import".into(),
            file: String::new(),
        });
        self.message = "Processing APKs: extracting metadata and running JADX…".into();
        std::thread::spawn(move || {
            let _ = sender.send(work(progress).map_err(|e| format!("{e:#}")));
        });
    }
    pub fn save_editor(&mut self) -> Result<()> {
        self.remember_page_focus();
        self.save_poc()?;
        self.dynamic.save()?;
        self.content.save_session()?;
        if let Some(project) = &self.current {
            crate::editor_session::save_project(
                &project.path,
                &crate::editor_session::ProjectState {
                    version: 3,
                    module_focus: self.page_focus.clone(),
                    package: self.content.info.package.clone(),
                    page: if self.page == crate::app::SETTINGS {
                        crate::editor_session::load_project(&project.path)
                            .map(|s| s.page)
                            .unwrap_or(0)
                    } else {
                        self.page.min(POC)
                    },
                },
            )?;
        }
        Ok(())
    }
    pub(crate) fn configure(&mut self, package: Option<&str>, device: Option<&str>) -> Result<()> {
        self.device_override =
            crate::android::preferences::Store::new(&self.store.index).resolve(device)?;
        self.device.requested = self.device_override.clone();
        self.install.requested = self.device_override.clone();
        self.logcat.requested = self.device_override.clone();
        if let Some(package) = package {
            let project = self
                .current
                .clone()
                .context("Select a project before choosing a package")?;
            let index = project
                .apks
                .iter()
                .position(|a| a.package == package)
                .context("Package is not in this project")?;
            self.content.app = index;
            self.content.load(&project)?;
        }
        Ok(())
    }
    pub(crate) fn open_project(&mut self, project: Project) {
        self.activate(project);
    }
    fn activate(&mut self, project: Project) {
        self.settings.leave();
        if let Err(error) = self.dynamic.save() {
            self.message =
                format!("Cannot switch projects: {error:#}. Dynamic edits are still open.");
            return;
        }
        self.dynamic.shutdown();
        if let Err(e) = self.save_editor() {
            self.message = format!("Cannot switch projects with unsaved work: {e:#}");
            return;
        }
        self.close_project_panels();
        self.settings_from_projects = false;
        self.ai.bind(project.path.clone(), None);
        self.poc.shutdown();
        self.poc = Default::default();
        self.endpoints = Default::default();
        self.webviews = Default::default();
        self.vulnerabilities = Default::default();
        self.annotation_draft = None;
        self.code_menu = None;
        self.static_menu = None;
        self.search = None;
        self.last_hits.clear();
        self.last_scope = None;
        let restored = crate::editor_session::load_project(&project.path).ok();
        self.page = restored.as_ref().map(|state| state.page).unwrap_or(0);
        self.page_focus = restored
            .as_ref()
            .map(|state| state.module_focus.clone())
            .unwrap_or_default();
        let app_index = if self
            .current
            .as_ref()
            .is_some_and(|p| p.path == project.path)
        {
            self.content.app
        } else {
            restored
                .as_ref()
                .and_then(|state| project.apks.iter().position(|a| a.package == state.package))
                .unwrap_or(0)
        };
        self.device = crate::device::Device::default();
        self.device.requested = self.device_override.clone();
        self.memory = crate::memory::Scanner::default();
        self.current = Some(project.clone());
        self.screen = Screen::Workspace;
        self.content = crate::content::Content {
            app: app_index,
            ..Default::default()
        };
        if project.version == 1 {
            self.start_job(move |progress| {
                crate::store::upgrade_progress(project, &|event| {
                    let _ = progress.send(event);
                })
            });
        } else if let Err(error) = self.content.load(&project) {
            self.message = format!("Cannot load application: {error:#}");
        }
        if self.page == POC
            && let Err(e) = self.load_poc()
        {
            self.message = format!("{e:#}");
        }
        self.restore_page_focus();
    }
    pub fn act(&mut self, action: Action) {
        if let Action::DeobfuscationChoice(choice) = action {
            self.deobfuscation_choice(choice);
            return;
        }
        if let Action::WorkflowChoice(choice) = action {
            self.workflow_choose(choice);
            return;
        }
        if let Action::DeleteProject = action {
            if let Some(project) = self.projects.get(self.selected).cloned() {
                self.ask_workflow(crate::workflow_tui::Kind::DeleteProject(project));
            }
            return;
        }

        if let Action::Ai(command) = action {
            self.ai_action(command);
            return;
        }
        self.ai.focused = false;
        let drawer_action = matches!(
            action,
            Action::LogToggle
                | Action::LogFocus
                | Action::LogEdit
                | Action::LogPause
                | Action::LogClear
                | Action::LogFollow
                | Action::LogRestart
                | Action::LogLevelMenu
                | Action::LogLevel(_)
                | Action::LogRow(_)
                | Action::InstallCancel
        );
        if drawer_action && !matches!(action, Action::InstallCancel) && !self.has_project_context()
        {
            self.message = "Open a project to use Logcat".into();
            return;
        }
        if !drawer_action {
            self.logcat.focused = false;
        } else if !matches!(action, Action::LogToggle | Action::InstallCancel) {
            self.logcat.focused = true;
        }
        if !matches!(action, Action::LogLevelMenu | Action::LogLevel(_)) {
            self.logcat.level_menu = None;
        }
        if self.job.is_some() && !drawer_action {
            return;
        }
        if let Action::Poc(command) = action {
            self.poc_action(command);
            return;
        }
        if let Action::Endpoints(command) = action {
            self.endpoints_action(command);
            return;
        }
        if let Action::Settings(command) = action {
            self.settings.action(command);
            return;
        }
        if let Action::SearchResult(index) = action {
            self.accept_search(index);
            return;
        }
        if let Action::CloseSearch = action {
            self.close_search();
            return;
        }
        if let Action::SearchStay = action {
            if self.browser_search() {
                self.content.focus = 0;
            }
            return;
        }
        if let Action::SearchEdit = action {
            if let Some(search) = &mut self.search {
                search.editing = true;
                if search.scope == crate::search::Scope::FileGlobal {
                    self.content.focus = 0;
                }
            }
            return;
        }
        if let Action::ItemRoot(index) = action {
            if let Some(menu) = &mut self.item_menu {
                menu.selected = index;
                menu.child = None;
                menu.child_focus = false;
            }
            self.run_item_action(index);
            return;
        }
        if let Action::ExecuteItem(index) = action {
            if let Some(menu) = &mut self.item_menu {
                menu.child_focus = menu.child.is_some();
            }
            self.run_item_action(index);
            return;
        }
        self.item_menu = None;
        if matches!(action, Action::ProjectMenu) {
            if self.project_menu.is_some() {
                self.project_menu = None;
            } else {
                self.refresh();
                self.menu = None;
                self.project_menu = Some(0);
            }
            return;
        }
        self.message.clear();
        self.menu = None;
        self.project_menu = None;
        match action {
            Action::VulnerabilityFocus(focus) => self.vulnerabilities.focus = focus.min(1),
            Action::VulnerabilityRow(row) => {
                self.vulnerabilities.focus = 0;
                self.vulnerabilities.selected = row;
                self.vulnerabilities.scroll = 0;
            }
            Action::WebviewOpen(index) => {
                if let Err(e) = self.open_webview(index) {
                    self.message = e.to_string();
                }
            }
            Action::Ai(_) => unreachable!(),
            Action::Settings(_) | Action::Poc(_) | Action::Endpoints(_) => unreachable!(),
            Action::Dynamic(command) => {
                if let Err(error) = self.dynamic.action(
                    command,
                    &self.content.info.package,
                    self.device_override.clone(),
                ) {
                    self.message = format!("{error:#}");
                }
                self.collect_dynamic_requests();
            }
            Action::CloseFile => {
                if self.content.opened.is_some()
                    && let Err(error) = self.content.close_buffer()
                {
                    self.message = error.to_string();
                }
            }
            Action::Buffer(index) => {
                if let Err(e) = self.content.switch_buffer(index) {
                    self.message = e.to_string();
                }
            }
            Action::AnnotationSave => self.annotation_save(),
            Action::AnnotationPoc(index) => self.ai_poc_annotation(index),
            Action::AnnotationJump(index) => self.annotation_jump(index),
            Action::AnnotationDismiss => {
                self.content.annotation_popup = None;
                self.annotation_draft = None;
            }
            Action::LogToggle => {
                if self.logcat.visible {
                    self.logcat.close();
                } else {
                    self.logcat.visible = true;
                    self.logcat.focused = true;
                    self.logcat.editing = false;
                    self.permission_popup = false;
                    self.logcat.start();
                }
            }
            Action::LogFocus => {
                self.logcat.focused = true;
                self.logcat.editing = false;
            }
            Action::LogEdit => {
                self.logcat.focused = true;
                self.logcat.editing = true;
            }
            Action::LogPause => self.logcat.resume(),
            Action::LogClear => self.logcat.clear(),
            Action::LogFollow => self.logcat.end(),
            Action::LogRestart => self.logcat.start(),
            Action::LogLevelMenu => {
                self.logcat.focused = true;
                self.logcat.editing = false;
                self.logcat.level_menu = if self.logcat.level_menu.is_some() {
                    None
                } else {
                    Some(self.logcat.level)
                };
            }
            Action::LogLevel(level) => {
                self.logcat.change_level(level);
                self.logcat.level_menu = None;
            }
            Action::LogRow(index) => {
                self.logcat.focused = true;
                self.logcat.editing = false;
                self.logcat.follow = false;
                self.logcat.selected = index;
            }
            Action::InstallCancel => self.install.cancel(),
            Action::ProjectMenu => unreachable!(),
            Action::DismissProjectMenu => {}
            Action::SearchResult(_)
            | Action::CloseSearch
            | Action::SearchStay
            | Action::SearchEdit => unreachable!(),
            Action::ClosePermission => self.permission_popup = false,
            Action::ContentFocus(index) => {
                self.content.focus = index;
                self.logcat.focused = false;
            }
            Action::StaticRow(module, row) => {
                self.logcat.focused = false;
                self.content.focus = module;
                self.content.row[module] = row;
                if module == 2 {
                    self.content.row[3] = 0;
                }
            }
            Action::ContentRow(module, row) => {
                if (module == 2 && row < self.content.components.len())
                    || (module == 4 && row < self.content.permissions.len())
                {
                    let anchor=self.hits.iter().find(|(_,action)|matches!(action,Action::StaticRow(m,index) if *m==module && *index==row)).map(|(rect,_)|(rect.x+2,rect.y+1)).unwrap_or((4,10));
                    self.item_menu = Some(ItemMenu {
                        child: None,
                        child_focus: false,
                        module,
                        row,
                        selected: 0,
                        x: anchor.0,
                        y: anchor.1,
                    });
                    return;
                }
                self.logcat.focused = false;
                if crate::item_actions::fields(&self.content)
                    .get(module)
                    .and_then(|v| v.get(row))
                    .is_some()
                {
                    self.content.focus = module;
                    self.content.row[module] = row;
                    let anchor = self.hits.iter().find(|(_, a)| matches!(a, Action::ContentRow(m,r) if *m == module && *r == row)).map(|(r, _)| (r.x + 2, r.y + 1)).unwrap_or((4,4));
                    self.item_menu = Some(ItemMenu {
                        child: None,
                        child_focus: false,
                        module,
                        row,
                        selected: 0,
                        x: anchor.0,
                        y: anchor.1,
                    });
                }
            }
            Action::MemoryEdit => {
                if self.memory.busy {
                    self.message = "Stop the current scan before editing".into();
                } else {
                    self.content.focus = 2;
                    self.memory.editing = true;
                }
            }
            Action::MemoryStop => self.memory.stop(),
            Action::MemoryEncoding => {
                if !self.memory.busy {
                    self.memory.encoding = (self.memory.encoding + 1) % 3;
                }
            }
            Action::MemoryRow(index) => {
                self.content.focus = 2;
                self.memory.editing = false;
                self.memory.selected = index;
            }
            Action::MemoryScan => {
                self.content.focus = 2;
                let serial = self
                    .device
                    .client
                    .as_ref()
                    .map(|c| c.serial.clone())
                    .or_else(|| self.device_override.clone())
                    .unwrap_or_default();
                if let Err(error) = self.memory.start(serial, self.content.info.package.clone()) {
                    self.message = format!("{error:#}");
                }
            }
            Action::MemoryCopy => {
                if let Some(hit) = self.memory.matches.get(self.memory.selected) {
                    if hit.context == "<context pending>" {
                        self.message = "Context is populated when scanning finishes".into();
                        return;
                    }
                    let text = hit.context.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.action_job = Some(rx);
                    std::thread::spawn(move || {
                        let result =
                            crate::item_actions::copy(&text).unwrap_or_else(|e| format!("{e:#}"));
                        let _ = tx.send(result);
                    });
                }
            }
            Action::DeviceRefresh => self.device.connect(self.content.info.package.clone()),
            Action::DeviceRow(index) => {
                self.content.focus = 0;
                self.device.selected = index;
                self.device.activate();
            }
            Action::TreeRow(index) => {
                self.content.focus = 0;
                self.content.selected = index;
                let result = if self
                    .content
                    .nodes
                    .get(index)
                    .is_some_and(|(p, _)| p.is_dir())
                {
                    self.content.key(1, KeyCode::Enter)
                } else {
                    self.content.preview_selected()
                };
                if let Err(e) = result {
                    self.message = format!("{e:#}");
                }
            }
            Action::ExecuteItem(_)
            | Action::ItemRoot(_)
            | Action::DeleteProject
            | Action::WorkflowChoice(_)
            | Action::DeobfuscationChoice(_) => {
                unreachable!()
            }
            Action::New => {
                self.close_project_panels();
                self.import_into = None;
                self.form = Form {
                    location: Input::new(self.store.default_root.display().to_string()),
                    ..Form::default()
                };
                self.screen = Screen::Create;
            }
            Action::Back => {
                self.close_project_panels();
                self.settings.leave();
                self.import_into = None;
                self.screen = Screen::Projects;
                self.refresh();
            }
            Action::Focus(focus) => self.form.focus = focus,
            Action::Page(page) => {
                if page != crate::app::SETTINGS {
                    self.settings.leave();
                }
                if page >= PAGES.len() {
                    return;
                }
                if page == crate::app::SETTINGS {
                    if self.screen != Screen::Workspace {
                        self.settings_from_projects = true;
                    }
                    self.screen = Screen::Workspace;
                    if self.settings.draft.is_none() {
                        self.settings.reload();
                    }
                }
                if page != crate::app::SETTINGS {
                    self.settings_from_projects = false;
                }
                self.logcat.focused = false;
                if self.page == POC
                    && page != POC
                    && let Err(e) = self.save_poc()
                {
                    self.message = format!("Cannot leave unsaved PoC: {e:#}");
                    return;
                }
                self.activate_page(page);
                if page == POC
                    && let Err(e) = self.load_poc()
                {
                    self.message = format!("{e:#}");
                }
                self.restore_page_focus();
            }
            Action::AddApks => {
                self.import_into = self.current.clone();
                self.form.apks.clear();
                self.act(Action::Browse);
            }
            Action::Browse => {
                let start = self
                    .form
                    .apks
                    .last()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(|| PathBuf::from("/"));
                match Browser::new(start, self.form.apks.clone()) {
                    Ok(browser) => self.browser = Some(browser),
                    Err(error) => {
                        self.import_into = None;
                        self.message = format!("Cannot browse files: {error:#}");
                    }
                }
            }
            Action::Create => {
                if self.form.apks.is_empty() {
                    self.form.focus = 2;
                    self.message = "Select at least one APK. In the browser, press Enter on a file or use Add selected APKs.".into();
                    return;
                }
                let root = expand_path(self.form.location.value.trim());
                if self.form.location.value.trim().is_empty() {
                    self.message = "Enter a project location.".into();
                    return;
                }
                let store = self.store.clone();
                let name = self.form.name.value.clone();
                let apks = self.form.apks.clone();
                self.activate_page(0);
                self.start_job(move |progress| {
                    store.create_progress(&name, &root, &apks, &|event| {
                        let _ = progress.send(event);
                    })
                });
            }

            Action::Open(index) => {
                if let Some(project) = self.projects.get(index) {
                    match read_project(&project.path) {
                        Ok(mut project) => {
                            let touch_error = self.store.touch(&mut project).err();
                            self.refresh();
                            if let Some(error) = touch_error {
                                self.message =
                                    format!("Cannot update last modified date: {error:#}");
                            }
                            self.activate(project);
                        }
                        Err(error) => self.message = format!("Cannot open project: {error:#}"),
                    }
                }
            }
            Action::BrowserAccept => {
                if let Some(browser) = self.browser.take() {
                    if let Some(project) = self.import_into.take() {
                        let sources = browser.chosen;
                        if sources.is_empty() {
                            self.message = "No APKs selected; project unchanged".into();
                            return;
                        }
                        let store = self.store.clone();
                        self.activate_page(0);
                        self.start_job(move |progress| {
                            store.add_apks_progress(&project, &sources, &|event| {
                                let _ = progress.send(event);
                            })
                        });
                        return;
                    }
                    self.form.apks = browser.chosen;
                    self.form.selected = self
                        .form
                        .selected
                        .min(self.form.apks.len().saturating_sub(1));
                }
            }
            Action::BrowserRow(index) => {
                if let Some(browser) = &mut self.browser {
                    browser.selected = index;
                    if let Err(e) = browser.activate() {
                        self.message = format!("{e:#}");
                    }
                }
            }
            Action::BrowserPath => {
                if let Some(browser) = &mut self.browser {
                    browser.editing = true;
                }
            }
        }
    }
    fn begin_search(&mut self, global: bool) {
        if !global
            && self.screen == Screen::Workspace
            && self.page == 1
            && self.content.focus == 1
            && self.content.preview_image.is_some()
        {
            self.message = "Image preview has no searchable text".into();
            return;
        }
        if self.screen == Screen::Workspace
            && self.browser.is_none()
            && self.current.as_ref().is_none_or(|p| p.apks.is_empty())
        {
            self.message = "Add an APK before searching this project".into();
            return;
        }
        use crate::search::{Scope, Search};
        let scope = if global && self.page == 3 {
            Scope::DeviceGlobal
        } else if !global && self.page == 3 && self.browser.is_none() {
            if self.content.focus == 2 {
                Scope::Memory
            } else if self.content.focus == 0 {
                Scope::DeviceFiles
            } else {
                Scope::DeviceCode
            }
        } else if global && self.page == 1 && self.content.focus == 0 {
            Scope::FileGlobal
        } else if global {
            Scope::Global
        } else if self.browser.is_some() {
            Scope::Picker
        } else if self.screen == Screen::Projects {
            Scope::Projects
        } else if self.page == 1 {
            if self.content.focus == 0 {
                Scope::Files
            } else {
                Scope::Code
            }
        } else if self.page == 2 && self.dynamic.focus == 2 {
            Scope::DynamicCode
        } else if self.page >= 2 {
            Scope::Global
        } else {
            match self.content.focus {
                0 => Scope::AppInfo,
                1 => Scope::FileInfo,
                2 => Scope::Components,
                3 => Scope::Details,
                _ => Scope::Permissions,
            }
        };
        if matches!(
            scope,
            Scope::DeviceFiles | Scope::DeviceCode | Scope::DeviceGlobal
        ) && self.device.client.is_none()
        {
            self.message = "Connect to app data first; press r to retry ADB".into();
            return;
        }
        let mut search = Search::new(scope);
        if scope == Scope::Global {
            search.origin = Some((self.page, self.content.focus));
            self.activate_page(1);
            self.content.focus = 1;
        }
        search.selected = match scope {
            Scope::Components => self.content.row[2],
            Scope::Permissions => self.content.row[4],
            Scope::AppInfo => self.content.row[0],
            Scope::FileInfo => self.content.row[1],
            Scope::Files => self.content.selected,
            Scope::DeviceFiles => self.device.selected,
            Scope::Memory => self.memory.selected,
            Scope::Picker => self.browser.as_ref().map(|b| b.selected).unwrap_or(0),
            Scope::Projects => self.selected,
            _ => 0,
        };
        search.context_width = self.detail_width();
        if scope.live_filter() {
            search.batch.hits = crate::ui::unfiltered_hits(self, scope, search.context_width);
            search.selected = search
                .selected
                .min(search.batch.hits.len().saturating_sub(1));
            search.submitted = true;
        }
        self.search = Some(search);
    }
    fn submit_search(&mut self) {
        self.run_search(false);
    }
    fn search_input_changed(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        if !search.scope.live_filter() {
            search.stop();
            return;
        }
        if search.scope.background_filter() && !search.input.value.trim().is_empty() {
            search.schedule_filter();
        } else {
            self.run_search(true);
        }
    }
    pub(crate) fn run_search(&mut self, editing: bool) {
        use crate::search::{self, Batch, Scope, Target};
        let Some(mut search) = self.search.take() else {
            return;
        };
        search.stop();
        search.selected = 0;
        search.editing = editing;
        search.submitted = true;
        let query = search.input.value.clone();
        if query.trim().is_empty() {
            search.editing = true;
            search.submitted = search.scope.live_filter();
            if search.submitted {
                search.batch.hits =
                    crate::ui::unfiltered_hits(self, search.scope, search.context_width);
            }
            self.search = Some(search);
            return;
        }
        let mut hits = vec![];
        match search.scope {
            Scope::Memory => {
                for (index, hit) in self.memory.matches.iter().enumerate() {
                    if search::column(
                        &format!(
                            "{} {} {} {}",
                            hit.address, hit.encoding, hit.source, hit.context
                        ),
                        &query,
                    )
                    .is_some()
                    {
                        hits.push(search::hit(
                            hit.address.clone(),
                            hit.context.clone(),
                            Target::Memory(index),
                        ));
                    }
                }
            }
            Scope::DeviceFiles | Scope::DeviceGlobal => {
                if let Some(client) = self.device.client.clone() {
                    search.scan_device(client);
                }
            }
            Scope::DeviceCode => {
                for (index, line) in self.device.preview.code.iter().enumerate() {
                    for range in search::ranges(line, &query) {
                        let column = unicode_width::UnicodeWidthStr::width(&line[..range.start]);
                        hits.push(search::hit(
                            format!("{}:{}", self.device.preview.path, index + 1),
                            line.clone(),
                            Target::Device(
                                self.device.preview.path.clone(),
                                crate::device::Kind::File,
                                Some(index),
                                column,
                            ),
                        ));
                        if hits.len() >= 1000 {
                            break;
                        }
                    }
                    if hits.len() >= 1000 {
                        break;
                    }
                }
            }
            Scope::Files => search.scan(vec![self.content.root.clone()]),
            Scope::Global | Scope::FileGlobal => {
                let roots = self
                    .current
                    .as_ref()
                    .map(|p| {
                        p.apks
                            .iter()
                            .filter_map(|a| {
                                p.path.join(&a.file).parent().map(|p| p.join("Decompiler"))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                search.scan(roots);
            }
            Scope::Projects => {
                for (index, p) in self.projects.iter().enumerate() {
                    let text = format!("{} {}", p.name, p.path.display());
                    if search::column(&text, &query).is_some() {
                        hits.push(search::hit(
                            p.name.clone(),
                            p.path.display().to_string(),
                            Target::Project(index),
                        ));
                    }
                }
            }
            Scope::Picker => {
                if let Some(browser) = &self.browser {
                    for (index, p) in browser.entries.iter().enumerate() {
                        let text = p.display().to_string();
                        if search::column(&text, &query).is_some() {
                            hits.push(search::hit(text, String::new(), Target::Picker(index)));
                        }
                    }
                }
            }
            Scope::AppInfo | Scope::FileInfo => {
                let module = usize::from(search.scope == Scope::FileInfo);
                for (index, (label, value)) in crate::item_actions::fields(&self.content)[module]
                    .iter()
                    .enumerate()
                {
                    if search::column(&format!("{label} {value}"), &query).is_some() {
                        hits.push(search::hit(
                            (*label).into(),
                            value.clone(),
                            Target::Field(module, index),
                        ));
                    }
                }
            }
            Scope::Components => {
                for (index, c) in self.content.components.iter().enumerate() {
                    if self.content.table_filters.component(c)
                        && search::column(&format!("{} {} {}", c.kind, c.name, c.exported), &query)
                            .is_some()
                    {
                        hits.push(search::hit(
                            c.name.clone(),
                            format!("{} · Exported: {}", c.kind, c.exported),
                            Target::Component(index),
                        ));
                    }
                }
            }
            Scope::Permissions => {
                for (index, p) in self.content.permissions.iter().enumerate() {
                    if self.content.table_filters.permission(p)
                        && search::column(
                            &format!("{} {} {} {}", p.permission, p.status, p.info, p.description),
                            &query,
                        )
                        .is_some()
                    {
                        hits.push(search::hit(
                            p.permission.clone(),
                            format!("{} · {}", p.status, p.info),
                            Target::Permission(index),
                        ));
                    }
                }
            }
            Scope::Details => {
                if let Some(c) = self.content.components.get(self.content.row[2]) {
                    let lines = crate::ui::detail_search_lines(c, search.context_width);
                    for (index, line) in lines.into_iter().enumerate() {
                        if search::column(&line, &query).is_some() {
                            hits.push(search::hit(c.name.clone(), line, Target::Detail(index)));
                        }
                    }
                }
            }
            Scope::DynamicCode => {
                let tab = &self.dynamic.config.tabs[self.dynamic.config.active];
                let script = &tab.scripts[tab.selected_script];
                let hash = crate::dynamic::script_hash(&script.source);
                let mut offset = 0;
                for (line, text) in script.source.split('\n').enumerate() {
                    for range in search::ranges(text, &query) {
                        let column = unicode_width::UnicodeWidthStr::width(
                            text[..range.start].replace('\t', "    ").as_str(),
                        );
                        hits.push(search::hit(
                            format!("{}:{}", script.name, line + 1),
                            text.into(),
                            Target::Dynamic {
                                tab: tab.id,
                                script: script.name.clone(),
                                hash: hash.clone(),
                                line,
                                byte: offset + range.start,
                                column,
                            },
                        ));
                        if hits.len() >= 1000 {
                            break;
                        }
                    }
                    if hits.len() >= 1000 {
                        break;
                    }
                    offset += text.len() + 1;
                }
            }
            Scope::Code => {
                if let Some(path) = &self.content.opened {
                    for (index, line) in self.content.code.iter().enumerate() {
                        for range in search::ranges(line, &query) {
                            let column =
                                unicode_width::UnicodeWidthStr::width(&line[..range.start]);
                            hits.push(search::hit(
                                format!(
                                    "{}:{}",
                                    path.file_name().unwrap_or_default().to_string_lossy(),
                                    index + 1
                                ),
                                line.clone(),
                                Target::File(path.clone(), Some(index), column),
                            ));
                            if hits.len() >= 1000 {
                                break;
                            }
                        }
                        if hits.len() >= 1000 {
                            break;
                        }
                    }
                }
            }
        }
        if !matches!(
            search.scope,
            Scope::Files
                | Scope::Global
                | Scope::FileGlobal
                | Scope::DeviceFiles
                | Scope::DeviceGlobal
        ) {
            search.batch = Batch {
                hits,
                ..Default::default()
            };
        }
        self.search = Some(search);
    }
    fn detail_width(&self) -> u16 {
        self.hits
            .iter()
            .find_map(|(r, a)| {
                matches!(a, Action::ContentFocus(3)).then_some(r.width.saturating_sub(2))
            })
            .unwrap_or(40)
    }
    pub(crate) fn browser_search(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|s| s.scope == crate::search::Scope::FileGlobal)
    }
    pub(crate) fn modal_search(&self) -> bool {
        self.search.is_some() && !self.browser_search()
    }
    fn preview_search_selection(&mut self) {
        if let Some(search) = &self.search
            && search.scope == crate::search::Scope::FileGlobal
            && !search.editing
            && !search.running
            && search.previewed != Some(search.selected)
            && !search.batch.hits.is_empty()
        {
            self.accept_search(search.selected);
        }
    }
    fn search_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Esc {
            self.close_search();
            return;
        }
        let search = self.search.as_mut().unwrap();
        if search.editing {
            let before = search.input.value.clone();
            match key.code {
                KeyCode::Enter if search.scope.live_filter() => {
                    if search.pending.is_some() {
                        self.run_search(false);
                    } else if !search.batch.hits.is_empty() {
                        search.editing = false;
                    }
                    self.preview_search_selection();
                    return;
                }
                KeyCode::Enter => {
                    self.submit_search();
                    return;
                }
                KeyCode::Tab if !search.batch.hits.is_empty() => search.editing = false,
                KeyCode::Up if search.scope.live_filter() => {
                    search.selected = search.selected.saturating_sub(1)
                }
                KeyCode::Down if search.scope.live_filter() => {
                    search.selected =
                        (search.selected + 1).min(search.batch.hits.len().saturating_sub(1))
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    search.input = Input::default()
                }
                code => search.input.key(code),
            }
            if search.input.value != before {
                self.search_input_changed();
            }
        } else {
            match key.code {
                KeyCode::Tab | KeyCode::BackTab
                    if search.scope == crate::search::Scope::FileGlobal =>
                {
                    self.content.focus = 1;
                }
                KeyCode::Tab | KeyCode::Char('/') => search.editing = true,
                KeyCode::Up | KeyCode::Char('k') => {
                    search.selected = search.selected.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    search.selected =
                        (search.selected + 1).min(search.batch.hits.len().saturating_sub(1))
                }
                KeyCode::Enter => {
                    let index = search.selected;
                    self.accept_search(index);
                }
                _ => {}
            }
        }
        self.preview_search_selection();
    }
    fn close_search(&mut self) {
        if let Some(search) = self.search.take()
            && let Some((page, focus)) = search.origin
        {
            self.activate_page(page);
            self.content.focus = focus;
        }
    }
    fn accept_search(&mut self, index: usize) {
        let Some(mut search) = self.search.take() else {
            return;
        };
        if search.running {
            self.search = Some(search);
            return;
        }
        let Some(hit) = search.batch.hits.get(index).cloned() else {
            self.search = Some(search);
            return;
        };
        self.last_hits = search.batch.hits.clone();
        self.last_hit = index;
        self.last_query = search.input.value.clone();
        self.last_scope = Some(search.scope);
        let count = self.last_hits.len();
        if let Err(e) = self.jump_search(hit.target) {
            self.message = format!("{e:#}");
        } else {
            self.message = format!("Match {} of {} · n/N next/previous", index + 1, count);
        }
        if search.scope == crate::search::Scope::FileGlobal {
            search.selected = index;
            search.editing = false;
            search.previewed = Some(index);
            self.content.focus = 0;
            self.search = Some(search);
        }
    }
    fn jump_search(&mut self, target: crate::search::Target) -> anyhow::Result<()> {
        use crate::search::{Scope, Target};
        match target {
            Target::Annotation(path, id) => {
                self.jump_search(Target::File(path, None, 0))?;
                if let Some(index) = self
                    .content
                    .annotations
                    .items
                    .iter()
                    .position(|a| a.id == id)
                {
                    anyhow::ensure!(
                        self.content.annotations.items[index].active,
                        "Stale annotation: saved code is missing or ambiguous"
                    );
                    self.annotation_jump(index);
                } else {
                    anyhow::bail!("Annotation is no longer available");
                }
            }
            Target::Dynamic {
                tab,
                script,
                hash,
                line,
                byte,
                column,
            } => {
                let active = &self.dynamic.config.tabs[self.dynamic.config.active];
                anyhow::ensure!(
                    active.id == tab
                        && active.scripts[active.selected_script].name == script
                        && crate::dynamic::script_hash(self.dynamic.source()) == hash,
                    "The Frida script changed; search it again"
                );
                self.activate_page(2);
                self.dynamic.focus = 2;
                self.dynamic.cursor = byte;
                self.dynamic.scroll = line.saturating_sub(2);
                self.dynamic.horizontal = column.saturating_sub(8);
            }
            Target::Memory(index) => {
                self.activate_page(3);
                self.content.focus = 2;
                self.memory.selected = index;
            }
            Target::Project(index) => self.act(Action::Open(index)),
            Target::Picker(index) => {
                if let Some(browser) = &mut self.browser {
                    browser.selected = index;
                }
            }
            Target::Field(module, row) => {
                self.activate_page(0);
                self.content.focus = module;
                self.content.row[module] = row;
            }
            Target::Component(index) => {
                self.activate_page(0);
                self.content.focus = 2;
                self.content.row[2] = index;
                self.content.row[3] = 0;
            }
            Target::Permission(index) => {
                self.activate_page(0);
                self.content.focus = 4;
                self.content.row[4] = index;
            }
            Target::Detail(index) => {
                self.activate_page(0);
                self.content.focus = 3;
                self.content.row[3] = index;
            }
            Target::Device(path, kind, line, column) => {
                anyhow::ensure!(
                    self.device.client.is_some(),
                    "Device is not connected; press r to reconnect"
                );
                self.activate_page(3);
                self.content.focus = usize::from(self.last_scope != Some(Scope::DeviceFiles));
                if kind == crate::device::Kind::File && self.device.preview.path == path {
                    self.device.scroll = line
                        .unwrap_or(0)
                        .min(self.device.preview.code.len().saturating_sub(1));
                    self.device.column = column.saturating_sub(8);
                } else {
                    self.device.reveal(path, kind, line, column);
                }
            }
            Target::File(path, line, column) => {
                // Global results may belong to another APK in the same project.
                if let Some(project) = &self.current
                    && let Some(index) = project.apks.iter().position(|a| {
                        project
                            .path
                            .join(&a.file)
                            .parent()
                            .is_some_and(|base| path.starts_with(base.join("Decompiler")))
                    })
                    && index != self.content.app
                {
                    self.content.app = index;
                    self.content.load(project)?;
                }
                let mut parent = path.parent();
                while let Some(dir) = parent {
                    if !dir.starts_with(&self.content.root) {
                        break;
                    }
                    self.content.expanded.insert(dir.into());
                    parent = dir.parent();
                }
                self.content.rebuild();
                if let Some(index) = self.content.nodes.iter().position(|(p, _)| p == &path) {
                    self.content.selected = index;
                }
                if path.is_dir() {
                    self.content.expanded.insert(path);
                    self.content.rebuild();
                    self.activate_page(1);
                    self.content.focus = 0;
                    return Ok(());
                }
                if self.last_scope == Some(Scope::Code)
                    && self.content.opened.as_ref() == Some(&path)
                {
                } else if matches!(self.last_scope, Some(Scope::Files | Scope::FileGlobal)) {
                    self.content.preview(path)?;
                } else {
                    self.content.open(path)?;
                }
                self.activate_page(1);
                self.content.focus = usize::from(!matches!(
                    self.last_scope,
                    Some(Scope::Files | Scope::FileGlobal)
                ));
                self.content.scroll = line
                    .unwrap_or(0)
                    .min(self.content.code.len().saturating_sub(1));
                self.content.column = column.saturating_sub(8);
                let row = self.content.scroll;
                let character = self
                    .content
                    .code
                    .get(row)
                    .map(|s| crate::annotations::character_at_cell(s, column))
                    .unwrap_or(0);
                self.content.set_cursor(crate::annotations::Position {
                    line: row,
                    column: character,
                });
                if let Some(notice) = self.content.annotations.error.as_ref().or(self
                    .content
                    .annotations
                    .notice
                    .as_ref())
                {
                    self.message = notice.clone();
                }
            }
        }
        Ok(())
    }
    fn next_match(&mut self, backward: bool) {
        if self.last_hits.is_empty() {
            return;
        }
        let count = self.last_hits.len();
        self.last_hit = if backward {
            (self.last_hit + count - 1) % count
        } else {
            (self.last_hit + 1) % count
        };
        let target = self.last_hits[self.last_hit].target.clone();
        if let Err(e) = self.jump_search(target) {
            self.message = format!("{e:#}");
        } else {
            self.message = format!(
                "Match {} of {} · n/N next/previous",
                self.last_hit + 1,
                count
            );
        }
    }
    fn show_component_source(
        &mut self,
        package: &str,
        component: &crate::manifest::Component,
    ) -> Result<()> {
        let file = crate::source::component(&self.content.root, package, component)?;
        let canonical = std::fs::canonicalize(&self.content.root)?;
        let file = self.content.root.join(file.strip_prefix(canonical)?);
        self.content.open(file.clone())?;
        for parent in file
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(&self.content.root))
        {
            self.content.expanded.insert(parent.to_path_buf());
        }
        self.content.rebuild();
        self.content.selected = self
            .content
            .nodes
            .iter()
            .position(|(p, _)| p == &file)
            .unwrap_or(0);
        self.content.focus = 1;
        self.search = None;
        self.activate_page(1);
        self.save_editor()?;
        Ok(())
    }
    fn run_item_action(&mut self, index: usize) {
        use crate::item_actions::{self, ItemAction};
        if self.action_job.is_some() {
            self.message = "An item action is still running".into();
            return;
        }
        let Some(menu) = self.item_menu.take() else {
            return;
        };
        let options = menu.active_actions(&self.content);
        let Some(action) = options.get(index).copied() else {
            return;
        };
        if action == ItemAction::ScanVulnerabilities {
            if let Err(e) = self.ai_scan_vulnerabilities("") {
                self.message = e.to_string();
            }
            return;
        }
        if action == ItemAction::AiMenu {
            self.item_menu = Some(ItemMenu {
                selected: index,
                child: Some(0),
                child_focus: true,
                ..menu
            });
            return;
        }
        if action == ItemAction::AddPoc {
            let result = (|| -> Result<crate::poc::CellInput> {
                let ws = crate::api::Workspace::with_store(self.store.clone());
                let p = self.current.as_ref().context("No project")?;
                let a = p.apks.get(self.content.app).context("No APK")?;
                let app = ws.application(p, Some(&a.package))?;
                match menu.module {
                    2 => ws.poc_manifest(
                        &app,
                        &self
                            .content
                            .components
                            .get(menu.row)
                            .context("No component")?
                            .name,
                        false,
                    ),
                    4 => ws.poc_manifest(
                        &app,
                        &self
                            .content
                            .permissions
                            .get(menu.row)
                            .context("No permission")?
                            .permission,
                        true,
                    ),
                    crate::item_actions::DECOMPILER_FILE => ws.poc_source(
                        &app,
                        self.content.opened.as_ref().context("No file")?,
                        1,
                        None,
                    ),
                    crate::item_actions::DYNAMIC_SELECTION => Ok(crate::poc::CellInput::new(
                        "Frida step",
                        crate::poc::Kind::Frida,
                        self.dynamic.selected_text().context("Select code first")?,
                    )),
                    _ => anyhow::bail!("No evidence selected"),
                }
            })();
            match result {
                Ok(input) => self.send_to_poc(input),
                Err(e) => self.message = format!("{e:#}"),
            };
            return;
        }
        if action == ItemAction::Launch && menu.module == 2 {
            let result = (|| -> Result<()> {
                let component = self
                    .content
                    .components
                    .get(menu.row)
                    .context("Component not found")?
                    .name
                    .clone();
                let ws = crate::api::Workspace::with_store(self.store.clone());
                let project = self.current.as_ref().context("No project selected")?;
                let apk = project
                    .apks
                    .get(self.content.app)
                    .context("No APK selected")?;
                let app = ws.application(project, Some(&apk.package))?;
                let requested = self.device_override.clone();
                let (sender, receiver) = std::sync::mpsc::channel();
                self.action_job = Some(receiver);
                self.message = format!("Launching {component}…");
                std::thread::spawn(move || {
                    let result = ws
                        .launch_component(&app, requested.as_deref(), &component)
                        .unwrap_or_else(|e| format!("{e:#}"));
                    let _ = sender.send(result);
                });
                Ok(())
            })();
            if let Err(error) = result {
                self.message = format!("{error:#}");
            }
            return;
        }
        if action == ItemAction::SaveBuiltin {
            if let Some(source) = self.dynamic.selected_text() {
                self.ask_workflow(crate::workflow_tui::Kind::SaveBuiltin(source));
            }
            return;
        }
        if action == ItemAction::Uninstall {
            self.ask_workflow(crate::workflow_tui::Kind::Uninstall);
            return;
        }
        if action == ItemAction::OpenVim {
            self.open_in_vim = self.content.opened.clone();
            return;
        }
        if action == ItemAction::Rename {
            self.ask_rename();
            return;
        }
        if action == ItemAction::Deobfuscate {
            self.open_deobfuscation(true);
            return;
        }
        if action == ItemAction::AiPoc {
            self.ai_write_poc(crate::api::AiPocScope::File);
            return;
        }
        if action == ItemAction::AnalyzeAi {
            if menu.module == item_actions::DECOMPILER_FILE {
                self.ai_current_file();
            } else {
                self.ai_dynamic_selection();
            }
            return;
        }
        if action == ItemAction::Report {
            let result = (|| -> Result<std::path::PathBuf> {
                let project = self.current.as_ref().context("No project selected")?;
                let apk = project
                    .apks
                    .get(self.content.app)
                    .context("No APK selected")?;
                if menu.module == crate::item_actions::DYNAMIC_SELECTION {
                    self.save_code_report(true);
                    return Ok(std::path::PathBuf::new());
                }
                let permission = menu.module == 4;
                let name = if permission {
                    self.content
                        .permissions
                        .get(menu.row)
                        .context("Permission not found")?
                        .permission
                        .clone()
                } else {
                    self.content
                        .components
                        .get(menu.row)
                        .context("Component not found")?
                        .name
                        .clone()
                };
                let workspace = crate::api::Workspace::with_store(self.store.clone());
                let application = workspace.application(project, Some(&apk.package))?;
                workspace.report_manifest(&application, &name, permission)
            })();
            match result {
                Ok(path) if !path.as_os_str().is_empty() => {
                    self.message = format!("Saved report data: {}", path.display())
                }
                Err(error) => self.message = format!("{error:#}"),
                _ => (),
            }
            return;
        }
        if action == ItemAction::PermissionDetails {
            self.permission_popup = true;
            self.permission_scroll = 0;
            return;
        }
        if menu.module == crate::item_actions::DYNAMIC_SELECTION && action == ItemAction::Copy {
            if let Some(text) = self.dynamic.selected_text() {
                self.copy_text(text);
            }
            return;
        }
        if action == ItemAction::SendDynamic {
            let result = (|| -> Result<()> {
                let component = self
                    .content
                    .components
                    .get(menu.row)
                    .context("Component not found")?
                    .clone();
                let project = self.current.as_ref().context("No project")?;
                let apk = project.apks.get(self.content.app).context("No APK")?;
                let workspace = crate::api::Workspace::with_store(self.store.clone());
                let application = workspace.application(project, Some(&apk.package))?;
                self.dynamic.load(application.base.clone())?;
                self.dynamic.save()?;
                let (config, fingerprint) =
                    workspace.send_component(&application, &component.name)?;
                self.dynamic.accept_workspace(config, fingerprint);
                self.activate_page(2);
                self.dynamic
                    .prepare_component(self.device_override.clone())?;
                Ok(())
            })();
            if let Err(error) = result {
                self.message = format!("{error:#}");
            }
            return;
        }
        if matches!(
            action,
            ItemAction::ShowDecompiler | ItemAction::CopyComponent | ItemAction::CopyPackage
        ) {
            let result = (|| -> Result<()> {
                let (package, component) = if menu.module == item_actions::COMPONENT_DETAILS {
                    let target = self.dynamic.config.tabs[self.dynamic.config.active]
                        .target
                        .as_ref()
                        .context("No component selected")?;
                    (target.package.clone(), target.component.clone())
                } else {
                    (
                        self.content.info.package.clone(),
                        self.content
                            .components
                            .get(menu.row)
                            .context("Component not found")?
                            .clone(),
                    )
                };
                if action == ItemAction::ShowDecompiler {
                    return self.show_component_source(&package, &component);
                }
                let value = if action == ItemAction::CopyPackage {
                    package
                } else {
                    crate::manifest::full_name(&package, &component.name)
                };
                let (sender, receiver) = std::sync::mpsc::channel();
                self.action_job = Some(receiver);
                std::thread::spawn(move || {
                    let result = item_actions::copy(&value).unwrap_or_else(|e| format!("{e:#}"));
                    let _ = sender.send(result);
                });
                Ok(())
            })();
            if let Err(error) = result {
                self.message = format!("{error:#}");
            }
            return;
        }
        let fields = item_actions::fields(&self.content);
        let Some((_, value)) = fields.get(menu.module).and_then(|rows| rows.get(menu.row)) else {
            return;
        };
        if action == ItemAction::Install {
            let path = self
                .current
                .as_ref()
                .and_then(|p| {
                    p.apks
                        .get(self.content.app)
                        .map(|apk| p.path.join(&apk.file))
                })
                .unwrap_or_else(|| self.content.file.path.clone());
            if let Err(e) = self.install.start(path) {
                self.message = format!("{e:#}");
            }
            return;
        }
        let value = value.clone();
        let package = self.content.info.package.clone();
        let requested = self.device_override.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.action_job = Some(receiver);
        self.message = format!("{}…", action.label());
        std::thread::spawn(move || {
            let result = match action {
                ItemAction::ScanVulnerabilities
                | ItemAction::AddPoc
                | ItemAction::AiMenu
                | ItemAction::AnalyzeAi
                | ItemAction::AiPoc
                | ItemAction::Rename
                | ItemAction::Deobfuscate
                | ItemAction::OpenVim
                | ItemAction::SaveBuiltin
                | ItemAction::Uninstall
                | ItemAction::Report
                | ItemAction::PermissionDetails
                | ItemAction::Install
                | ItemAction::SendDynamic
                | ItemAction::ShowDecompiler
                | ItemAction::CopyComponent
                | ItemAction::CopyPackage => unreachable!(),
                ItemAction::Copy => item_actions::copy(&value),
                ItemAction::Launch => item_actions::launch_on(
                    &std::env::var_os("F1_ADB")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| "adb".into()),
                    &package,
                    &value,
                    requested.as_deref(),
                    &std::sync::atomic::AtomicBool::new(false),
                ),
                ItemAction::VirusTotal => {
                    item_actions::virus_url(&value).and_then(|url| item_actions::open_url(&url))
                }
            };
            let _ = sender.send(result.unwrap_or_else(|e| format!("{e:#}")));
        });
    }
    pub fn paste(&mut self, text: &str) {
        if self.poc_capture_paste(text) {
            return;
        }
        if self.code_menu.is_some() || self.static_menu.is_some() {
            return;
        }
        if !(self.ai.visible && self.ai.focused) && self.poc_paste(text) {
            return;
        }

        if let Some(dialog) = &mut self.deobfuscation.dialog {
            if dialog.focus < 5 && dialog.fields[dialog.focus].value.len() + text.len() <= 2048 {
                dialog.fields[dialog.focus].insert(text);
            }
            return;
        }
        if let Some(dialog) = &mut self.rename.dialog {
            if dialog.input.value.len() + text.len() <= 512 {
                dialog.input.insert(text);
            }
            return;
        }
        if let Some(dialog) = &mut self.workflow.dialog {
            if matches!(dialog.kind, crate::workflow_tui::Kind::SaveBuiltin(_))
                && dialog.input.value.len() + text.len() <= 256
            {
                dialog.input.insert(text);
            }
            return;
        }
        if self.workflow.active() {
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == crate::app::SETTINGS
            && self.settings.secret_input()
        {
            self.settings.paste(text);
            return;
        }
        if self.ai.visible && self.ai.focused {
            self.ai.paste(text);
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == VULNERABILITIES
            && self.vulnerabilities.searching
            && !self.logcat.focused
        {
            if self.vulnerabilities.query.value.len() + text.len() <= 2048 {
                self.vulnerabilities.query.insert(text);
                self.vulnerabilities.selected = 0;
                self.vulnerabilities.scroll = 0;
            }
            return;
        }
        if self.webviews_paste(text) {
            return;
        }
        if !self.logcat.focused && self.endpoints_paste(text) {
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == crate::app::SETTINGS
            && !self.logcat.focused
        {
            self.settings.paste(text);
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == 2
            && self.browser.is_none()
            && self.search.is_none()
            && !self.logcat.focused
            && (self.dynamic.editing
                || self.dynamic.naming.is_some()
                || self.dynamic.catalog.accepts_paste())
        {
            self.dynamic.insert(text);
            return;
        }
        if let Some(draft) = &mut self.annotation_draft {
            if draft.input.value.len() + text.len() <= 16384 {
                draft.input.insert(text);
            }
            return;
        }
        if self.logcat.visible && self.logcat.focused && self.logcat.editing {
            self.logcat.input.insert(text);
            return;
        }
        if self.search.is_none()
            && self.screen == Screen::Workspace
            && self.page == 3
            && self.content.focus == 2
            && self.memory.editing
        {
            self.memory.input.insert(text);
            return;
        }
        if let Some(search) = &mut self.search
            && (search.scope != crate::search::Scope::FileGlobal || self.content.focus == 0)
        {
            search.input.insert(text);
            search.editing = true;
            self.search_input_changed();
            return;
        }
        if let Some(browser) = &mut self.browser {
            if browser.editing {
                browser.path.insert(text);
            }
        } else if self.screen == Screen::Create {
            match self.form.focus {
                0 => self.form.name.insert(text),
                1 => self.form.location.insert(text),
                _ => {}
            }
        }
    }
    pub fn key(&mut self, key: KeyEvent) {
        // Capture physical keys before remapping or global shortcuts can consume them.
        if self.screen == Screen::Workspace
            && self.page == SETTINGS
            && self.settings.section == crate::settings_tui::Section::Shortcuts
            && self.settings.shortcuts.capture_key(key)
        {
            return;
        }
        let (context, typing) = self
            .shortcut_context()
            .unwrap_or((crate::shortcuts::Context::Modal, true));
        let Some(key) = self.settings.shortcuts.keymap.resolve(key, context, typing) else {
            return;
        };
        self.dispatch_key(key);
    }
    fn dispatch_key(&mut self, key: KeyEvent) {
        if self.poc_capture_key(key) {
            return;
        }
        if self.static_table_key(key) {
            return;
        }
        if self.code_menu_key(key) {
            return;
        }
        if self.definition_key(key) {
            return;
        }
        if self.deobfuscation_key(key) {
            return;
        }
        if self.rename_key(key) {
            return;
        }
        if self.workflow_key(key) {
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == crate::app::SETTINGS
            && self.settings.secret_input()
        {
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                self.settings.leave();
                self.quit = true;
            } else {
                self.settings.key(key);
            }
            return;
        }

        if key.code == KeyCode::F(7)
            && self.screen == Screen::Workspace
            && self.page != crate::app::SETTINGS
            && !self.workflow.active()
        {
            self.open_deobfuscation(false);
            return;
        }
        if key.code == KeyCode::F(8) {
            self.ai_action(crate::ai_tui::Command::Toggle);
            return;
        }
        if key.code == KeyCode::F(9) {
            self.ai_action(crate::ai_tui::Command::Focus);
            return;
        }
        if self.ai.visible && self.ai.focused && !matches!(key.code, KeyCode::F(2) | KeyCode::F(3))
        {
            if let Some(command) = self.ai.key(key) {
                self.ai_action(command);
            }
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if key.code == KeyCode::F(2) {
            self.act(Action::LogToggle);
            return;
        }
        if key.code == KeyCode::F(3) {
            if !self.logcat.visible {
                self.act(Action::LogToggle);
            } else {
                self.logcat.focused = !self.logcat.focused;
                self.logcat.level_menu = None;
            }
            return;
        }
        if self.logcat.visible && self.logcat.focused {
            self.logcat_key(key);
            return;
        }
        if key.code == KeyCode::F(4) && self.screen == Screen::Projects {
            self.act(Action::Page(crate::app::SETTINGS));
            return;
        }
        if self.webviews_key(key) {
            return;
        }
        if self.vulnerabilities_key(key) {
            return;
        }
        if self.endpoints_key(key) {
            return;
        }
        if self.poc_key(key) {
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == crate::app::SETTINGS
            && self.menu.is_none()
            && self.project_menu.is_none()
            && self.browser.is_none()
        {
            if self.settings.key(key) {
                return;
            }
            if !matches!(
                key.code,
                KeyCode::Char('m' | 'q' | 'p' | '1'..='8') | KeyCode::Esc | KeyCode::F(10)
            ) {
                return;
            }
        }
        if self.screen == Screen::Workspace
            && self.page == 2
            && self.annotation_draft.is_none()
            && self
                .current
                .as_ref()
                .is_some_and(|p| p.version == 2 && !p.apks.is_empty())
            && self.item_menu.is_none()
            && self.job.is_none()
            && self.search.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
            && self.browser.is_none()
        {
            if key.code == KeyCode::Enter
                && self.dynamic.focus == 0
                && !self.dynamic.editing
                && self.dynamic.naming.is_none()
                && self.dynamic.config.tabs[self.dynamic.config.active]
                    .target
                    .is_some()
            {
                let anchor = self
                    .hits
                    .iter()
                    .find(|(_, action)| {
                        matches!(
                            action,
                            Action::Dynamic(crate::dynamic_tui::Command::Focus(0))
                        )
                    })
                    .map(|(rect, _)| (rect.x + 2, rect.y + 1))
                    .unwrap_or((4, 4));
                self.item_menu = Some(ItemMenu {
                    child: None,
                    child_focus: false,
                    module: crate::item_actions::COMPONENT_DETAILS,
                    row: 0,
                    selected: 0,
                    x: anchor.0,
                    y: anchor.1,
                });
                return;
            }
            match self.dynamic.key(
                key,
                &self.content.info.package,
                self.device_override.clone(),
            ) {
                Ok(true) => {
                    self.collect_dynamic_requests();
                    if self.dynamic.selection_menu {
                        self.dynamic.selection_menu = false;
                        self.open_code_menu(crate::code_menu::Target::Dynamic, None);
                    }
                    return;
                }
                Err(error) => {
                    self.message = format!("{error:#}");
                    return;
                }
                Ok(false) => (),
            }
        }
        if self.annotation_draft.is_some() {
            match key.code {
                KeyCode::Esc => self.annotation_draft = None,
                KeyCode::Enter => self.annotation_save(),
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.annotation_draft.as_mut().unwrap().input = Input::default()
                }
                code => {
                    let draft = self.annotation_draft.as_mut().unwrap();
                    if draft.input.value.len() < 16380 || !matches!(code, KeyCode::Char(_)) {
                        draft.input.key(code);
                    }
                }
            }
            return;
        }
        if self.job.is_some() {
            return;
        }
        if self.page == 1
            && self.content.focus == 1
            && !self.content.note.area.is_empty()
            && key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
        {
            let amount = self.content.note.area.height.saturating_sub(2).max(1) as isize;
            self.content.note.scroll_by(if key.code == KeyCode::PageUp {
                -amount
            } else {
                amount
            });
            return;
        }
        if self.search.is_some()
            && (self.modal_search() || self.content.focus == 0)
            && self.item_menu.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
        {
            self.search_key(key);
            return;
        }
        if key.code == KeyCode::F(6)
            && self.screen == Screen::Workspace
            && self.page == 1
            && self.content.focus == 1
        {
            self.ask_rename();
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == 1
            && self.browser.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
            && !self.modal_search()
            && self.content.annotation_popup.is_none()
        {
            if key.code == KeyCode::Char('x')
                && key.modifiers.is_empty()
                && self.item_menu.is_none()
                && !self.permission_popup
            {
                self.act(Action::CloseFile);
                return;
            }
            if matches!(key.code, KeyCode::Char('[' | ']'))
                && key.modifiers.is_empty()
                && self.item_menu.is_none()
                && !self.content.buffers.is_empty()
            {
                let current = self.content.opened.as_ref().and_then(|path| {
                    self.content
                        .buffers
                        .iter()
                        .position(|b| self.content.root.join(&b.file) == *path)
                });
                let len = self.content.buffers.len();
                let next = if let Some(current) = current {
                    (current
                        + if key.code == KeyCode::Char(']') {
                            1
                        } else {
                            len - 1
                        })
                        % len
                } else if key.code == KeyCode::Char(']') {
                    0
                } else {
                    len - 1
                };
                self.act(Action::Buffer(next));
                return;
            }
            let slot = if let KeyCode::Char(c) = key.code {
                "!@#$%^&*(".chars().position(|x| x == c).or_else(|| {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        c.to_digit(10)
                            .filter(|n| *n > 0 && *n <= 9)
                            .map(|n| n as usize - 1)
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            if let Some(index) = slot.filter(|i| *i < self.content.buffers.len()) {
                self.act(Action::Buffer(index));
                return;
            }
        }
        if self.screen == Screen::Workspace
            && self.page == 1
            && self.content.focus == 1
            && self.browser.is_none()
            && self.item_menu.is_none()
            && self.project_menu.is_none()
            && self.menu.is_none()
            && !self.permission_popup
            && self.annotation_key(key)
        {
            return;
        }
        if self.screen == Screen::Workspace
            && self.page == 3
            && self.content.focus == 2
            && self.browser.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
        {
            if self.memory.editing {
                match key.code {
                    KeyCode::Esc => self.memory.editing = false,
                    KeyCode::Tab | KeyCode::BackTab => {
                        self.memory.editing = false;
                        self.device_key(key.code);
                    }
                    KeyCode::Enter => self.act(Action::MemoryScan),
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.memory.input = Input::default()
                    }
                    code => self.memory.input.key(code),
                }
                return;
            }
            match key.code {
                KeyCode::Esc if self.memory.busy => {
                    self.memory.stop();
                    return;
                }
                KeyCode::Char('e') => {
                    self.act(Action::MemoryEdit);
                    return;
                }
                KeyCode::Char('s') => {
                    self.act(Action::MemoryScan);
                    return;
                }
                KeyCode::Char('b') => {
                    self.act(Action::MemoryEncoding);
                    return;
                }
                KeyCode::Enter => {
                    self.act(if self.memory.matches.is_empty() && !self.memory.busy {
                        Action::MemoryScan
                    } else {
                        Action::MemoryCopy
                    });
                    return;
                }
                KeyCode::Up => {
                    self.memory.selected = self.memory.selected.saturating_sub(1);
                    return;
                }
                KeyCode::Down => {
                    self.memory.selected =
                        (self.memory.selected + 1).min(self.memory.matches.len().saturating_sub(1));
                    return;
                }
                _ => {}
            }
        }

        if (key.code == KeyCode::Char('?')
            || (key.code == KeyCode::Char('/') && key.modifiers.contains(KeyModifiers::SHIFT)))
            && self.current.is_some()
            && self.screen == Screen::Workspace
            && self.browser.is_none()
            && self.item_menu.is_none()
            && !self.permission_popup
            && self.menu.is_none()
            && self.project_menu.is_none()
        {
            self.begin_search(true);
            return;
        }
        if key.code == KeyCode::Char('/')
            && self.item_menu.is_none()
            && !self.permission_popup
            && self.menu.is_none()
            && self.project_menu.is_none()
            && (self.screen != Screen::Create || self.browser.as_ref().is_some_and(|b| !b.editing))
            && self.browser.as_ref().is_none_or(|b| !b.editing)
        {
            self.begin_search(false);
            return;
        }
        if self.screen == Screen::Workspace
            && self.browser.is_none()
            && self.item_menu.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
            && !self.permission_popup
            && (key.code == KeyCode::Char('n') || key.code == KeyCode::Char('N'))
        {
            self.next_match(key.code == KeyCode::Char('N'));
            return;
        }
        if self.browser.is_some() {
            self.browser_key(key);
            return;
        }
        if self.permission_popup {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.permission_popup = false,
                KeyCode::Down => self.permission_scroll = self.permission_scroll.saturating_add(1),
                KeyCode::Up => self.permission_scroll = self.permission_scroll.saturating_sub(1),
                KeyCode::PageDown => {
                    self.permission_scroll = self.permission_scroll.saturating_add(5)
                }
                KeyCode::PageUp => {
                    self.permission_scroll = self.permission_scroll.saturating_sub(5)
                }
                _ => {}
            }
            return;
        }
        if let Some(mut menu) = self.item_menu.take() {
            let count = menu.active_actions(&self.content).len();
            let mut action = None;
            match key.code {
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Up | KeyCode::Char('k')
                    if count > 0 =>
                {
                    let reverse = matches!(key.code, KeyCode::Up | KeyCode::Char('k'));
                    if menu.child_focus {
                        if let Some(index) = &mut menu.child {
                            *index = (*index + if reverse { count - 1 } else { 1 }) % count;
                        }
                    } else {
                        menu.select_root(
                            (menu.selected + if reverse { count - 1 } else { 1 }) % count,
                            &self.content,
                        );
                    }
                }
                KeyCode::Enter => {
                    action = Some(if menu.child_focus {
                        Action::ExecuteItem(menu.child.unwrap_or(0))
                    } else if menu.module == crate::item_actions::DECOMPILER_FILE {
                        Action::ItemRoot(menu.selected)
                    } else {
                        Action::ExecuteItem(menu.selected)
                    });
                }
                KeyCode::Right if !menu.child_focus => {
                    menu.select_root(menu.selected, &self.content);
                    menu.child_focus = menu.child.is_some();
                }
                KeyCode::Esc if !menu.child_focus => return,
                KeyCode::Esc | KeyCode::Left if menu.child.is_some() => {
                    menu.child = None;
                    menu.child_focus = false;
                }
                _ => {}
            }
            self.item_menu = Some(menu);
            if let Some(action) = action {
                self.act(action);
            }
            return;
        }
        if self.screen == Screen::Workspace && self.project_menu.is_some() {
            self.project_menu_key(key.code);
            return;
        }
        if self.screen == Screen::Workspace && self.menu.is_some() {
            self.menu_key(key.code);
            return;
        }
        match self.screen {
            Screen::Projects => match key.code {
                KeyCode::Char('d') | KeyCode::Delete => self.act(Action::DeleteProject),
                KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
                KeyCode::Char('n') => self.act(Action::New),
                KeyCode::Char('s') => self.act(Action::Page(crate::app::SETTINGS)),
                KeyCode::Char('r') => self.refresh(),
                KeyCode::Down | KeyCode::Char('j') => {
                    self.selected = self
                        .selected
                        .saturating_add(1)
                        .min(self.projects.len().saturating_sub(1))
                }
                KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
                KeyCode::Enter => self.act(Action::Open(self.selected)),
                _ => {}
            },
            Screen::Workspace => match key.code {
                KeyCode::Esc => {}
                KeyCode::Char('q') => self.quit = true,
                KeyCode::F(10) | KeyCode::Char('m') => self.menu = Some(self.page + 1),
                KeyCode::Char('p') => self.act(Action::ProjectMenu),
                KeyCode::Char('i') => self.act(Action::AddApks),
                KeyCode::Enter if self.current.as_ref().is_some_and(|p| p.apks.is_empty()) => {
                    self.act(Action::AddApks)
                }
                KeyCode::Enter
                    if self.page == 0
                        && self.content.focus == 4
                        && self.content.permissions.get(self.content.row[4]).is_some() =>
                {
                    self.act(Action::ContentRow(4, self.content.row[4]));
                }
                KeyCode::Enter
                    if self.page == 0
                        && self.content.focus <= 2
                        && (self.content.focus < 2
                            || self.content.components.get(self.content.row[2]).is_some()) =>
                {
                    self.act(Action::ContentRow(
                        self.content.focus,
                        self.content.row[self.content.focus],
                    ))
                }
                KeyCode::Enter
                    if self.page == 1
                        && self.content.focus == 1
                        && self.content.preview_image.is_none() =>
                {
                    if self.content.opened.is_some() {
                        self.item_menu = Some(ItemMenu {
                            child: None,
                            child_focus: false,
                            module: crate::item_actions::DECOMPILER_FILE,
                            row: 0,
                            selected: 0,
                            x: self.code_area.x + 2,
                            y: self.code_area.y + 1,
                        });
                    } else {
                        self.message = "Select a file in the explorer first".into();
                    }
                }
                KeyCode::Char('r') if self.current.as_ref().is_some_and(|p| p.version == 1) => {
                    let project = self.current.clone().unwrap();
                    self.start_job(move |progress| {
                        crate::store::upgrade_progress(project, &|event| {
                            let _ = progress.send(event);
                        })
                    });
                }
                KeyCode::Char('r' | 'R') if self.page == 1 => {
                    if self.deobfuscation.busy() {
                        self.message = "Stop AI de-obfuscation before re-decompiling (F7)".into();
                        return;
                    }
                    if self.rename.busy() {
                        self.message =
                            "Wait for the active JADX rename, or cancel it with F6".into();
                        return;
                    }
                    if let Some(project) = self.current.clone()
                        && let Some(apk) = project.apks.get(self.content.app)
                    {
                        let path = project.path.join(&apk.file);
                        let output = path.parent().unwrap().join("Decompiler");
                        if self.decompile_task.is_some() {
                            self.message = "JADX is already running in the background".into();
                        } else {
                            self.decompile_task =
                                Some(crate::analysis::DecompileTask::start(path, output));
                            self.message =
                                "JADX running in background; navigation remains available".into();
                        }
                    }
                }
                KeyCode::Char(c @ '1'..='8') => self.act(Action::Page(c as usize - '1' as usize)),
                KeyCode::Char('r') if self.page == 3 => self.act(Action::DeviceRefresh),
                code if self.page == 3 => self.device_key(code),
                code => {
                    if let Err(e) = self.content.key(self.page, code) {
                        self.message = format!("{e:#}");
                    }
                }
            },
            Screen::Create => match key.code {
                KeyCode::Esc => self.act(Action::Back),
                KeyCode::Tab => self.form.focus = (self.form.focus + 1) % 4,
                KeyCode::BackTab => self.form.focus = (self.form.focus + 3) % 4,
                KeyCode::Enter => match self.form.focus {
                    0 | 1 => self.form.focus += 1,
                    2 => self.act(Action::Browse),
                    _ => self.act(Action::Create),
                },
                KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.act(Action::Create)
                }
                code => match self.form.focus {
                    0 => self.form.name.key(code),
                    1 => self.form.location.key(code),
                    2 => match code {
                        KeyCode::Char('a') => self.act(Action::Browse),
                        KeyCode::Down => {
                            self.form.selected = self
                                .form
                                .selected
                                .saturating_add(1)
                                .min(self.form.apks.len().saturating_sub(1))
                        }
                        KeyCode::Up => self.form.selected = self.form.selected.saturating_sub(1),
                        KeyCode::Delete | KeyCode::Backspace => {
                            if self.form.selected < self.form.apks.len() {
                                self.form.apks.remove(self.form.selected);
                                self.form.selected = self
                                    .form
                                    .selected
                                    .min(self.form.apks.len().saturating_sub(1));
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                },
            },
        }
    }
    fn device_key(&mut self, key: KeyCode) {
        if self.content.focus == 1 && self.device.preview.sqlite.is_some() {
            match key {
                KeyCode::Char('[') => {
                    self.device.sqlite_page(-1, 0);
                    return;
                }
                KeyCode::Char(']') => {
                    self.device.sqlite_page(1, 0);
                    return;
                }
                KeyCode::PageDown => {
                    self.device.sqlite_page(0, 1);
                    return;
                }
                KeyCode::PageUp => {
                    self.device.sqlite_page(0, -1);
                    return;
                }
                _ => {}
            }
        }
        match key {
            KeyCode::Tab | KeyCode::BackTab => {
                self.content.focus = if key == KeyCode::BackTab {
                    (self.content.focus + 2) % 3
                } else {
                    (self.content.focus + 1) % 3
                }
            }
            KeyCode::Down if self.content.focus == 0 => {
                self.device.selected =
                    (self.device.selected + 1).min(self.device.nodes.len().saturating_sub(1))
            }
            KeyCode::Up if self.content.focus == 0 => {
                self.device.selected = self.device.selected.saturating_sub(1)
            }
            KeyCode::Enter if self.content.focus == 0 => self.device.activate(),
            KeyCode::Right if self.content.focus == 0 => {
                if self
                    .device
                    .nodes
                    .get(self.device.selected)
                    .is_none_or(|(entry, _)| {
                        entry.kind != crate::device::Kind::Directory
                            || !self.device.expanded.contains(&entry.path)
                    })
                {
                    self.device.activate();
                }
            }
            KeyCode::Left if self.content.focus == 0 => {
                if let Some((entry, _)) = self.device.nodes.get(self.device.selected).cloned() {
                    if !self.device.expanded.remove(&entry.path)
                        && let Some((parent, _)) =
                            self.device.nodes.iter().enumerate().find(|(_, (e, _))| {
                                entry
                                    .path
                                    .rsplit_once('/')
                                    .is_some_and(|(p, _)| p == e.path)
                            })
                    {
                        self.device.selected = parent;
                    }
                    self.device.rebuild();
                }
            }
            KeyCode::Down => {
                self.device.scroll =
                    (self.device.scroll + 1).min(self.device.preview.code.len().saturating_sub(1))
            }
            KeyCode::Up => self.device.scroll = self.device.scroll.saturating_sub(1),
            KeyCode::PageDown => {
                self.device.scroll =
                    (self.device.scroll + 20).min(self.device.preview.code.len().saturating_sub(1))
            }
            KeyCode::PageUp => self.device.scroll = self.device.scroll.saturating_sub(20),
            KeyCode::Right => self.device.column = self.device.column.saturating_add(4),
            KeyCode::Left => self.device.column = self.device.column.saturating_sub(4),
            KeyCode::Home => {
                self.device.scroll = 0;
                self.device.column = 0;
            }
            KeyCode::End => self.device.scroll = self.device.preview.code.len().saturating_sub(1),
            _ => {}
        }
    }
    fn menu_key(&mut self, code: KeyCode) {
        let selected = self.menu.unwrap();
        match code {
            KeyCode::Left | KeyCode::Char('h') => {
                self.menu = Some((selected + PAGES.len()) % (PAGES.len() + 1))
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.menu = Some((selected + 1) % (PAGES.len() + 1))
            }
            KeyCode::Home => self.menu = Some(0),
            KeyCode::End => self.menu = Some(PAGES.len()),
            KeyCode::Enter => {
                if selected == 0 {
                    self.act(Action::ProjectMenu);
                } else {
                    self.act(Action::Page(selected - 1));
                }
            }
            KeyCode::Esc | KeyCode::F(10) | KeyCode::Char('m') => self.menu = None,
            KeyCode::Char(c @ '1'..='8') => self.act(Action::Page(c as usize - '1' as usize)),
            _ => {}
        }
    }
    pub fn recent_projects(&self) -> Vec<usize> {
        self.projects
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                self.current
                    .as_ref()
                    .is_none_or(|current| current.path != p.path)
            })
            .take(8)
            .map(|(index, _)| index)
            .collect()
    }
    fn project_menu_key(&mut self, code: KeyCode) {
        let selected = self.project_menu.unwrap();
        let recent = self.recent_projects();
        let count = recent.len() + 1;
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.project_menu = Some((selected + 1) % count),
            KeyCode::Up | KeyCode::Char('k') => {
                self.project_menu = Some((selected + count - 1) % count)
            }
            KeyCode::Home => self.project_menu = Some(0),
            KeyCode::End => self.project_menu = Some(count - 1),
            KeyCode::Enter => {
                if selected == 0 {
                    self.act(Action::Back);
                } else if let Some(index) = recent.get(selected - 1) {
                    self.act(Action::Open(*index));
                }
            }
            KeyCode::Esc | KeyCode::Char('p') | KeyCode::F(10) => self.project_menu = None,
            _ => {}
        }
    }
    fn browser_key(&mut self, key: KeyEvent) {
        let browser = self.browser.as_mut().unwrap();
        if browser.editing {
            match key.code {
                KeyCode::Esc => {
                    browser.editing = false;
                    browser.path = Input::new(browser.directory.display().to_string());
                }
                KeyCode::Enter => {
                    let path = expand_path(browser.path.value.trim());
                    if path.is_file() {
                        match validate_apk(&path).and_then(|_| Ok(fs::canonicalize(&path)?)) {
                            Ok(path) => {
                                if !browser.chosen.contains(&path) {
                                    browser.chosen.push(path);
                                }
                                browser.editing = false;
                                self.act(Action::BrowserAccept);
                                return;
                            }
                            Err(e) => self.message = format!("{e:#}"),
                        }
                    } else {
                        let previous = browser.directory.clone();
                        browser.directory = path;
                        match browser.reload() {
                            Ok(()) => {
                                browser.editing = false;
                                self.message.clear();
                            }
                            Err(e) => {
                                browser.directory = previous;
                                self.message = format!("Cannot open folder: {e:#}");
                            }
                        }
                    }
                }
                code => browser.path.key(code),
            }
            return;
        }
        let result = match key.code {
            KeyCode::Esc => {
                self.browser = None;
                self.import_into = None;
                self.message.clear();
                return;
            }
            KeyCode::Char('a') => {
                self.act(Action::BrowserAccept);
                return;
            }
            KeyCode::Char('g') => {
                browser.editing = true;
                Ok(())
            }
            KeyCode::Down | KeyCode::Char('j') => {
                browser.selected =
                    (browser.selected + 1).min(browser.entries.len().saturating_sub(1));
                Ok(())
            }
            KeyCode::Up | KeyCode::Char('k') => {
                browser.selected = browser.selected.saturating_sub(1);
                Ok(())
            }
            KeyCode::Char(' ') => browser.toggle(),
            KeyCode::Enter
                if browser
                    .entries
                    .get(browser.selected)
                    .is_some_and(|p| p.is_file()) =>
            {
                let path = browser.entries[browser.selected].clone();
                if !browser.chosen.contains(&path)
                    && let Err(e) = browser.toggle()
                {
                    self.message = format!("{e:#}");
                    return;
                }
                self.act(Action::BrowserAccept);
                return;
            }
            KeyCode::Enter | KeyCode::Right => browser.activate(),
            KeyCode::Backspace | KeyCode::Left => {
                if let Some(parent) = browser.directory.parent() {
                    browser.directory = parent.into();
                    browser.reload()
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        };
        if let Err(e) = result {
            self.message = format!("{e:#}");
        }
    }
    fn annotation_save(&mut self) {
        let Some(mut draft) = self.annotation_draft.take() else {
            return;
        };
        if draft.source.is_some() {
            match self.save_code_highlight(&mut draft) {
                Ok(()) => {
                    self.message = format!(
                        "Saved {} annotation and description",
                        draft.category.label()
                    )
                }
                Err(e) => {
                    self.message = format!("{e:#}");
                    self.annotation_draft = Some(draft);
                }
            }
            return;
        }
        let result = self.content.annotations.apply_description(
            draft.category,
            draft.start,
            draft.end,
            draft.input.value.clone(),
            &self.content.code,
        );
        match result {
            Ok(()) => {
                self.content.anchor = None;
                self.message = format!(
                    "Saved {} annotation and description",
                    draft.category.label()
                );
                if let Err(e) = self.content.pin_current() {
                    self.message = format!("Annotation saved; open-file state: {e:#}");
                }
            }
            Err(e) => {
                self.message = format!("{e:#}");
                self.annotation_draft = Some(draft);
            }
        }
    }
    pub(crate) fn add_selected_decompiler_to_poc(&mut self) {
        if let Some((start, end)) = self.content.selection()
            && let Some(code) = crate::annotations::quote(&self.content.code, start, end)
        {
            let language = self
                .content
                .opened
                .as_ref()
                .and_then(|p| p.extension())
                .and_then(|s| s.to_str())
                .unwrap_or("text")
                .to_owned();
            let mut cell =
                crate::poc::CellInput::new("Analyzed code", crate::poc::Kind::Snippet, code);
            cell.language = language;
            self.send_to_poc(cell);
        }
    }
    pub(crate) fn save_code_report(&mut self, dynamic: bool) {
        let result = (|| -> Result<std::path::PathBuf> {
            let project = self.current.as_ref().context("No project selected")?;
            let workspace = crate::api::Workspace::with_store(self.store.clone());
            if dynamic {
                let tab = &self.dynamic.config.tabs[self.dynamic.config.active];
                let script = &tab.scripts[tab.selected_script];
                let text = self.dynamic.selected_text().context("Select code first")?;
                workspace.save_report(
                    project,
                    &format!("Frida {}", script.name),
                    "javascript",
                    &text,
                )
            } else {
                let (start, end) = self.content.selection().context("Select code first")?;
                let text = crate::annotations::quote(&self.content.code, start, end)
                    .context("Selection is empty")?;
                let file = self.content.opened.as_ref().context("No file opened")?;
                workspace.save_report(
                    project,
                    &file.file_name().unwrap_or_default().to_string_lossy(),
                    if file
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
                    {
                        "xml"
                    } else {
                        "java"
                    },
                    &text,
                )
            }
        })();
        self.message = result
            .map(|path| format!("Saved report data: {}", path.display()))
            .unwrap_or_else(|error| format!("{error:#}"));
    }

    pub(crate) fn copy_text(&mut self, text: String) {
        if self.action_job.is_some() {
            self.message = "An item action is still running".into();
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.action_job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(crate::item_actions::copy(&text).unwrap_or_else(|e| e.to_string()));
        });
    }
    pub(crate) fn copy_code_selection(&mut self) {
        if let Some((start, end)) = self.content.selection()
            && let Some(text) = crate::annotations::quote(&self.content.code, start, end)
        {
            self.copy_text(text);
        }
    }
    fn annotation_jump(&mut self, index: usize) {
        if let Some(annotation) = self.content.annotations.items.get(index) {
            if !annotation.active {
                self.message="Stale annotation: source changed and the saved text is missing or ambiguous · d removes it".into();
                return;
            }
            let pos = annotation.start;
            self.content.set_cursor(pos);
            self.content.anchor = None;
            self.content.annotation_popup = None;
            self.content.ensure_cursor_visible();
        }
    }
    fn annotation_key(&mut self, key: KeyEvent) -> bool {
        if self.content.preview_image.is_some() {
            return false;
        }
        use crate::annotations::{Popup, Position};
        if let Some(popup) = self.content.annotation_popup {
            let Popup::List(selected) = popup;

            let count = self.content.annotations.items.len();
            match key.code {
                KeyCode::Esc | KeyCode::Char('A') => self.content.annotation_popup = None,
                KeyCode::Down | KeyCode::Char('j') => {
                    self.content.annotation_popup =
                        Some(Popup::List((selected + 1).min(count.saturating_sub(1))))
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.content.annotation_popup = Some(Popup::List(selected.saturating_sub(1)))
                }
                KeyCode::Enter => self.annotation_jump(selected),
                KeyCode::Char('p') if count > 0 => self.ai_poc_annotation(selected),
                KeyCode::Char('e') if count > 0 => {
                    let a = &self.content.annotations.items[selected];
                    if a.active {
                        self.annotation_draft = Some(AnnotationDraft {
                            source: None,
                            category: a.category,
                            start: a.start,
                            end: a.end,
                            input: Input::new(a.description.clone()),
                        });
                        self.content.annotation_popup = None;
                    } else {
                        self.message =
                            "Stale annotation cannot be edited until its text is restored".into();
                    }
                }
                KeyCode::Char('d') if count > 0 => {
                    match self
                        .content
                        .annotations
                        .remove(selected, &self.content.code)
                    {
                        Ok(()) => {
                            self.content.annotation_popup =
                                Some(Popup::List(selected.min(count.saturating_sub(2))));
                            self.message = "Removed annotation".into();
                        }
                        Err(e) => self.message = format!("{e:#}"),
                    }
                }
                _ => {}
            }
            return true;
        }
        if key.modifiers.contains(KeyModifiers::SHIFT)
            && matches!(
                key.code,
                KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Home
                    | KeyCode::End
            )
        {
            if self.content.anchor.is_none() {
                self.content.anchor = Some(self.content.cursor);
                self.content.line_selection = false;
                self.content.selection_exclusive = true;
            }
            self.content.viewer_key(key.code);
            return true;
        }
        match key.code {
            KeyCode::Char('v') => self.content.visual(false),
            KeyCode::Char('V') => self.content.visual(true),
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !self.content.code.is_empty() {
                    self.content.anchor = Some(Position::default());
                    self.content.line_selection = true;
                    self.content.viewer_key(KeyCode::End);
                }
            }
            KeyCode::Char('a') | KeyCode::Enter
                if key.code == KeyCode::Char('a') || self.content.anchor.is_some() =>
            {
                self.open_code_menu(crate::code_menu::Target::Decompiler, None)
            }
            KeyCode::Char('A') => self.content.annotation_popup = Some(Popup::List(0)),
            KeyCode::Char('y') => self.copy_code_selection(),
            KeyCode::Char('d') => {
                if self
                    .content
                    .annotations
                    .category_at(self.content.cursor.line, self.content.cursor.column)
                    .is_some()
                    && let Err(e) =
                        self.remove_cursor_highlight(crate::code_menu::Target::Decompiler)
                {
                    self.message = format!("{e:#}");
                }
            }
            KeyCode::Char('u') => {
                self.message = self
                    .content
                    .annotations
                    .undo(&self.content.code)
                    .map(|_| "Undid annotation change".into())
                    .unwrap_or_else(|e| format!("{e:#}"))
            }
            KeyCode::Esc if self.content.anchor.is_some() => self.content.anchor = None,
            KeyCode::Char('g' | 'G' | 'h' | 'j' | 'k' | 'l' | '0' | '$') => {
                self.content.viewer_key(key.code)
            }
            KeyCode::Home if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.content.viewer_key(KeyCode::Char('g'))
            }
            _ => return false,
        }
        true
    }
    fn annotation_mouse(&mut self, event: MouseEvent) -> bool {
        if self.content.preview_image.is_some() {
            return false;
        }
        use crate::annotations::Position;
        use crossterm::event::MouseButton;
        if self.screen != Screen::Workspace
            || self.page != 1
            || self.modal_search()
            || self.browser.is_some()
            || self.item_menu.is_some()
            || self.project_menu.is_some()
            || self.menu.is_some()
            || self.permission_popup
            || self.content.annotation_popup.is_some()
            || self.annotation_draft.is_some()
        {
            return false;
        }
        if event.kind == MouseEventKind::Up(MouseButton::Left) {
            self.code_drag = false;
            return false;
        }
        if !self.code_area.contains((event.column, event.row).into()) {
            return false;
        }
        let line = self.content.scroll + (event.row - self.code_area.y) as usize;
        if line >= self.content.code.len() {
            return false;
        }
        let cell =
            self.content.column + (event.column - self.code_area.x).saturating_sub(8) as usize;
        let pos = Position {
            line,
            column: crate::annotations::character_at_cell(&self.content.code[line], cell),
        };
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.logcat.focused = false;
                self.content.focus = 1;
                if event.modifiers.contains(KeyModifiers::SHIFT) {
                    if self.content.anchor.is_none() {
                        self.content.anchor = Some(self.content.cursor);
                        self.content.selection_exclusive = true;
                    }
                } else {
                    self.content.anchor = None;
                    self.content.selection_exclusive = false;
                }
                self.content.set_cursor(pos);
                self.content.line_selection = false;
                self.code_drag = true;
            }
            MouseEventKind::Drag(MouseButton::Left) if self.code_drag => {
                if self.content.anchor.is_none() {
                    self.content.anchor = Some(self.content.cursor);
                }
                self.content.set_cursor(pos);
                self.content.ensure_cursor_visible();
            }
            MouseEventKind::Down(MouseButton::Right) => {
                self.logcat.focused = false;
                self.content.focus = 1;
                if !self
                    .content
                    .selection()
                    .is_some_and(|(a, b)| a <= pos && pos < b)
                {
                    self.content.anchor = None;
                    self.content.set_cursor(pos);
                }
                self.open_code_menu(
                    crate::code_menu::Target::Decompiler,
                    Some((event.column, event.row)),
                );
            }
            _ => return false,
        }
        true
    }
    fn logcat_key(&mut self, key: KeyEvent) {
        if let Some(selected) = self.logcat.level_menu {
            match key.code {
                KeyCode::Down => self.logcat.level_menu = Some((selected + 1) % 6),
                KeyCode::Up => self.logcat.level_menu = Some((selected + 5) % 6),
                KeyCode::Enter => self.act(Action::LogLevel(selected)),
                KeyCode::Esc => self.logcat.level_menu = None,
                _ => {}
            }
            return;
        }
        if self.logcat.editing {
            match key.code {
                KeyCode::Enter => {
                    self.logcat.apply();
                    if self.logcat.filter_error.is_none() {
                        self.logcat.editing = false;
                    }
                }
                KeyCode::Esc | KeyCode::Tab => {
                    self.logcat.editing = false;
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.logcat.input = Input::default()
                }
                code => self.logcat.input.key(code),
            }
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc => self.logcat.focused = false,
            KeyCode::Char('/') | KeyCode::Tab => self.logcat.editing = true,
            KeyCode::Char('p') | KeyCode::Char(' ') => self.act(Action::LogPause),
            KeyCode::Char('c') => self.act(Action::LogClear),
            KeyCode::Char('f') | KeyCode::End => self.act(Action::LogFollow),
            KeyCode::Char('r') => self.act(Action::LogRestart),
            KeyCode::Char('l') => self.act(Action::LogLevelMenu),
            KeyCode::Up => self.logcat.move_selection(-1),
            KeyCode::Down => self.logcat.move_selection(1),
            KeyCode::PageUp => self.logcat.move_selection(-10),
            KeyCode::PageDown => self.logcat.move_selection(10),
            KeyCode::Home => {
                self.logcat.follow = false;
                self.logcat.selected = 0;
            }
            KeyCode::Left => self.logcat.column = self.logcat.column.saturating_sub(4),
            KeyCode::Right => self.logcat.column = self.logcat.column.saturating_add(4),
            KeyCode::Enter if self.action_job.is_none() => {
                if let Some(e) = self
                    .logcat
                    .filtered
                    .get(self.logcat.selected)
                    .and_then(|i| self.logcat.entries.get(*i))
                {
                    let value = format!(
                        "{} {}-{} {}/{} {}",
                        e.time, e.pid, e.tid, e.level, e.tag, e.message
                    );
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.action_job = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(
                            crate::item_actions::copy(&value).unwrap_or_else(|e| e.to_string()),
                        );
                    });
                }
            }
            _ => {}
        }
    }
    fn file_menu_mouse(&mut self, event: MouseEvent) -> bool {
        if self
            .item_menu
            .as_ref()
            .is_none_or(|m| m.module != crate::item_actions::DECOMPILER_FILE)
        {
            return false;
        }
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains((event.column, event.row).into()))
            .map(|(_, a)| *a);
        match event.kind {
            MouseEventKind::Moved => {
                let menu = self.item_menu.as_mut().unwrap();
                match hit {
                    Some(Action::ItemRoot(index)) => menu.select_root(index, &self.content),
                    Some(Action::ExecuteItem(index)) if menu.child.is_some() => {
                        menu.child = Some(index);
                        menu.child_focus = true;
                    }
                    _ => (),
                }
            }
            MouseEventKind::Down(crossterm::event::MouseButton::Left) => match hit {
                Some(action @ (Action::ItemRoot(_) | Action::ExecuteItem(_))) => self.act(action),
                _ => self.item_menu = None,
            },
            MouseEventKind::ScrollDown => {
                self.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            }
            MouseEventKind::ScrollUp => self.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
            _ => (),
        }
        true
    }
    pub fn mouse(&mut self, event: MouseEvent) {
        if self.poc_capture_mouse(event) {
            return;
        }
        if self.static_table_mouse(event) {
            return;
        }
        if self.code_menu_mouse(event) {
            return;
        }
        if self.deobfuscation.dialog.is_some() {
            if matches!(
                event.kind,
                MouseEventKind::Down(crossterm::event::MouseButton::Left)
            ) && let Some((_, Action::DeobfuscationChoice(choice))) = self
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains((event.column, event.row).into()))
            {
                self.deobfuscation_choice(*choice);
            }
            return;
        }
        if self.rename.dialog.is_some() {
            return;
        }
        if self.workflow.active() {
            if matches!(
                event.kind,
                MouseEventKind::Down(crossterm::event::MouseButton::Left)
            ) && let Some((_, Action::WorkflowChoice(choice))) = self
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains((event.column, event.row).into()))
            {
                self.workflow_choose(*choice);
            }
            return;
        }

        if self.file_menu_mouse(event) {
            return;
        }
        if self.endpoints_mouse(event) {
            return;
        }

        if self.ai.visible && self.ai.area.contains((event.column, event.row).into()) {
            match event.kind {
                MouseEventKind::ScrollDown => self.ai_action(crate::ai_tui::Command::Scroll(3)),
                MouseEventKind::ScrollUp => self.ai_action(crate::ai_tui::Command::Scroll(-3)),
                MouseEventKind::Down(crossterm::event::MouseButton::Left) => {
                    if let Some((_, Action::Ai(command))) = self
                        .hits
                        .iter()
                        .rev()
                        .find(|(r, _)| r.contains((event.column, event.row).into()))
                    {
                        self.ai_action(*command);
                    }
                }
                _ => (),
            }
            return;
        }

        if self.screen == Screen::Workspace
            && self.page == 2
            && self.item_menu.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
            && self.search.is_none()
            && self.dynamic.naming.is_none()
            && self.dynamic.completion.is_none()
            && self.dynamic.output_menu.is_none()
            && self.dynamic.execution_menu.is_none()
            && self.annotation_draft.is_none()
            && self.dynamic.choices.is_none()
            && !self.dynamic.hook_menu
            && self.dynamic.selection_mouse(event)
        {
            self.logcat.focused = false;
            if self.dynamic.selection_menu {
                self.dynamic.selection_menu = false;
                self.open_code_menu(
                    crate::code_menu::Target::Dynamic,
                    Some((event.column, event.row)),
                );
            }
            return;
        }

        if self.poc_mouse(event) {
            return;
        }
        if self.page == 1
            && !self.modal_search()
            && self.item_menu.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
            && self.browser.is_none()
            && self
                .content
                .note
                .area
                .contains((event.column, event.row).into())
        {
            match event.kind {
                MouseEventKind::ScrollDown => self.content.note.scroll_by(3),
                MouseEventKind::ScrollUp => self.content.note.scroll_by(-3),
                _ => (),
            }
            return;
        }
        if self.definition_mouse(event) {
            return;
        }
        if self.annotation_mouse(event) {
            return;
        }
        if self.logcat.visible
            && self.logcat_area.contains((event.column, event.row).into())
            && matches!(
                event.kind,
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
            )
        {
            self.logcat.focused = true;
            self.logcat
                .move_selection(if event.kind == MouseEventKind::ScrollDown {
                    3
                } else {
                    -3
                });
            return;
        }

        match event.kind {
            MouseEventKind::Down(crossterm::event::MouseButton::Left) => {
                if let Some((_, action)) = self
                    .hits
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains((event.column, event.row).into()))
                {
                    self.act(*action);
                }
            }
            MouseEventKind::ScrollDown => {
                self.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            }
            MouseEventKind::ScrollUp => self.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn square_brackets_cycle_open_decompiler_files_including_from_a_temporary_preview() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = temp.path().into();
        app.content.focus = 1;
        let a = temp.path().join("A.java");
        let b = temp.path().join("B.java");
        let c = temp.path().join("C.java");
        for file in [&a, &b, &c] {
            fs::write(file, "class Fixture {}\n").unwrap();
        }
        app.content.open(a.clone()).unwrap();
        app.content.open(b.clone()).unwrap();
        app.key(KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE));
        assert_eq!(app.content.opened.as_ref(), Some(&a));
        app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
        assert_eq!(app.content.opened.as_ref(), Some(&b));
        app.content.preview(c).unwrap();
        app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
        assert_eq!(app.content.opened.as_ref(), Some(&a));
    }
    #[test]
    fn unicode_input_edits_at_character_boundaries() {
        let mut input = Input::new("a🔎é".into());
        input.key(KeyCode::Left);
        input.key(KeyCode::Backspace);
        assert_eq!(input.value, "aé");
        input.insert("中\n");
        assert_eq!(input.value, "a中é");
        input.key(KeyCode::Delete);
        assert_eq!(input.value, "a中");
    }
    #[test]
    fn browser_selects_multiple_files_and_cancels_changes() {
        let temp = tempfile::tempdir().unwrap();
        let directory = fs::canonicalize(temp.path()).unwrap();
        for name in ["one.apk", "two.APK", "ignore.txt"] {
            fs::write(directory.join(name), b"PK\x03\x04fixture").unwrap();
        }
        let mut browser = Browser::new(directory.clone(), vec![]).unwrap();
        assert!(!browser.entries.iter().any(|p| p.ends_with("ignore.txt")));
        for name in ["one.apk", "two.APK"] {
            browser.selected = browser
                .entries
                .iter()
                .position(|p| p.ends_with(name))
                .unwrap();
            browser.toggle().unwrap();
        }
        assert_eq!(browser.chosen.len(), 2);
        let mut app = App::new(Store {
            index: directory.join("index.json"),
            default_root: directory.join("projects"),
        });
        app.browser = Some(browser);
        app.act(Action::BrowserAccept);
        assert_eq!(app.form.apks.len(), 2);
        app.browser = Some(Browser::new(directory, vec![]).unwrap());
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.form.apks.len(), 2);
    }
    #[test]
    fn menu_navigation_reserves_content_keys_and_commits_only_on_enter() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        });
        app.screen = Screen::Workspace;
        let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut app, KeyCode::Esc);
        assert!(app.screen == Screen::Workspace);
        assert_eq!(app.page, 0);
        for key in [
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::Right,
            KeyCode::Left,
        ] {
            press(&mut app, key);
            assert_eq!(app.page, 0);
            assert!(app.menu.is_none());
        }
        press(&mut app, KeyCode::Char('m'));
        press(&mut app, KeyCode::Right);
        assert_eq!(app.page, 0);
        assert_eq!(app.menu, Some(2));
        press(&mut app, KeyCode::Esc);
        assert!(app.screen == Screen::Workspace);
        assert_eq!(app.page, 0);
        press(&mut app, KeyCode::F(10));
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.page, 1);
        assert!(app.menu.is_none());
        press(&mut app, KeyCode::Char('m'));
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.project_menu, Some(0));
        assert!(app.screen == Screen::Workspace);
        press(&mut app, KeyCode::Enter);
        assert!(app.screen == Screen::Projects);
        assert!(app.menu.is_none());
    }
    #[test]
    fn resumes_last_project_and_switches_recent_projects() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        store.create("First", &store.default_root, &[]).unwrap();
        store.create("Second", &store.default_root, &[]).unwrap();
        let mut app = App::new(store);
        assert!(app.screen == Screen::Workspace);
        assert_eq!(app.current.as_ref().unwrap().name, "Second");
        assert_eq!(app.recent_projects().len(), 1);
        app.act(Action::ProjectMenu);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.project_menu.is_none());
        assert!(app.screen == Screen::Workspace);
        app.act(Action::ProjectMenu);
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.current.as_ref().unwrap().name, "First");
        assert!(app.project_menu.is_none());
        let reopened = App::new(app.store);
        assert_eq!(reopened.current.as_ref().unwrap().name, "First");
    }
    #[test]
    fn unavailable_last_project_falls_back_to_next_available_project() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let first = store.create("First", &store.default_root, &[]).unwrap();
        let second = store.create("Second", &store.default_root, &[]).unwrap();
        fs::remove_dir_all(second.path).unwrap();
        let app = App::new(store);
        assert_eq!(app.current.as_ref().unwrap().path, first.path);
        assert!(app.screen == Screen::Workspace);
        assert!(app.message.contains("Unavailable project"));
    }
    #[test]
    #[ignore = "requires aapt2, JADX and Java"]
    fn automatic_creation_and_empty_project_repair() {
        let temp = tempfile::tempdir().unwrap();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/app.apk");
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.act(Action::New);
        app.form.name = Input::new("Created".into());
        app.form.apks.push(source.clone());
        app.act(Action::Create);
        fn wait(app: &mut App) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while app.job.is_some() && std::time::Instant::now() < deadline {
                app.poll_job();
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(app.job.is_none());
            assert!(app.message.is_empty(), "{}", app.message);
            assert!(app.screen == Screen::Workspace);
            assert_eq!(app.content.info.package, "com.f1.fixture");
            assert!(
                app.content
                    .root
                    .join("sources/com/f1/fixture/MainActivity.java")
                    .is_file()
            );
        }
        wait(&mut app);
        let empty = app
            .store
            .create("Empty", &app.store.default_root, &[])
            .unwrap();
        app.activate(empty);
        app.act(Action::AddApks);
        app.browser.as_mut().unwrap().chosen = vec![source];
        app.act(Action::BrowserAccept);
        wait(&mut app);
        let project = app.current.as_ref().unwrap();
        assert_eq!(project.apks.len(), 1);
        assert!(read_project(&project.path).unwrap().apks.len() == 1);
    }
    #[test]
    fn file_menu_opens_vim_only_after_explicit_selection() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = temp.path().to_path_buf();
        let path = temp.path().join("MainActivity.java");
        fs::write(&path, "class Main {}").unwrap();
        app.content.preview(path).unwrap();
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.open_in_vim.is_none());
        app.content.focus = 1;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.open_in_vim.is_none());
        assert_eq!(
            app.item_menu.as_ref().unwrap().module,
            crate::item_actions::DECOMPILER_FILE
        );
        let actions =
            crate::item_actions::available(crate::item_actions::DECOMPILER_FILE, 0, &app.content);
        assert_eq!(
            actions,
            vec![
                crate::item_actions::ItemAction::OpenVim,
                crate::item_actions::ItemAction::AddPoc,
                crate::item_actions::ItemAction::AiMenu,
            ]
        );
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.open_in_vim, app.content.opened);
    }
    #[test]
    fn browser_annotation_search_previews_in_place_and_code_global_is_literal() {
        use crate::{
            annotations::{Annotations, Category, Position},
            search::Scope,
        };
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Search", &store.default_root, &[]).unwrap();
        for package in ["com.first", "com.second"] {
            let root = project.path.join(format!("Android/{package}/Decompiler"));
            fs::create_dir_all(root.join("sources")).unwrap();
            let static_dir = root.parent().unwrap().join("Static");
            fs::create_dir_all(&static_dir).unwrap();
            fs::write(
                static_dir.join("app_info.json"),
                serde_json::to_vec(&crate::analysis::AppInfo {
                    package: package.into(),
                    ..Default::default()
                })
                .unwrap(),
            )
            .unwrap();
            fs::write(
                static_dir.join("file_info.json"),
                serde_json::to_vec(&crate::analysis::FileInfo::default()).unwrap(),
            )
            .unwrap();
            let file = root.join("sources/Main.java");
            let source = "class Main { // -annotations\n void test() {}\n}";
            fs::write(&file, source).unwrap();
            let code = crate::annotations::normalize(source);
            let mut data = Annotations::load(&root, &file, &code);
            data.apply_description(
                Category::Interesting,
                Position { line: 1, column: 1 },
                Position {
                    line: 1,
                    column: 15,
                },
                "Inspect handler".into(),
                &code,
            )
            .unwrap();
            project.apks.push(crate::store::Apk {
                name: "app.apk".into(),
                package: package.into(),
                file: format!("Android/{package}/file.apk").into(),
                size: 0,
            });
        }
        let mut app = App::new(store);
        app.current = Some(project.clone());
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.load(&project).unwrap();
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        let wait = |app: &mut App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while app.search.as_ref().is_some_and(|s| s.running)
                && std::time::Instant::now() < deadline
            {
                app.poll_job();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.search.as_ref().unwrap().running);
        };
        key(&mut app, KeyCode::Char('?'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::FileGlobal);
        app.paste("-annotations");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 2);
        for hit in &app.search.as_ref().unwrap().batch.hits {
            assert!(!hit.label.contains(&temp.path().display().to_string()));
            assert!(hit.label.contains("/sources/Main.java:2"));
        }
        assert_eq!(app.content.focus, 0);
        assert_eq!(app.content.cursor.line, 1);
        assert!(
            app.content.buffers.is_empty(),
            "Previews must not pin files"
        );
        key(&mut app, KeyCode::Down);
        assert_eq!(app.content.app, 1);
        assert_eq!(app.content.cursor.line, 1);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.search.as_ref().unwrap().input.value, "-annotations");
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.content.focus, 1);
        key(&mut app, KeyCode::Right);
        assert_eq!(app.content.cursor.column, 2);
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.content.focus, 0);
        key(&mut app, KeyCode::Up);
        assert_eq!(app.content.app, 0);
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Char('?'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::Global);
        app.paste("-annotations");
        key(&mut app, KeyCode::Enter);
        wait(&mut app);
        assert!(
            app.search
                .as_ref()
                .unwrap()
                .batch
                .hits
                .iter()
                .all(|h| h.annotation.is_none())
        );
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 2);
        key(&mut app, KeyCode::Esc);
        app.content.focus = 0;
        key(&mut app, KeyCode::Char('?'));
        app.activate_page(0);
        assert!(
            app.search.is_none(),
            "Browser results belong to Decompiler only"
        );
    }
    #[test]
    fn search_scopes_navigation_and_global_cross_application_results() {
        use crate::search::Scope;
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Search", &store.default_root, &[]).unwrap();
        for (index, package) in ["com.first", "com.second"].iter().enumerate() {
            let base = project.path.join("Android").join(package);
            fs::create_dir_all(base.join("Static")).unwrap();
            fs::create_dir_all(base.join("Decompiler/resources")).unwrap();
            fs::create_dir_all(base.join("Decompiler/sources/nested")).unwrap();
            fs::write(
                base.join("Decompiler/sources/nested/Main.java"),
                if index == 0 {
                    "class Main {\n String value = \"bank bank\";\n}"
                } else {
                    "class Main {\n String value = \"unique_global_needle\";\n}"
                },
            )
            .unwrap();
            fs::write(base.join("Decompiler/resources/AndroidManifest.xml"),format!(r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{package}"><uses-permission android:name="android.permission.INTERNET"/><application><activity android:name=".Main" android:exported="true"/></application></manifest>"#)).unwrap();
            let info = crate::analysis::AppInfo {
                package: (*package).into(),
                name: "BankApp".into(),
                ..Default::default()
            };
            fs::write(
                base.join("Static/app_info.json"),
                serde_json::to_vec(&info).unwrap(),
            )
            .unwrap();
            fs::write(
                base.join("Static/file_info.json"),
                serde_json::to_vec(&crate::analysis::FileInfo::default()).unwrap(),
            )
            .unwrap();
            project.apks.push(crate::store::Apk {
                name: "app.apk".into(),
                file: PathBuf::from("Android").join(package).join("file.apk"),
                size: 0,
                package: (*package).into(),
            });
        }
        fs::write(
            project.path.join("project.json"),
            serde_json::to_vec(&project).unwrap(),
        )
        .unwrap();
        let mut app = App::new(store);
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        let run = |app: &mut App, query: &str| {
            app.paste(query);
            key(app, KeyCode::Enter);
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while app.search.as_ref().is_some_and(|s| s.running)
                && std::time::Instant::now() < limit
            {
                app.poll_job();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(app.search.as_ref().is_none_or(|s| !s.running));
        };
        app.content.focus = 2;
        key(&mut app, KeyCode::Char('/'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::Components);
        run(&mut app, ".Main");
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 1);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.focus, 2);
        app.content.focus = 4;
        key(&mut app, KeyCode::Char('/'));
        run(&mut app, "internet");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.row[4], 0);
        app.act(Action::Page(1));
        key(&mut app, KeyCode::Char('/'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::Files);
        run(&mut app, "main.java");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.focus, 0);
        assert!(app.content.opened.as_ref().unwrap().ends_with("Main.java"));
        app.content.focus = 1;
        key(&mut app, KeyCode::Char('/'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::Code);
        run(&mut app, "bank");
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 2);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.scroll, 1);
        key(&mut app, KeyCode::Char('n'));
        assert_eq!(app.last_hit, 1);
        key(&mut app, KeyCode::Char('N'));
        assert_eq!(app.last_hit, 0);
        key(&mut app, KeyCode::Char('?'));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::Global);
        run(&mut app, "unique_global_needle");
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 1);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.app, 1);
        assert_eq!(app.content.scroll, 1);
        assert_eq!(app.content.focus, 1);
        key(&mut app, KeyCode::Char('/'));
        key(&mut app, KeyCode::Esc);
        assert!(app.search.is_none());
        app.act(Action::Page(0));
        app.content.focus = 4;
        app.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert!(app.search.is_none());
        app.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::SHIFT));
        assert_eq!(app.search.as_ref().unwrap().scope, Scope::Global);
        assert_eq!(app.page, 1);
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.page, 0);
        assert_eq!(app.content.focus, 4);
    }
    #[test]
    fn list_filters_update_without_enter_and_keep_only_the_latest_query() {
        use crate::search::{Scope, Target};
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Live", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.live/file.apk".into(),
            package: "com.live".into(),
            size: 1,
        });
        let root = project.path.join("Android/com.live/Decompiler");
        fs::create_dir_all(root.join("sources/nested")).unwrap();
        for name in ["Main.java", "Helper.java"] {
            fs::write(root.join("sources/nested").join(name), "class Test {}\n").unwrap();
        }
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.content.root = root;
        app.content.rebuild();
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.live"><uses-permission android:name="android.permission.INTERNET"/><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".Main" android:exported="true"/><service android:name=".Worker"/></application></manifest>"#;
        (app.content.components, app.content.permissions) =
            crate::manifest::parse(xml, &Default::default()).unwrap();
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        app.page = 0;
        app.content.focus = 2;
        key(&mut app, KeyCode::Char('/'));
        for c in "service".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        let search = app.search.as_ref().unwrap();
        assert!(search.editing && search.submitted);
        assert_eq!(search.batch.hits.len(), 1);
        assert!(matches!(search.batch.hits[0].target, Target::Component(1)));
        key(&mut app, KeyCode::Backspace);
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 1);
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 2);
        app.paste("no-match");
        assert!(app.search.as_ref().unwrap().batch.hits.is_empty());
        key(&mut app, KeyCode::Esc);
        app.content.focus = 4;
        key(&mut app, KeyCode::Char('/'));
        app.paste("camera");
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 1);
        assert!(
            app.search.as_ref().unwrap().batch.hits[0]
                .label
                .ends_with("CAMERA")
        );
        key(&mut app, KeyCode::Left);
        assert_eq!(
            app.search.as_ref().unwrap().batch.hits.len(),
            1,
            "Moving the caret must not reset a filter"
        );
        key(&mut app, KeyCode::Esc);
        app.page = 1;
        app.content.focus = 0;
        key(&mut app, KeyCode::Char('/'));
        app.paste("Main");
        assert!(app.search.as_ref().unwrap().pending.is_some());
        // Start the old request, replace it immediately, and wait without submitting.
        app.search.as_mut().unwrap().pending = Some(std::time::Instant::now());
        app.poll_job();
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.paste("Helper");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while app.search.as_ref().is_some_and(|s| s.running) && std::time::Instant::now() < deadline
        {
            app.poll_job();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let search = app.search.as_ref().unwrap();
        assert_eq!(search.scope, Scope::Files);
        assert!(search.editing && !search.running);
        assert_eq!(search.batch.hits.len(), 1);
        assert!(search.batch.hits[0].label.ends_with("Helper.java"));
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter);
        assert!(
            app.content
                .opened
                .as_ref()
                .unwrap()
                .ends_with("Helper.java")
        );
        assert!(
            app.content.buffers.is_empty(),
            "Search results preview files without pinning them"
        );
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.buffers.len(), 1);
        // Content search keeps its explicit submission behavior.
        app.content.focus = 1;
        key(&mut app, KeyCode::Char('/'));
        app.paste("Test");
        assert!(!app.search.as_ref().unwrap().submitted);
    }
    #[test]
    fn creation_rejects_empty_apk_selection() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.act(Action::New);
        app.form.name = Input::new("MHL".into());
        app.act(Action::Create);
        assert!(app.job.is_none());
        assert!(app.screen == Screen::Create);
        assert!(app.message.contains("Select at least one APK"));
        assert!(!app.store.default_root.join("MHL").exists());
    }
    #[test]
    fn enter_on_apk_commits_picker_selection() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("app.apk");
        fs::write(&file, b"PK\x03\x04fixture").unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.act(Action::New);
        let mut browser = Browser::new(temp.path().into(), vec![]).unwrap();
        browser.selected = browser
            .entries
            .iter()
            .position(|p| p.ends_with("app.apk"))
            .unwrap();
        app.browser = Some(browser);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.browser.is_none());
        assert_eq!(app.form.apks.len(), 1);
    }
}
