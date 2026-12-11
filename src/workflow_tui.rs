//! Small confirmation/name dialogs. Mutations use shared workspace/domain APIs.
use crate::{
    app::{Action, App, Screen},
    input::Input,
    store::Project,
    ui::{ACCENT, BG, MUTED, SELECTED, TEXT, panel},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::Line,
    widgets::{Clear, Paragraph, Wrap},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
pub enum Kind {
    DeleteProject(Project),
    DeleteScript {
        tab: u64,
        name: String,
        hash: String,
    },
    CloseDynamicTab {
        id: u64,
        name: String,
    },
    Uninstall,
    SaveBuiltin(String),
}
pub struct Dialog {
    pub kind: Kind,
    pub selected: usize,
    pub input: Input,
}
#[derive(Default)]
pub struct State {
    pub dialog: Option<Dialog>,
    job: Option<Job>,
}
enum Done {
    ProjectDeleted,
    Notice(String),
}
struct Job {
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    result: mpsc::Receiver<Result<Done, String>>,
    deleting: bool,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl State {
    pub fn active(&self) -> bool {
        self.dialog.is_some() || self.job.is_some()
    }
}
impl App {
    pub(crate) fn ask_workflow(&mut self, kind: Kind) {
        self.workflow.dialog = Some(Dialog {
            kind,
            selected: 0,
            input: Input::default(),
        });
    }
    pub(crate) fn collect_dynamic_requests(&mut self) {
        if let Some((kind, choice, tab_id)) = self.dynamic.execution_request.take() {
            self.dynamic_execution_action(kind, choice, tab_id);
            return;
        }

        if let Some(id) = self.dynamic.close_requested.take()
            && let Some(tab) = self.dynamic.config.tabs.iter().find(|tab| tab.id == id)
        {
            self.ask_workflow(Kind::CloseDynamicTab {
                id,
                name: tab.name.clone(),
            });
            return;
        }
        if std::mem::take(&mut self.dynamic.delete_requested) {
            let tab = &self.dynamic.config.tabs[self.dynamic.config.active];
            let script = &tab.scripts[tab.selected_script];
            self.ask_workflow(Kind::DeleteScript {
                tab: tab.id,
                name: script.name.clone(),
                hash: crate::dynamic::script_hash(&script.source),
            });
        }
    }
    pub(crate) fn workflow_key(&mut self, key: KeyEvent) -> bool {
        if let Some(job) = &self.workflow.job {
            if !job.deleting && key.code == KeyCode::Esc {
                job.cancel.store(true, Ordering::Relaxed);
            }
            return true;
        }
        let Some(dialog) = &mut self.workflow.dialog else {
            return false;
        };
        if key.code == KeyCode::Esc {
            self.workflow.dialog = None;
            return true;
        }
        if matches!(dialog.kind, Kind::SaveBuiltin(_)) {
            if key.code == KeyCode::Enter {
                self.workflow_choose(1);
            } else if key.code == KeyCode::Char('u')
                && key.modifiers.contains(KeyModifiers::CONTROL)
            {
                dialog.input = Input::default();
            } else if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                && (dialog.input.value.len() < 256 || !matches!(key.code, KeyCode::Char(_)))
            {
                dialog.input.key(key.code);
            }
        } else {
            let count = if matches!(dialog.kind, Kind::Uninstall) {
                3
            } else {
                2
            };
            match key.code {
                KeyCode::Left | KeyCode::Up | KeyCode::BackTab => {
                    dialog.selected = (dialog.selected + count - 1) % count
                }
                KeyCode::Right | KeyCode::Down | KeyCode::Tab => {
                    dialog.selected = (dialog.selected + 1) % count
                }
                KeyCode::Enter => {
                    let choice = dialog.selected;
                    self.workflow_choose(choice);
                }
                _ => (),
            }
        }
        true
    }
    pub(crate) fn workflow_choose(&mut self, choice: usize) {
        let Some(mut dialog) = self.workflow.dialog.take() else {
            return;
        };
        if choice == 0 {
            return;
        }
        let result = (|| -> Result<()> {
            match &dialog.kind {
                Kind::CloseDynamicTab { id, name } => {
                    ensure!(choice == 1, "Invalid choice");
                    self.dynamic.close_tab(*id)?;
                    self.message = format!("Closed {name}");
                }
                Kind::SaveBuiltin(source) => {
                    let ws = crate::api::Workspace::with_store(self.store.clone());
                    let entry = ws.save_builtin_script(&dialog.input.value, source)?;
                    self.dynamic.builtins = ws.script_library().entries()?;
                    self.message = format!(
                        "Saved {} to the shared Built-in Scripts library",
                        entry.name
                    );
                }
                Kind::DeleteScript { tab, name, hash } => {
                    ensure!(choice == 1, "Invalid choice");
                    ensure!(
                        self.dynamic.running_tab != Some(*tab),
                        "Stop this tab's Frida session before deleting its script"
                    );
                    self.dynamic.save()?;
                    let (config, revision) =
                        crate::dynamic::delete_script(&self.dynamic.base, *tab, name, hash)?;
                    self.dynamic.accept_workspace(config, revision);
                    self.dynamic.dirty = false;
                    self.dynamic.reset_editor();
                    self.message = format!("Deleted {name}");
                }
                Kind::DeleteProject(project) => {
                    ensure!(choice == 1, "Invalid choice");
                    ensure!(
                        self.job.is_none()
                            && !self.install.busy
                            && !self.dynamic.proxy_busy
                            && !self.rename.busy()
                            && !self.deobfuscation.busy(),
                        "Wait for import, installation, or proxy operations before deleting a project"
                    );
                    if self
                        .current
                        .as_ref()
                        .is_some_and(|p| p.path == project.path)
                    {
                        self.close_project_panels();
                        if let Some(mut task) = self.decompile_task.take() {
                            task.shutdown();
                        }
                        self.save_editor()?;
                        self.poc.shutdown();
                        self.poc = Default::default();
                        self.dynamic.shutdown();
                        self.dynamic.clear_project();
                        self.current = None;
                        self.content = Default::default();
                    }
                    let ws = crate::api::Workspace::with_store(self.store.clone());
                    let project = project.clone();
                    self.start_workflow(true, move |cancel| {
                        ws.with_cancel(cancel).delete_project(&project)?;
                        Ok(Done::ProjectDeleted)
                    });
                    self.message =
                        format!("Deleting {} and all its files…", project_name(&dialog.kind));
                }
                Kind::Uninstall => {
                    ensure!(choice == 1 || choice == 2, "Invalid choice");
                    let ws = crate::api::Workspace::with_store(self.store.clone());
                    let app = ws.application(
                        self.current.as_ref().context("No project")?,
                        self.current
                            .as_ref()
                            .and_then(|p| p.apks.get(self.content.app))
                            .map(|apk| apk.package.as_str()),
                    )?;
                    let serial = self.device_override.clone();
                    let keep = choice == 1;
                    self.start_workflow(false, move |cancel| {
                        Ok(Done::Notice(ws.with_cancel(cancel).uninstall(
                            &app,
                            serial.as_deref(),
                            keep,
                        )?))
                    });
                    self.message = "Uninstalling application…".into();
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.message = format!("{error:#}");
            dialog.selected = 0;
            self.workflow.dialog = Some(dialog);
        }
    }
    fn start_workflow(
        &mut self,
        deleting: bool,
        work: impl FnOnce(Arc<AtomicBool>) -> Result<Done> + Send + 'static,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = cancel.clone();
        let (tx, result) = mpsc::channel();
        let worker = thread::spawn(move || {
            let _ = tx.send(work(stopped).map_err(|e| format!("{e:#}")));
        });
        self.workflow.job = Some(Job {
            cancel,
            worker: Some(worker),
            result,
            deleting,
        });
    }
    pub(crate) fn poll_workflow(&mut self) {
        let result = self
            .workflow
            .job
            .as_ref()
            .and_then(|job| match job.result.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Action worker stopped".into())),
                Err(_) => None,
            });
        if let Some(result) = result {
            self.workflow.job = None;
            match result {
                Ok(Done::Notice(text)) => self.message = text,
                Ok(Done::ProjectDeleted) => {
                    if let Ok((projects, _)) = self.store.load() {
                        self.projects = projects;
                        self.selected = self.selected.min(self.projects.len().saturating_sub(1));
                    }
                    self.screen = Screen::Projects;
                    self.message = "Project and all its files deleted".into();
                }
                Err(error) => self.message = error,
            }
        }
    }
}
fn project_name(kind: &Kind) -> &str {
    if let Kind::DeleteProject(project) = kind {
        &project.name
    } else {
        "project"
    }
}
pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    if !app.workflow.active() {
        return;
    }
    let width = 70.min(f.area().width.saturating_sub(4));
    let height = 8.min(f.area().height);
    let rect = Rect::new(
        (f.area().width - width) / 2,
        (f.area().height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let (title, body, choices) = if let Some(dialog) = &app.workflow.dialog {
        match &dialog.kind {
        Kind::DeleteProject(project)=>("Delete project",format!("Delete {} and every file/folder in {}? This cannot be undone.",project.name,project.path.display()),vec!["Cancel","Delete permanently"]),
        Kind::DeleteScript{name,..}=>("Delete script",format!("Really delete {name} from this Dynamic workspace and disk?"),vec!["Cancel","Delete file"]),
        Kind::CloseDynamicTab{name,..}=>("Close Dynamic tab",format!("Really close {name}? Script files will remain on disk."),vec!["Cancel","Close tab"]),
        Kind::Uninstall=>("Uninstall application",format!("Uninstall {}? Choose whether Android should keep its data and cache.",app.content.info.package),vec!["Cancel","Keep data (-k)","Delete data"]),
        Kind::SaveBuiltin(_)=>("Save in Built-in Scripts","Name this shared script. It will be available in every project; saving does not enable or run it.".into(),vec![]),
    }
    } else {
        ("Working", app.message.clone(), vec![])
    };
    let block = panel(title, true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let rows = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    f.render_widget(
        Paragraph::new(body)
            .wrap(Wrap { trim: false })
            .style(Style::default().fg(TEXT)),
        rows[0],
    );
    app.hits.clear();
    if let Some(dialog) = &app.workflow.dialog {
        if matches!(dialog.kind, Kind::SaveBuiltin(_)) {
            crate::ui::search_input_row(f, rows[1], &dialog.input, "> ", true);
        } else {
            let cells = Layout::horizontal(
                choices
                    .iter()
                    .map(|_| Constraint::Ratio(1, choices.len() as u32)),
            )
            .split(rows[1]);
            for (i, label) in choices.iter().enumerate() {
                f.render_widget(
                    Paragraph::new(Line::from(*label)).centered().style(
                        Style::default()
                            .fg(if i == dialog.selected { ACCENT } else { TEXT })
                            .bg(if i == dialog.selected { SELECTED } else { BG }),
                    ),
                    cells[i],
                );
                app.hits.push((cells[i], Action::WorkflowChoice(i)));
            }
        }
        f.render_widget(
            Paragraph::new(if choices.is_empty() {
                "Enter save · Esc cancel"
            } else {
                "←→ / Tab choose · Enter confirm · Esc cancel"
            })
            .style(Style::default().fg(MUTED)),
            rows[2],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    fn fixture() -> (tempfile::TempDir, App, Project) {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("Delete fixture", &store.default_root, &[])
            .unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        fs::create_dir_all(project.path.join("Android/com.fixture")).unwrap();
        let mut app = App::new(store);
        app.current = Some(project.clone());
        app.screen = Screen::Workspace;
        app.page = 2;
        app.content.info.package = "com.fixture".into();
        app.dynamic
            .load(project.path.join("Android/com.fixture"))
            .unwrap();
        (temp, app, project)
    }
    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    #[test]
    fn closing_dynamic_tabs_requires_confirmation_and_preserves_script_files() {
        let (_temp, mut app, _project) = fixture();
        app.dynamic.config.add_tab("MainActivity".into()).unwrap();
        let id = app.dynamic.config.tabs[1].id;
        app.dynamic.config.tabs[1].scripts[0].source = "console.log('keep this evidence');".into();
        app.dynamic.dirty = true;
        let script = crate::dynamic::script_path(
            &app.dynamic.base,
            id,
            &app.dynamic.config.tabs[1].scripts[0].name,
        )
        .unwrap();
        press(&mut app, KeyCode::Char('x'));
        assert!(
            matches!(app.workflow.dialog.as_ref().map(|d|&d.kind),Some(Kind::CloseDynamicTab{id:tab,..}) if *tab==id)
        );
        assert_eq!(app.dynamic.config.tabs.len(), 2);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            text.contains("Close Dynamic tab")
                && text.contains("MainActivity")
                && text.contains("Cancel")
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.dynamic.config.tabs.len(), 2);
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.dynamic.config.tabs.len(), 2);
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert!(!app.workflow.active());
        assert_eq!(app.dynamic.config.tabs.len(), 1);
        assert_eq!(
            crate::dynamic::load(&app.dynamic.base)
                .unwrap()
                .0
                .tabs
                .len(),
            1
        );
        assert_eq!(
            fs::read_to_string(script).unwrap(),
            "console.log('keep this evidence');"
        );
        press(&mut app, KeyCode::Char('x'));
        assert!(app.workflow.dialog.is_none());
        assert!(app.message.contains("Global cannot"));
    }
    #[test]
    fn confirmation_cannot_close_a_different_or_running_tab() {
        let (_temp, mut app, _project) = fixture();
        app.dynamic.config.add_tab("First".into()).unwrap();
        let first = app.dynamic.config.tabs[1].id;
        app.dynamic.config.add_tab("Second".into()).unwrap();
        let second = app.dynamic.config.tabs[2].id;
        app.dynamic.running_tab = Some(second);
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.dynamic.config.tabs.len(), 3);
        assert!(app.message.contains("Stop this tab"));
        press(&mut app, KeyCode::Esc);
        app.dynamic.running_tab = None;
        app.dynamic.config.active = 1;
        press(&mut app, KeyCode::Char('x'));
        app.dynamic.config.active = 2;
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert!(app.dynamic.config.tabs.iter().all(|t| t.id != first));
        assert_eq!(
            app.dynamic.config.tabs[app.dynamic.config.active].id,
            second
        );
    }
    #[test]
    fn uninstall_dialog_offers_keep_and_delete_data_and_defaults_to_cancel() {
        let (_temp, mut app, _project) = fixture();
        app.ask_workflow(Kind::Uninstall);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Keep data (-k)") && text.contains("Delete data"));
        press(&mut app, KeyCode::Enter);
        assert!(!app.workflow.active());
    }
    #[test]
    fn project_delete_requires_confirmation_and_removes_the_complete_tree() {
        let (_temp, mut app, project) = fixture();
        fs::create_dir_all(project.path.join("Report/Data/nested")).unwrap();
        fs::write(
            project.path.join("Report/Data/nested/evidence.md"),
            "fixture",
        )
        .unwrap();
        app.screen = Screen::Projects;
        app.projects = vec![project.clone()];
        app.selected = 0;
        press(&mut app, KeyCode::Char('d'));
        assert!(app.workflow.dialog.is_some());
        press(&mut app, KeyCode::Enter);
        assert!(project.path.exists());
        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        let started = Instant::now();
        while app.workflow.active() {
            app.poll_job();
            assert!(started.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!project.path.exists());
        assert!(app.current.is_none());
        assert!(app.projects.is_empty());
        assert!(app.dynamic.base.as_os_str().is_empty());
        assert!(app.store.load().unwrap().0.is_empty());
    }
    #[test]
    fn script_delete_is_confirmed_checks_source_and_deletes_the_real_file() {
        let (_temp, mut app, _project) = fixture();
        app.dynamic.focus = 2;
        app.dynamic.config.tabs[0]
            .add_script("temporary".into(), "console.log('delete me');".into())
            .unwrap();
        app.dynamic.dirty = true;
        app.dynamic.save().unwrap();
        let path = crate::dynamic::script_path(&app.dynamic.base, 0, "temporary").unwrap();
        press(&mut app, KeyCode::Char('d'));
        assert!(app.workflow.dialog.is_some());
        assert!(path.exists());
        press(&mut app, KeyCode::Enter);
        assert!(path.exists());
        press(&mut app, KeyCode::Char('d'));
        fs::write(&path, "console.log('newer external edit');").unwrap();
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert!(path.exists());
        assert!(app.message.contains("changed"));
        press(&mut app, KeyCode::Esc);
        app.dynamic.reload().unwrap();
        app.dynamic.focus = 2;
        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert!(!path.exists());
        assert_eq!(app.dynamic.config.tabs[0].scripts.len(), 1);
    }
    #[test]
    fn selected_code_is_saved_to_the_global_library_without_enabling_it() {
        let (_temp, mut app, _project) = fixture();
        app.dynamic.focus = 2;
        app.dynamic.config.tabs[0].scripts[0].source =
            "const first=1;\nconsole.log('selected');\n".into();
        app.dynamic.cursor = "const first=1;\n".len();
        app.dynamic.begin_selection(true);
        let expected = app.dynamic.selected_text().unwrap();
        app.item_menu = Some(crate::app::ItemMenu {
            child: None,
            child_focus: false,
            module: crate::item_actions::DYNAMIC_SELECTION,
            row: 0,
            selected: 3,
            x: 0,
            y: 0,
        });
        app.act(Action::ExecuteItem(3));
        assert!(app.workflow.dialog.is_some());
        app.paste("Reusable CTF script");
        press(&mut app, KeyCode::Enter);
        let store = crate::scripts::Store::for_workspace(&app.store);
        let entries = store.entries().unwrap();
        let saved = entries
            .iter()
            .find(|e| e.name == "Reusable CTF script")
            .unwrap();
        assert_eq!(
            fs::read_to_string(store.root.join(&saved.file)).unwrap(),
            expected
        );
        assert!(!app.dynamic.config.tabs[0].builtins.contains(&saved.id));
        let other = App::new(app.store.clone());
        assert!(other.dynamic.builtins.iter().any(|e| e.id == saved.id));
    }
}
