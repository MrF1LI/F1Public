//! Nonblocking symbol links over the shared definition API.
use crate::{
    annotations::Position,
    api::Workspace,
    app::{App, Screen},
    definitions::{self, Definition},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, ModifierKeyCode, MouseButton, MouseEvent,
    MouseEventKind,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    root: PathBuf,
    file: PathBuf,
    hash: String,
    start: Position,
    end: Position,
}
#[derive(Clone)]
struct Location {
    file: PathBuf,
    cursor: Position,
    scroll: usize,
    column: usize,
}
struct Job {
    key: Key,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    result: mpsc::Receiver<Result<Definition, String>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[derive(Default)]
pub struct State {
    left: bool,
    right: bool,
    latched: bool,
    root: PathBuf,
    desired: Option<Key>,
    changed: Option<Instant>,
    ready: Option<(Key, Result<Definition, String>)>,
    job: Option<Job>,
    cache: VecDeque<(Key, Result<Definition, String>)>,
    jump: Option<Key>,
    back: Vec<Location>,
    forward: Vec<Location>,
}
impl State {
    pub fn active(&self) -> bool {
        self.left || self.right || self.latched
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn clear_link(&mut self) {
        self.left = false;
        self.right = false;
        self.latched = false;
        self.jump = None;
        self.desired = None;
        self.ready = None;
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.cache.retain(|(_, value)| value.is_ok());
    }
    pub fn remap(&mut self, paths: &std::collections::BTreeMap<PathBuf, PathBuf>) {
        self.cache.clear();
        self.ready = None;
        self.desired = None;
        self.jump = None;
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        for loc in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if let Some(new) = paths.get(&loc.file) {
                loc.file = new.clone();
            }
        }
    }
}
impl App {
    pub(crate) fn definition_context(&self) -> bool {
        self.screen == Screen::Workspace
            && !self.poc.capturing()
            && self.code_menu.is_none()
            && self.page == 1
            && self.content.focus == 1
            && self
                .content
                .opened
                .as_ref()
                .is_some_and(|p| p.extension().is_some_and(|e| e == "java"))
            && !self.modal_search()
            && self.browser.is_none()
            && self.item_menu.is_none()
            && self.menu.is_none()
            && self.project_menu.is_none()
            && !self.permission_popup
            && self.annotation_draft.is_none()
            && self.content.annotation_popup.is_none()
            && !self.workflow.active()
            && self.rename.dialog.is_none()
            && self.deobfuscation.dialog.is_none()
            && !(self.ai.visible && self.ai.focused)
            && !(self.logcat.visible && self.logcat.focused)
    }
    fn definition_key_at_cursor(&self) -> Option<Key> {
        if !self.definition_context() {
            return None;
        }
        let p = self.content.cursor;
        let line = self.content.code.get(p.line)?;
        let chars: Vec<_> = line.chars().collect();
        let identifier = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        if !chars.get(p.column).is_some_and(|c| identifier(*c)) {
            return None;
        }
        let mut start = p.column;
        let mut end = start;
        while start > 0 && identifier(chars[start - 1]) {
            start -= 1;
        }
        while end < chars.len() && identifier(chars[end]) {
            end += 1;
        }
        Some(Key {
            root: self.content.root.clone(),
            file: self
                .content
                .opened
                .as_ref()?
                .strip_prefix(&self.content.root)
                .ok()?
                .to_path_buf(),
            hash: crate::annotations::source_hash(&self.content.code),
            start: Position {
                line: p.line,
                column: start,
            },
            end: Position {
                line: p.line,
                column: end,
            },
        })
    }
    fn sync_definition_root(&mut self) {
        if self.definitions.root != self.content.root {
            self.definitions.clear_link();
            self.definitions.cache.clear();
            self.definitions.back.clear();
            self.definitions.forward.clear();
            self.definitions.root = self.content.root.clone();
        }
    }
    /// Modifier/release events are handled before text inputs; other shortcuts keep their behavior.
    pub(crate) fn definition_key(&mut self, key: KeyEvent) -> bool {
        self.sync_definition_root();
        if let KeyCode::Modifier(modifier) = key.code {
            let pressed = key.kind != KeyEventKind::Release && self.definition_context();
            match modifier {
                ModifierKeyCode::LeftControl => self.definitions.left = pressed,
                ModifierKeyCode::RightControl => self.definitions.right = pressed,
                _ => return true,
            }
            return true;
        }
        if key.kind == KeyEventKind::Release {
            return true;
        }
        if !self.definition_context() {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
        {
            self.definition_history(key.code == KeyCode::Left);
            return true;
        }
        if key.code == KeyCode::Char('g') && key.modifiers.contains(KeyModifiers::CONTROL) {
            let on = !self.definitions.latched;
            self.definitions.clear_link();
            self.definitions.latched = on;
            return true;
        }
        if key.code == KeyCode::Esc
            && (self.definitions.active() || self.definitions.jump.is_some())
        {
            self.definitions.clear_link();
            return true;
        }
        if key.code == KeyCode::Enter
            && (self.definitions.active() || key.modifiers.contains(KeyModifiers::CONTROL))
        {
            if key.kind == KeyEventKind::Repeat {
                return true;
            }
            self.definitions.latched = true;
            if self.definition_key_at_cursor().is_none() {
                self.message = "Place the cursor on a Java identifier".into();
                return true;
            }
            self.definitions.jump = self.definition_key_at_cursor();
            self.poll_definitions();
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && !matches!(
                key.code,
                KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Home
                    | KeyCode::End
            )
        {
            self.definitions.clear_link();
        }
        false
    }
    pub(crate) fn definition_mouse(&mut self, event: MouseEvent) -> bool {
        if event.kind != MouseEventKind::Down(MouseButton::Left)
            || !event.modifiers.contains(KeyModifiers::CONTROL)
            || self.screen != Screen::Workspace
            || self.page != 1
            || !self.code_area.contains((event.column, event.row).into())
        {
            return false;
        }
        if self.modal_search()
            || self.item_menu.is_some()
            || self.menu.is_some()
            || self.browser.is_some()
            || self.project_menu.is_some()
            || self.annotation_draft.is_some()
            || self.content.annotation_popup.is_some()
        {
            return false;
        }
        if event.column < self.code_area.x + 8 {
            return false;
        }
        let line = self.content.scroll + (event.row - self.code_area.y) as usize;
        let Some(text) = self.content.code.get(line) else {
            return false;
        };
        let cell = self.content.column + (event.column - self.code_area.x - 8) as usize;
        let pos = Position {
            line,
            column: crate::annotations::character_at_cell(text, cell),
        };
        self.sync_definition_root();
        self.ai.focused = false;
        self.content.focus = 1;
        self.logcat.focused = false;
        self.content.anchor = None;
        self.content.set_cursor(pos);
        self.code_drag = false;
        self.definitions.latched = true;
        self.definitions.jump = self.definition_key_at_cursor();
        self.poll_definitions();
        true
    }
    pub(crate) fn poll_definitions(&mut self) {
        if self.definitions.root != self.content.root {
            self.sync_definition_root();
        }
        let eligible = self.definition_context();
        let key = if eligible && (self.definitions.active() || self.definitions.jump.is_some()) {
            self.definition_key_at_cursor()
        } else {
            None
        };
        if !eligible {
            self.definitions.clear_link();
        }
        if key != self.definitions.desired {
            self.definitions.desired = key.clone();
            self.definitions.ready = None;
            self.definitions.changed = Some(Instant::now());
            if let Some(job) = &self.definitions.job {
                job.cancel.store(true, Ordering::Relaxed);
            }
            // A pending Enter belongs to its original cursor only.
            if self
                .definitions
                .jump
                .as_ref()
                .is_some_and(|pending| Some(pending) != key.as_ref())
            {
                self.definitions.jump = None;
            }
        }
        let completed = self
            .definitions
            .job
            .as_ref()
            .and_then(|job| match job.result.try_recv() {
                Ok(result) => Some((job.key.clone(), job.cancel.load(Ordering::Relaxed), result)),
                Err(mpsc::TryRecvError::Disconnected) => Some((
                    job.key.clone(),
                    job.cancel.load(Ordering::Relaxed),
                    Err("Definition worker stopped".into()),
                )),
                Err(_) => None,
            });
        if let Some((finished, cancelled, result)) = completed {
            self.definitions.job = None;
            if !cancelled && Some(&finished) == key.as_ref() {
                self.definitions
                    .cache
                    .push_back((finished.clone(), result.clone()));
                while self.definitions.cache.len() > 32 {
                    self.definitions.cache.pop_front();
                }
                self.definitions.ready = Some((finished, result));
            }
        }
        let Some(key) = key else {
            return;
        };
        if self.definitions.ready.is_none() {
            if let Some(cached) = self.definitions.cache.iter().rev().find(|(k, _)| k == &key) {
                self.definitions.ready = Some(cached.clone());
            } else if self.definitions.job.is_none()
                && (self.definitions.jump.is_some()
                    || self
                        .definitions
                        .changed
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(120)))
                && let Err(e) = self.start_definition_lookup(key.clone())
            {
                self.definitions.ready = Some((key, Err(format!("{e:#}"))));
            }
        }
        if self.definitions.jump.is_some()
            && let Some((origin, result)) = self.definitions.ready.clone()
        {
            self.definitions.jump = None;
            match result {
                Ok(target) => {
                    if let Err(e) = self.open_definition(&origin, &target) {
                        self.message = format!("{e:#}");
                        self.definitions.cache.clear();
                    }
                }
                Err(e) => self.message = e,
            }
            self.definitions.clear_link();
        }
    }
    fn start_definition_lookup(&mut self, key: Key) -> Result<()> {
        let project = self.current.as_ref().context("No project selected")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("No APK selected")?;
        let ws = Workspace::with_store(self.store.clone());
        let app = ws.application(project, Some(&apk.package))?;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, result) = mpsc::channel();
        let request = definitions::Request {
            file: key.file.clone(),
            line: key.start.line + 1,
            column: key.start.column + 1,
            source_hash: key.hash.clone(),
        };
        let worker = thread::spawn(move || {
            let _ = tx.send(
                ws.with_cancel(stop)
                    .definition(&app, &request)
                    .map_err(|e| format!("{e:#}")),
            );
        });
        self.definitions.job = Some(Job {
            key,
            cancel,
            worker: Some(worker),
            result,
        });
        Ok(())
    }
    fn location(&self) -> Option<Location> {
        Some(Location {
            file: self
                .content
                .opened
                .as_ref()?
                .strip_prefix(&self.content.root)
                .ok()?
                .into(),
            cursor: self.content.cursor,
            scroll: self.content.scroll,
            column: self.content.column,
        })
    }
    fn reveal_location(&mut self, loc: Location) -> Result<()> {
        let canonical = crate::source::path(&self.content.root, &loc.file)?;
        let path = self.content.root.join(&loc.file);
        self.content.pin_current()?;
        self.content.open(path.clone())?;
        self.content.set_cursor(loc.cursor);
        self.content.scroll = loc.scroll;
        self.content.column = loc.column;
        self.content.ensure_cursor_visible();
        self.content.focus = 1;
        let canonical_root = std::fs::canonicalize(&self.content.root)?;
        let mut parent = canonical.parent();
        while let Some(p) = parent {
            if !p.starts_with(&canonical_root) {
                break;
            }
            self.content.expanded.insert(p.to_path_buf());
            parent = p.parent();
        }
        self.content.rebuild();
        if let Some(index) = self
            .content
            .nodes
            .iter()
            .position(|(p, _)| p == &canonical || p == &path)
        {
            self.content.selected = index;
        }
        self.content.save_session()
    }
    fn open_definition(&mut self, origin: &Key, target: &Definition) -> Result<()> {
        ensure!(
            crate::source::read(&origin.root, &origin.file)?.source_hash() == origin.hash,
            "Source changed; reload it before following this definition"
        );
        ensure!(
            crate::source::read(&origin.root, &target.file)?.source_hash() == target.source_hash,
            "Definition changed; activate the link again to refresh it"
        );
        let previous = self.location().context("No source location")?;
        let loc = Location {
            file: target.file.clone(),
            cursor: Position {
                line: target.line - 1,
                column: target.column - 1,
            },
            scroll: (target.line - 1).saturating_sub(self.content.viewport_height / 3),
            column: 0,
        };
        self.reveal_location(loc)?;
        self.definitions.back.push(previous);
        if self.definitions.back.len() > 100 {
            self.definitions.back.remove(0);
        }
        self.definitions.forward.clear();
        self.message = format!(
            "{} · {}:{} · Alt+Left back",
            target.full_name,
            target.file.display(),
            target.line
        );
        Ok(())
    }
    fn definition_history(&mut self, back: bool) {
        let Some(previous) = self.location() else {
            return;
        };
        let target = if back {
            self.definitions.back.pop()
        } else {
            self.definitions.forward.pop()
        };
        let Some(target) = target else {
            return;
        };
        match self.reveal_location(target.clone()) {
            Ok(()) => {
                if back {
                    self.definitions.forward.push(previous);
                } else {
                    self.definitions.back.push(previous);
                }
            }
            Err(e) => {
                if back {
                    self.definitions.back.push(target);
                } else {
                    self.definitions.forward.push(target);
                }
                self.message = format!("{e:#}");
            }
        }
        self.definitions.clear_link();
    }
    pub(crate) fn definition_range(&self) -> Option<(Position, Position, bool)> {
        if !self.definition_context()
            || !(self.definitions.active() || self.definitions.jump.is_some())
        {
            return None;
        }
        let key = self.definition_key_at_cursor()?;
        let ready = self.definitions.ready.as_ref().filter(|(k, _)| k == &key);
        if ready.is_some_and(|(_, r)| r.is_err()) {
            return None;
        }
        Some((key.start, key.end, ready.is_some()))
    }
    pub(crate) fn definition_status(&self) -> Option<String> {
        if !self.definition_context()
            || !(self.definitions.active() || self.definitions.jump.is_some())
        {
            return None;
        }
        Some(if let Some((_, ready)) = &self.definitions.ready {
            match ready {
                Ok(d) => format!("Enter → {} · {}:{}", d.full_name, d.file.display(), d.line),
                Err(e) => e.clone(),
            }
        } else {
            "Resolving definition · Enter to follow · Esc cancel".into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(crate::store::Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        });
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.focus = 1;
        app.content.root = temp.path().to_path_buf();
        std::fs::create_dir(temp.path().join("sources")).unwrap();
        let path = temp.path().join("sources/Main.java");
        std::fs::write(&path, "class Main { String name = Helper.value; }\n").unwrap();
        std::fs::write(
            temp.path().join("sources/Helper.java"),
            "class Helper {\n    static String value;\n}\n",
        )
        .unwrap();
        app.content.preview(path).unwrap();
        app.content.cursor = Position {
            line: 0,
            column: 28,
        };
        app.sync_definition_root();
        (temp, app)
    }
    fn prime(app: &mut App) {
        let key = app.definition_key_at_cursor().unwrap();
        let target = Definition {
            file: "sources/Helper.java".into(),
            line: 2,
            column: 19,
            name: "value".into(),
            full_name: "Helper.value".into(),
            kind: "field".into(),
            origin: definitions::Position {
                line: 1,
                column: 28,
            },
            origin_end: definitions::Position {
                line: 1,
                column: 34,
            },
            target: serde_json::json!({}),
            source_hash: crate::source::read(
                &app.content.root,
                std::path::Path::new("sources/Helper.java"),
            )
            .unwrap()
            .source_hash(),
        };
        app.definitions.cache.push_back((key, Ok(target)));
    }
    #[test]
    fn modifier_hold_latch_and_release_do_not_steal_normal_enter() {
        let (_temp, mut app) = fixture();
        let ctrl = KeyCode::Modifier(ModifierKeyCode::LeftControl);
        app.key(KeyEvent::new(ctrl, KeyModifiers::CONTROL));
        assert!(app.definitions.active());
        assert!(app.definition_range().is_some());
        app.key(KeyEvent::new_with_kind(
            ctrl,
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ));
        assert!(!app.definitions.active());
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.item_menu.is_some());
        assert!(app.open_in_vim.is_none());
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL));
        assert!(app.definitions.latched);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.definitions.active());
        let cursor = app.content.cursor;
        app.key(KeyEvent::new_with_kind(
            KeyCode::Right,
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ));
        assert_eq!(cursor, app.content.cursor);
    }
    #[test]
    fn jump_pins_files_and_restores_history_and_rejects_stale_definitions() {
        let (_temp, mut app) = fixture();
        prime(&mut app);
        let original = app.content.cursor;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
        assert!(
            app.content
                .opened
                .as_ref()
                .unwrap()
                .ends_with("Helper.java")
        );
        assert_eq!(
            app.content.cursor,
            Position {
                line: 1,
                column: 18
            }
        );
        assert_eq!(app.content.buffers.len(), 2);
        assert!(
            app.content.nodes[app.content.selected]
                .0
                .ends_with("Helper.java")
        );
        app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
        assert!(app.content.opened.as_ref().unwrap().ends_with("Main.java"));
        assert_eq!(original, app.content.cursor);
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
        assert!(
            app.content
                .opened
                .as_ref()
                .unwrap()
                .ends_with("Helper.java")
        );
        app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
        prime(&mut app);
        std::fs::write(
            app.content.root.join("sources/Helper.java"),
            "class Changed {}\n",
        )
        .unwrap();
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
        assert!(app.content.opened.as_ref().unwrap().ends_with("Main.java"));
        assert!(app.message.contains("Definition changed"));
    }
    #[test]
    fn ctrl_click_uses_cells_and_cancelling_a_pending_jump_cannot_follow_new_cursor() {
        let (_temp, mut app) = fixture();
        let path = app.content.opened.clone().unwrap();
        std::fs::write(&path, "// 中 Helper.value\n").unwrap();
        app.content.reload(path).unwrap();
        app.content.cursor = Position { line: 0, column: 6 };
        let key = app.definition_key_at_cursor().unwrap();
        let (_sender, result) = mpsc::channel();
        app.definitions.job = Some(Job {
            key,
            cancel: Arc::new(AtomicBool::new(false)),
            worker: None,
            result,
        });
        app.code_area = ratatui::layout::Rect::new(10, 5, 80, 10);
        let event = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 25,
            row: 5,
            modifiers: KeyModifiers::CONTROL,
        };
        app.definition_mouse(event);
        assert_eq!(app.content.cursor.column, 6);
        assert!(app.definitions.jump.is_some());
        app.content.cursor.column = 13;
        app.poll_definitions();
        assert!(app.definitions.jump.is_none());
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.definitions.active());
    }
    #[test]
    fn token_overlay_preserves_annotation_background_and_unicode() {
        use ratatui::{
            style::{Color, Modifier, Style},
            text::{Line, Span},
        };
        let line = Line::from(vec![Span::styled(
            "中 Helper",
            Style::default().fg(Color::Red).bg(Color::Blue),
        )]);
        let marked = crate::highlight::range(
            &line,
            2,
            8,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::UNDERLINED),
        );
        assert_eq!(marked.to_string(), "中 Helper");
        assert_eq!(marked.spans[1].style.bg, Some(Color::Blue));
        assert_eq!(marked.spans[1].style.fg, Some(Color::Cyan));
        assert!(
            marked.spans[1]
                .style
                .add_modifier
                .contains(Modifier::UNDERLINED)
        );
    }
}
