//! Thin, cancellable TUI adapter for the shared semantic rename API.
use crate::{
    app::App,
    input::Input,
    renames::{Change, RenameRequest},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
#[derive(Default)]
pub struct State {
    pub dialog: Option<Dialog>,
    job: Option<Job>,
}
pub struct Dialog {
    pub input: Input,
    request: RenameRequest,
}
struct Job {
    root: PathBuf,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    result: mpsc::Receiver<Result<Change, String>>,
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
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}
impl App {
    pub(crate) fn ask_rename(&mut self) {
        if let Some(job) = &self.rename.job {
            job.cancel.store(true, Ordering::Relaxed);
            self.message = "Cancelling JADX rename…".into();
            return;
        }
        let result = (|| -> Result<Dialog> {
            ensure!(
                self.decompile_task.is_none(),
                "Wait for JADX decompilation before renaming"
            );
            let path = self
                .content
                .opened
                .as_ref()
                .context("Open a Java file first")?;
            ensure!(
                path.extension().is_some_and(|e| e == "java"),
                "Select a Java symbol to rename"
            );
            let cursor = self.content.cursor;
            let chars: Vec<_> = self
                .content
                .code
                .get(cursor.line)
                .context("No source line")?
                .chars()
                .collect();
            let identifier = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
            ensure!(
                chars.get(cursor.column).is_some_and(|c| identifier(*c)),
                "Place the cursor on a class, method, field or variable name"
            );
            let mut first = cursor.column;
            let mut last = first;
            while first > 0 && identifier(chars[first - 1]) {
                first -= 1;
            }
            while last < chars.len() && identifier(chars[last]) {
                last += 1;
            }
            let mut input = Input::default();
            input.insert(&chars[first..last].iter().collect::<String>());
            Ok(Dialog {
                input,
                request: RenameRequest {
                    file: path.strip_prefix(&self.content.root)?.into(),
                    line: cursor.line + 1,
                    column: cursor.column + 1,
                    source_hash: crate::annotations::source_hash(&self.content.code),
                    new_name: String::new(),
                },
            })
        })();
        match result {
            Ok(dialog) => self.rename.dialog = Some(dialog),
            Err(e) => self.message = format!("{e:#}"),
        }
    }
    pub(crate) fn rename_key(&mut self, key: KeyEvent) -> bool {
        let Some(dialog) = &mut self.rename.dialog else {
            return false;
        };
        match key.code {
            KeyCode::Esc => self.rename.dialog = None,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.rename.dialog = None;
                self.quit = true;
            }
            KeyCode::Enter => self.submit_rename(),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                dialog.input = Input::default()
            }
            _ if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                && (dialog.input.value.len() < 512 || !matches!(key.code, KeyCode::Char(_))) =>
            {
                dialog.input.key(key.code);
            }
            _ => (),
        }
        true
    }
    fn submit_rename(&mut self) {
        let Some(dialog) = self.rename.dialog.take() else {
            return;
        };
        let start = (|| -> Result<Job> {
            self.content.save_session()?;
            let ws = crate::api::Workspace::with_store(self.store.clone());
            let app = ws.application(
                self.current.as_ref().context("No project selected")?,
                Some(&self.content.info.package),
            )?;
            let mut request = dialog.request;
            request.new_name = dialog.input.value;
            let root = app.decompiler();
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let (tx, result) = mpsc::channel();
            let worker = thread::spawn(move || {
                let _ = tx.send(
                    ws.with_cancel(stop)
                        .rename_symbol(&app, &request)
                        .map_err(|e| format!("{e:#}")),
                );
            });
            Ok(Job {
                root,
                cancel,
                worker: Some(worker),
                result,
            })
        })();
        match start {
            Ok(job) => {
                self.rename.job = Some(job);
                self.message = "JADX rename running in background · F6 cancels".into();
            }
            Err(e) => self.message = format!("{e:#}"),
        }
    }
    pub(crate) fn poll_rename(&mut self) {
        let Some(job) = &self.rename.job else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("JADX rename worker stopped".into()),
        };
        let root = job.root.clone();
        self.rename.job = None;
        match result {
            Ok(change) => {
                if root == self.content.root {
                    self.accept_rename(&change);
                }
                self.message = if change.new_name.is_empty() {
                    "JADX alias reset".into()
                } else {
                    format!("JADX symbol renamed to {}", change.new_name)
                };
                if let Some(warning) = change.warnings.first() {
                    self.message.push_str(&format!(" · {warning}"));
                }
            }
            Err(error) => self.message = error,
        }
    }
    pub(crate) fn accept_rename(&mut self, change: &Change) {
        self.definitions.remap(&change.paths);
        for buffer in &mut self.content.buffers {
            if let Some(new) = change.paths.get(&buffer.file) {
                buffer.file = new.clone();
            }
        }
        let current = self.content.opened.as_ref().map(|path| {
            let file = path.strip_prefix(&self.content.root).unwrap_or(path);
            self.content
                .root
                .join(change.paths.get(file).map(|p| p.as_path()).unwrap_or(file))
        });
        if let Some(active) = &mut self.content.last_active
            && let Some(new) = change.paths.get(active)
        {
            *active = new.clone();
        }
        match crate::editor_session::load(&self.content.root) {
            Ok(state) => self.content.session_fingerprint = state.fingerprint,
            Err(e) => self.content.session_error = Some(format!("Open-file state: {e:#}")),
        }
        if let Some(path) = current
            && let Err(e) = self.content.reload(path)
        {
            self.message = format!("Alias saved; preview refresh failed: {e:#}");
        }
        self.content.rebuild();
        self.search = None;
        self.last_hits.clear();
        self.content.anchor = None;
    }
}
pub(crate) fn draw(f: &mut ratatui::Frame, app: &mut App) {
    use ratatui::{
        layout::{Constraint, Layout, Rect},
        style::Style,
        widgets::{Clear, Paragraph},
    };
    let Some(dialog) = &app.rename.dialog else {
        return;
    };
    let width = 72.min(f.area().width.saturating_sub(4));
    let height = 6.min(f.area().height);
    let rect = Rect::new(
        (f.area().width - width) / 2,
        (f.area().height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let block = crate::ui::panel("Rename symbol · JADX", true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(inner);
    f.render_widget(
        Paragraph::new(format!(
            "{} · {}:{}",
            dialog.request.file.display(),
            dialog.request.line,
            dialog.request.column
        ))
        .style(Style::default().fg(crate::ui::TEXT)),
        rows[0],
    );
    crate::ui::search_input_row(f, rows[1], &dialog.input, "> ", true);
    f.render_widget(
        Paragraph::new("Enter rename · Esc cancel · Ctrl+U clear · empty name resets alias")
            .style(Style::default().fg(crate::ui::MUTED)),
        rows[2],
    );
    app.hits.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{annotations::Position, app::Screen};
    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(crate::store::Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        });
        app.current = Some(
            app.store
                .create("Rename", &app.store.default_root, &[])
                .unwrap(),
        );
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.focus = 1;
        app.content.root = temp.path().to_path_buf();
        let path = temp.path().join("sources/Main.java");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "class Main { int count; }\n").unwrap();
        app.content.preview(path).unwrap();
        app.content.cursor = Position {
            line: 0,
            column: 18,
        };
        (temp, app)
    }
    #[test]
    fn rename_dialog_preserves_logcat_shortcut_and_owns_input_until_cancelled() {
        let (_temp, mut app) = fixture();
        app.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        assert!(app.logcat.visible);
        app.logcat.focused = false;
        app.key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE));
        assert_eq!(app.rename.dialog.as_ref().unwrap().input.value, "count");
        let before = app.content.opened.clone();
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.paste("counter");
        assert_eq!(app.rename.dialog.as_ref().unwrap().input.value, "counter");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("Rename symbol · JADX"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.rename.dialog.is_none());
        assert_eq!(before, app.content.opened);
        assert_eq!(app.content.code[0], "class Main { int count; }");
    }
    #[test]
    fn a_class_file_move_refreshes_open_tabs_and_keeps_view_focus() {
        let (_temp, mut app) = fixture();
        app.content.pin_current().unwrap();
        let old = PathBuf::from("sources/Main.java");
        let new = PathBuf::from("sources/Readable.java");
        std::fs::rename(app.content.root.join(&old), app.content.root.join(&new)).unwrap();
        std::fs::write(app.content.root.join(&new), "class Readable { int count; }").unwrap();
        app.accept_rename(&Change {
            paths: std::collections::BTreeMap::from([(old, new.clone())]),
            ..Default::default()
        });
        assert_eq!(app.page, 1);
        assert_eq!(app.content.focus, 1);
        assert_eq!(app.content.opened, Some(app.content.root.join(&new)));
        assert_eq!(app.content.buffers[0].file, new);
        assert!(app.content.code[0].contains("Readable"));
    }
}
