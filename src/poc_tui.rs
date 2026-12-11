//! Notebook presentation. All persistent changes and execution use Workspace APIs.
use crate::{
    api::Workspace,
    app::{Action, App, Screen},
    input::Input,
    poc::{self, CellInput, Edit, Kind, Snapshot},
    ui::{ACCENT, BG, MUTED, SELECTED, TEXT, navigation_label, panel},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;
#[derive(Clone, Copy)]
pub enum Command {
    Tab(u64),
    Cell(usize),
    New,
    Add,
    Run,
    Stop,
    Edit,
    Output,
    CellOutput(usize),
    OutputMenu,
    CopyOutput,
    Delete,
    MoveUp,
    MoveDown,
    Confirm(bool),
    Complete(usize),
    AiEdit,
}
pub enum Popup {
    Output {
        value: String,
        anchor: (u16, u16),
    },
    Name {
        rename: bool,
        input: Input,
    },
    Types(usize),
    Settings {
        fields: [Input; 4],
        kind: Kind,
        spawn: bool,
        focus: usize,
    },
    Package(usize),
    Confirm {
        book: bool,
        yes: bool,
    },
}
struct Job {
    book: u64,
    cell: u64,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    events: mpsc::Receiver<poc::Event>,
    result: mpsc::Receiver<Result<poc::RunRecord, String>>,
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
    root: PathBuf,
    capture: Option<capture::Capture>,
    pub catalog: poc::Catalog,
    pub book: Option<Snapshot>,
    pub selected: usize,
    pub first: usize,
    pub editing: bool,
    pub completion: Option<crate::completion::Suggestions>,
    pub output_focus: bool,
    pub editor: Input,
    pub dirty: bool,
    pub popup: Option<Popup>,
    pub scroll: usize,
    horizontal: usize,
    pub output_scroll: usize,
    pub search: Option<Input>,
    pub query: String,
    cached: String,
    pub highlighted: Vec<Line<'static>>,
    markdown: HashMap<u64, crate::markdown::Cache>,
    pub code_area: Rect,
    undo: VecDeque<Input>,
    redo: VecDeque<Input>,
    changed: Option<Instant>,
    refresh: Option<Instant>,
    pub status: String,
    jobs: Vec<Job>,
    live: HashMap<(u64, u64), Vec<poc::Event>>,
    pub records: Vec<poc::RunRecord>,
}
impl State {
    pub(crate) fn capturing(&self) -> bool {
        self.capture.is_some()
    }
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
    pub fn shutdown(&mut self) {
        for job in &self.jobs {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.jobs.clear();
    }
    pub(crate) fn current_cell(&self) -> Option<&poc::Cell> {
        self.book.as_ref()?.notebook.cells.get(self.selected)
    }
    fn output_value(&self) -> String {
        let Some(book) = &self.book else {
            return String::new();
        };
        let Some(cell) = self.current_cell() else {
            return String::new();
        };
        let events = self
            .live
            .get(&(book.notebook.id, cell.id))
            .map(Vec::as_slice)
            .or_else(|| {
                self.records
                    .iter()
                    .rev()
                    .find(|r| r.cell_id == cell.id)
                    .map(|r| r.output.as_slice())
            })
            .unwrap_or_default();
        if cell.input.kind == Kind::Http {
            let response = poc::http_response_text(events);
            if !response.is_empty() {
                return response;
            }
        }
        let mut value = String::new();
        for event in events {
            if matches!(
                event.kind.as_str(),
                "status" | "finished" | "command" | "ready" | "stopped"
            ) {
                continue;
            }
            let stream = matches!(event.kind.as_str(), "stdout" | "stderr");
            if !stream && !value.is_empty() && !value.ends_with('\n') {
                value.push('\n');
            }
            value.push_str(&event.message);
            if !stream && !value.ends_with('\n') {
                value.push('\n');
            }
        }
        value
    }
    fn select_cell(&mut self, index: usize) {
        self.selected = index.min(
            self.book
                .as_ref()
                .map_or(0, |b| b.notebook.cells.len().saturating_sub(1)),
        );
        self.editor = Input::new(
            self.current_cell()
                .map(|c| c.input.source.clone())
                .unwrap_or_default(),
        );
        self.editor.cursor = 0;
        self.completion = None;
        self.editing = false;
        self.output_focus = false;
        self.dirty = false;
        self.scroll = 0;
        self.horizontal = 0;
        self.output_scroll = 0;
        self.undo.clear();
        self.redo.clear();
        self.cached.clear();
    }
    fn accept(&mut self, book: Snapshot) {
        self.book = Some(book);
        if self
            .current_cell()
            .is_none_or(|cell| !cell.input.kind.executable())
        {
            self.output_focus = false;
        }
    }
    pub fn hint(&self) -> &'static str {
        if matches!(self.popup, Some(Popup::Output { .. })) {
            "enter copy value  esc close"
        } else if self.popup.is_some() {
            "tab field  arrows choose  enter confirm  esc cancel"
        } else if self.search.is_some() {
            "type to find  enter finish  esc cancel"
        } else if self.completion.is_some() && self.editing {
            "↑/↓ suggestions  Enter/Tab accept  Esc dismiss  Ctrl+Space suggest  F5 run"
        } else if self.editing {
            "Ctrl+Space suggest  Esc command mode  Ctrl+S save  Ctrl+Z/Y undo/redo  F5 run  F6 stop"
        } else if self.output_focus {
            "enter output menu  tab code  ↑/↓ scroll"
        } else {
            "a add  e edit  i AI edit  d delete  J/K move  t settings  F5 run  F6 stop  tab output  n new PoC  / find"
        }
    }
}
impl App {
    fn poc_ws(&self) -> Workspace {
        Workspace::with_store(self.store.clone())
    }
    pub(crate) fn load_poc(&mut self) -> Result<()> {
        let project = self.current.clone().context("Select a project")?;
        if self.poc.root != project.path {
            self.poc.shutdown();
            self.poc = State {
                root: project.path.clone(),
                ..Default::default()
            };
        }
        let ws = self.poc_ws();
        let catalog = ws.pocs(&project)?;
        let id = catalog
            .active
            .or_else(|| catalog.notebooks.first().map(|b| b.id));
        self.poc.catalog = catalog;
        if let Some(id) = id {
            let selected = self
                .poc
                .book
                .as_ref()
                .filter(|b| b.notebook.id == id)
                .and_then(|_| self.poc.current_cell())
                .map(|c| c.id);
            let output_focus = self.poc.output_focus;
            let book = ws.poc(&project, id)?;
            let index = selected
                .and_then(|id| book.notebook.cells.iter().position(|c| c.id == id))
                .unwrap_or(0);
            self.poc.accept(book);
            self.poc.select_cell(index);
            self.poc.output_focus = output_focus
                && self
                    .poc
                    .current_cell()
                    .is_some_and(|c| c.input.kind.executable());
            self.poc.records = ws.poc_runs(&project, id)?;
        } else {
            self.poc.book = None;
            self.poc.select_cell(0);
            self.poc.records.clear();
        }
        Ok(())
    }
    pub(crate) fn save_poc(&mut self) -> Result<()> {
        if !self.poc.dirty {
            return Ok(());
        }
        let project = self.current.as_ref().context("No project")?;
        let book = self.poc.book.as_ref().context("No PoC")?;
        let cell = book
            .notebook
            .cells
            .get(self.poc.selected)
            .context("No cell")?;
        let mut input = cell.input.clone();
        input.source = self.poc.editor.value.clone();
        let updated = self.poc_ws().edit_poc(
            project,
            book.notebook.id,
            &book.revision,
            Edit::PutCell {
                id: Some(cell.id),
                cell: input,
                after: None,
            },
        )?;
        self.poc.accept(updated);
        self.poc.dirty = false;
        self.message.clear();
        self.poc.status = "Saved".into();
        self.poc.changed = None;
        Ok(())
    }
    fn edit_poc(&mut self, edit: Edit) -> Result<()> {
        self.save_poc()?;
        let project = self.current.as_ref().context("No project")?;
        let b = self.poc.book.as_ref().context("Create a PoC first")?;
        let next = self
            .poc_ws()
            .edit_poc(project, b.notebook.id, &b.revision, edit)?;
        self.poc.accept(next);
        self.poc.cached.clear();
        self.poc.catalog = self.poc_ws().pocs(project)?;
        Ok(())
    }
    pub(crate) fn poc_action(&mut self, command: Command) {
        self.message.clear();
        if !matches!(command, Command::Complete(_)) {
            self.poc.completion = None;
        }
        let result = (|| -> Result<()> {
            match command {
                Command::AiEdit => self.ai_edit_poc(),
                Command::Complete(index) => {
                    self.poc.accept_completion(index)?;
                }
                Command::Confirm(choice) => {
                    if let Some(Popup::Confirm { yes, .. }) = &mut self.poc.popup {
                        *yes = choice;
                        self.poc_popup_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))?;
                    }
                }
                Command::New => {
                    self.save_poc()?;
                    self.poc.popup = Some(Popup::Name {
                        rename: false,
                        input: Input::default(),
                    });
                }
                Command::Add => {
                    ensure!(self.poc.book.is_some(), "Create a PoC with n first");
                    self.save_poc()?;
                    self.poc.popup = Some(Popup::Types(0));
                }
                Command::Edit => {
                    ensure!(self.poc.current_cell().is_some(), "Add a cell first");
                    self.poc.editing = true;
                    self.poc.output_focus = false;
                }
                Command::Output => {
                    if self
                        .poc
                        .current_cell()
                        .is_some_and(|c| c.input.kind.executable())
                    {
                        self.poc.output_focus = !self.poc.output_focus;
                    }
                }
                Command::CellOutput(index) => {
                    if !self
                        .poc
                        .book
                        .as_ref()
                        .and_then(|b| b.notebook.cells.get(index))
                        .is_some_and(|c| c.input.kind.executable())
                    {
                        return Ok(());
                    }
                    self.save_poc()?;
                    if index != self.poc.selected {
                        self.poc.select_cell(index);
                    }
                    self.poc.editing = false;
                    self.poc.output_focus = true;
                }
                Command::OutputMenu => {
                    if self.poc.output_focus {
                        let anchor = self.hits.iter().find_map(|(rect, action)| {
                            matches!(action, Action::Poc(Command::CellOutput(index)) if *index == self.poc.selected)
                                .then_some((rect.x.saturating_add(1), rect.y.saturating_add(1)))
                        }).unwrap_or((self.poc.code_area.x, self.poc.code_area.bottom()));
                        self.poc.popup = Some(Popup::Output {
                            value: self.poc.output_value(),
                            anchor,
                        });
                    }
                }
                Command::CopyOutput => {
                    if matches!(self.poc.popup, Some(Popup::Output { .. })) {
                        self.poc_popup_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))?;
                    }
                }
                Command::Delete => {
                    self.save_poc()?;
                    if self.poc.current_cell().is_some() {
                        self.poc.popup = Some(Popup::Confirm {
                            book: false,
                            yes: false,
                        });
                    }
                }
                Command::MoveUp | Command::MoveDown => {
                    if let Some(cell) = self.poc.current_cell() {
                        let len = self.poc.book.as_ref().unwrap().notebook.cells.len();
                        let index = if matches!(command, Command::MoveDown) {
                            (self.poc.selected + 1).min(len - 1)
                        } else {
                            self.poc.selected.saturating_sub(1)
                        };
                        if index != self.poc.selected {
                            self.edit_poc(Edit::MoveCell { id: cell.id, index })?;
                            self.poc.select_cell(index);
                        }
                    }
                }
                Command::Cell(index) => {
                    self.save_poc()?;
                    self.poc.select_cell(index);
                    if self.poc.selected < self.poc.first {
                        self.poc.first = self.poc.selected;
                    }
                }
                Command::Tab(id) => {
                    self.save_poc()?;
                    let project = self.current.as_ref().context("No project")?;
                    self.poc_ws().select_poc(project, id)?;
                    self.load_poc()?;
                }
                Command::Stop => {
                    if let (Some(b), Some(c)) = (&self.poc.book, self.poc.current_cell()) {
                        for job in &self.poc.jobs {
                            if job.book == b.notebook.id && job.cell == c.id {
                                job.cancel.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
                Command::Run => {
                    self.save_poc()?;
                    if self
                        .poc
                        .current_cell()
                        .is_some_and(|c| !c.input.kind.executable())
                    {
                        return Ok(());
                    }
                    ensure!(
                        self.poc.jobs.len() < 4,
                        "At most four PoC cells can run concurrently"
                    );
                    let b = self.poc.book.as_ref().context("No PoC")?;
                    let c = self.poc.current_cell().context("Add a cell first")?.clone();
                    let id = b.notebook.id;
                    ensure!(
                        !self.poc.jobs.iter().any(|j| j.book == id && j.cell == c.id),
                        "This cell is already running"
                    );
                    let project = self.current.clone().context("No project")?;
                    let serial = self.device_override.clone();
                    let hash = poc::cell_hash(&c);
                    let cancel = Arc::new(AtomicBool::new(false));
                    let ws = self.poc_ws().with_cancel(cancel.clone());
                    let (tx, events) = mpsc::sync_channel(512);
                    let (done, result) = mpsc::channel();
                    self.poc.live.insert((id, c.id), vec![]);
                    let worker = thread::spawn(move || {
                        let result = (|| {
                            let plan =
                                ws.prepare_poc_run(&project, id, c.id, &hash, serial.as_deref())?;
                            ws.execute_poc(plan, |event| {
                                let _ = tx.try_send(event);
                            })
                        })();
                        let _ = done.send(result.map_err(|e: anyhow::Error| format!("{e:#}")));
                    });
                    self.poc.jobs.push(Job {
                        book: id,
                        cell: c.id,
                        cancel,
                        worker: Some(worker),
                        events,
                        result,
                    });
                    self.poc.output_scroll = 0;
                    self.poc.status = format!("Running cell {}", c.id);
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.message = format!("{e:#}");
            self.poc.status = self.message.clone();
        }
    }
    pub(crate) fn poll_poc(&mut self) {
        let mut done = vec![];
        for (index, job) in self.poc.jobs.iter().enumerate() {
            let lines = self.poc.live.entry((job.book, job.cell)).or_default();
            for event in job.events.try_iter().take(512) {
                if lines.len() < 2000 {
                    lines.push(event);
                }
            }
            match job.result.try_recv() {
                Ok(result) => done.push((index, result)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    done.push((index, Err("PoC worker stopped".into())))
                }
                Err(_) => {}
            }
        }
        for (index, result) in done.into_iter().rev() {
            let job = self.poc.jobs.remove(index);
            match result {
                Ok(record) => {
                    self.poc.status = format!("Cell {}: {:?}", record.cell_id, record.status);
                    self.poc.live.remove(&(job.book, job.cell));
                    if self
                        .poc
                        .book
                        .as_ref()
                        .is_some_and(|b| b.notebook.id == record.notebook_id)
                    {
                        self.poc.records.push(record);
                    }
                }
                Err(e) => {
                    self.poc.status = e.clone();
                    self.message = e;
                }
            }
        }
        if self.poc.dirty
            && self
                .poc
                .changed
                .is_some_and(|at| at.elapsed() >= Duration::from_millis(600))
            && let Err(e) = self.save_poc()
        {
            self.poc.changed = None;
            self.poc.status = format!("Not saved: {e:#} · copy your draft before reloading");
        }
        if self.screen == Screen::Workspace
            && self.page == crate::app::POC
            && self.poc.popup.is_none()
            && !self.poc.dirty
            && self
                .poc
                .refresh
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            self.poc.refresh = Some(Instant::now());
            let result = (|| -> Result<()> {
                let project = self.current.as_ref().context("No project")?;
                let ws = self.poc_ws();
                let catalog = ws.pocs(project)?;
                let previous = self
                    .poc
                    .book
                    .as_ref()
                    .map(|b| (b.notebook.id, b.revision.clone()));
                self.poc.catalog = catalog;
                if let Some((id, revision)) = previous {
                    if self.poc.catalog.notebooks.iter().any(|b| b.id == id) {
                        let book = ws.poc(project, id)?;
                        if book.revision != revision {
                            let selected = self.poc.current_cell().map(|c| c.id);
                            let index = book
                                .notebook
                                .cells
                                .iter()
                                .position(|c| Some(c.id) == selected)
                                .unwrap_or(0);
                            self.poc.accept(book);
                            self.poc.select_cell(index);
                        }
                        self.poc.records = ws.poc_runs(project, id)?;
                    } else {
                        self.load_poc()?;
                    }
                } else if !self.poc.catalog.notebooks.is_empty() {
                    self.load_poc()?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                self.poc.status = format!("{e:#}");
            }
        }
    }
    pub(crate) fn poc_paste(&mut self, text: &str) -> bool {
        if self.screen != Screen::Workspace || self.page != crate::app::POC || self.search.is_some()
        {
            return false;
        }
        self.poc.completion = None;
        if let Some(search) = &mut self.poc.search {
            search.insert(text);
            self.poc.query = search.value.clone();
            return true;
        }
        match &mut self.poc.popup {
            Some(Popup::Name { input, .. }) => input.insert(text),
            Some(Popup::Settings { fields, focus, .. }) if *focus < 4 => {
                fields[*focus].insert(text)
            }
            None if self.poc.editing => {
                if self.poc.editor.value.len() + text.len() <= 256 * 1024 {
                    self.poc.undo.push_back(self.poc.editor.clone());
                    while self.poc.undo.len() > 40 {
                        self.poc.undo.pop_front();
                    }
                    self.poc.redo.clear();
                    self.poc.editor.insert_multiline(text);
                    self.poc.dirty = true;
                    self.poc.changed = Some(Instant::now());
                }
            }
            _ => (),
        }
        true
    }
    pub(crate) fn poc_key(&mut self, key: KeyEvent) -> bool {
        if self.screen != Screen::Workspace
            || self.page != crate::app::POC
            || self.search.is_some()
            || self.menu.is_some()
            || self.project_menu.is_some()
            || self.item_menu.is_some()
            || self.browser.is_some()
        {
            return false;
        }
        let result = self.poc_handle_key(key);

        match result {
            Ok(handled) => handled,
            Err(e) => {
                self.message = format!("{e:#}");
                self.poc.status = self.message.clone();
                true
            }
        }
    }
    fn poc_handle_key(&mut self, key: KeyEvent) -> Result<bool> {
        if self.poc.popup.is_some() {
            self.poc_popup_key(key)?;
            return Ok(true);
        }
        if let Some(input) = &mut self.poc.search {
            match key.code {
                KeyCode::Esc => {
                    self.poc.search = None;
                    self.poc.query.clear();
                }
                KeyCode::Enter => self.poc.search = None,
                _ => {
                    input.key(key.code);
                    self.poc.query = input.value.clone();
                }
            }
            return Ok(true);
        }
        if key.code == KeyCode::F(5)
            || (key.code == KeyCode::Enter
                && key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::SHIFT))
        {
            self.poc_action(Command::Run);
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.poc_action(Command::Cell(self.poc.selected + 1));
            }
            return Ok(true);
        }
        if key.code == KeyCode::F(6) {
            self.poc_action(Command::Stop);
            return Ok(true);
        }
        if self.poc.editing {
            if self.poc.completion_key(key)? {
                return Ok(true);
            }
            if key.code == KeyCode::Esc {
                self.save_poc()?;
                self.poc.editing = false;
            } else if key.modifiers.contains(KeyModifiers::CONTROL) {
                match key.code {
                    KeyCode::Char('s') => self.save_poc()?,
                    KeyCode::Char('z' | 'y') => {
                        let next = if key.code == KeyCode::Char('z') {
                            self.poc.undo.pop_back()
                        } else {
                            self.poc.redo.pop_back()
                        };
                        if let Some(next) = next {
                            let old = std::mem::replace(&mut self.poc.editor, next);
                            if key.code == KeyCode::Char('z') {
                                self.poc.redo.push_back(old);
                            } else {
                                self.poc.undo.push_back(old);
                            }
                            self.poc.dirty = true;
                            self.poc.changed = Some(Instant::now());
                        }
                    }
                    _ => (),
                }
            } else {
                let old = self.poc.editor.clone();
                let syntax = self.poc.syntax();
                if let Some(syntax) = syntax
                    && let Some(change) = crate::code_edit::paired_edit(
                        &self.poc.editor.value,
                        self.poc.editor.cursor,
                        key.code,
                        syntax,
                    )
                {
                    ensure!(
                        self.poc.editor.value.len() - change.range.len() + change.text.len()
                            <= 256 * 1024,
                        "Cell exceeds 256 KiB"
                    );
                    change.apply(&mut self.poc.editor.value, &mut self.poc.editor.cursor);
                } else {
                    self.poc.editor.key_multiline(key.code);
                }
                if old.value != self.poc.editor.value {
                    ensure!(
                        self.poc.editor.value.len() <= 256 * 1024,
                        "Cell exceeds 256 KiB"
                    );
                    self.poc.undo.push_back(old);
                    while self.poc.undo.len() > 40 {
                        self.poc.undo.pop_front();
                    }
                    self.poc.redo.clear();
                    self.poc.dirty = true;
                    self.poc.changed = Some(Instant::now());
                }
                if matches!(
                    key.code,
                    KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
                ) {
                    self.poc.refresh_completion(false);
                }
            }
            return Ok(true);
        }
        if let KeyCode::Char(c) = key.code {
            let index = "!@#$%^&*(".chars().position(|x| x == c).or_else(|| {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    c.to_digit(10).filter(|n| *n > 0).map(|n| n as usize - 1)
                } else {
                    None
                }
            });
            if let Some(index) = index {
                if let Some(book) = self.poc.catalog.notebooks.get(index) {
                    self.poc_action(Command::Tab(book.id));
                }
                return Ok(true);
            }
        }
        match key.code {
            KeyCode::Char('i') => self.poc_action(Command::AiEdit),
            KeyCode::Char('n') => self.poc_action(Command::New),
            KeyCode::Char('a') => self.poc_action(Command::Add),
            KeyCode::Enter if self.poc.output_focus => self.poc_action(Command::OutputMenu),
            KeyCode::Char('e') | KeyCode::Enter => self.poc_action(Command::Edit),
            KeyCode::Char('r') => {
                if let Some(b) = &self.poc.book {
                    self.poc.popup = Some(Popup::Name {
                        rename: true,
                        input: Input::new(b.notebook.name.clone()),
                    });
                }
            }
            KeyCode::Char('P') => self.poc.popup = Some(Popup::Package(0)),
            KeyCode::Char('t') => {
                if let Some(c) = self.poc.current_cell() {
                    self.poc.popup = Some(Popup::Settings {
                        fields: [
                            Input::new(c.input.title.clone()),
                            Input::new(c.input.language.clone()),
                            Input::new(c.input.timeout_seconds.to_string()),
                            Input::new(c.input.wait_seconds.to_string()),
                        ],
                        kind: c.input.kind,
                        spawn: c.input.spawn,
                        focus: 0,
                    });
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => self.poc_action(Command::Delete),
            KeyCode::Char('x') => {
                self.save_poc()?;
                if self.poc.book.is_some() {
                    self.poc.popup = Some(Popup::Confirm {
                        book: true,
                        yes: false,
                    });
                }
            }
            KeyCode::Char('j' | 'J') => self.poc_action(Command::MoveDown),
            KeyCode::Char('k' | 'K') => self.poc_action(Command::MoveUp),
            KeyCode::Down if !self.poc.output_focus => {
                self.poc_action(Command::Cell(self.poc.selected + 1))
            }
            KeyCode::Up if !self.poc.output_focus => {
                self.poc_action(Command::Cell(self.poc.selected.saturating_sub(1)))
            }
            KeyCode::Tab | KeyCode::BackTab => self.poc_action(Command::Output),
            KeyCode::PageDown | KeyCode::Down => {
                if self.poc.output_focus {
                    self.poc.output_scroll += 1;
                } else {
                    self.poc.scroll += 5;
                }
            }
            KeyCode::PageUp | KeyCode::Up => {
                if self.poc.output_focus {
                    self.poc.output_scroll = self.poc.output_scroll.saturating_sub(1);
                } else {
                    self.poc.scroll = self.poc.scroll.saturating_sub(5);
                }
            }
            KeyCode::Char('[' | ']') => {
                let list = &self.poc.catalog.notebooks;
                if !list.is_empty() {
                    let at = list
                        .iter()
                        .position(|b| Some(b.id) == self.poc.book.as_ref().map(|b| b.notebook.id))
                        .unwrap_or(0);
                    let next =
                        (at + if key.code == KeyCode::Char(']') {
                            1
                        } else {
                            list.len() - 1
                        }) % list.len();
                    self.poc_action(Command::Tab(list[next].id));
                }
            }
            KeyCode::Char('/') => self.poc.search = Some(Input::new(self.poc.query.clone())),
            KeyCode::Char('E') => {
                self.save_poc()?;
                let p = self.current.as_ref().context("No project")?;
                let id = self.poc.book.as_ref().context("No PoC")?.notebook.id;
                self.message = format!("Exported {}", self.poc_ws().export_poc(p, id)?.display());
            }
            KeyCode::Esc => (),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl App {
    pub(crate) fn send_to_poc(&mut self, input: CellInput) {
        capture::start(self, input);
    }
    pub(crate) fn poc_mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};
        if self.page != crate::app::POC
            || self.screen != Screen::Workspace
            || self.search.is_some()
            || self.menu.is_some()
            || self.project_menu.is_some()
        {
            return false;
        }
        if self.poc.popup.is_some() {
            if event.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some((_, Action::Poc(command @ (Command::Confirm(_) | Command::CopyOutput)))) =
                    self.hits
                        .iter()
                        .rev()
                        .find(|(rect, _)| rect.contains((event.column, event.row).into()))
            {
                self.poc_action(*command);
            } else if event.kind == MouseEventKind::Down(MouseButton::Left)
                && matches!(self.poc.popup, Some(Popup::Output { .. }))
            {
                self.poc.popup = None;
            }
            return true;
        }
        if self.poc.completion.is_some()
            && event.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((_, Action::Poc(command @ Command::Complete(_)))) = self
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains((event.column, event.row).into()))
        {
            self.poc_action(*command);
            return true;
        }
        if self.poc.editing
            && self
                .poc
                .code_area
                .contains((event.column, event.row).into())
            && event.kind == MouseEventKind::Down(MouseButton::Left)
        {
            let line = self.poc.scroll + (event.row - self.poc.code_area.y) as usize;
            let text = self.poc.editor.value.lines().nth(line).unwrap_or_default();
            let cell = self.poc.horizontal
                + event.column.saturating_sub(self.poc.code_area.x + 6) as usize;
            let mut width = 0;
            let column = text
                .chars()
                .position(|c| {
                    width += if c == '\t' {
                        4
                    } else {
                        unicode_width::UnicodeWidthChar::width(c).unwrap_or(0)
                    };
                    width > cell
                })
                .unwrap_or_else(|| text.chars().count());
            let offset = self
                .poc
                .editor
                .value
                .split_inclusive('\n')
                .take(line)
                .map(str::len)
                .sum::<usize>();
            let byte = text
                .char_indices()
                .nth(column)
                .map_or(text.len(), |(i, _)| i);
            self.poc.editor.cursor = (offset + byte).min(self.poc.editor.value.len());
            return true;
        }
        match event.kind {
            MouseEventKind::ScrollDown => {
                if self.poc.output_focus {
                    self.poc.output_scroll += 2;
                } else {
                    self.poc_action(Command::Cell(self.poc.selected + 1));
                }
                true
            }
            MouseEventKind::ScrollUp => {
                if self.poc.output_focus {
                    self.poc.output_scroll = self.poc.output_scroll.saturating_sub(2);
                } else {
                    self.poc_action(Command::Cell(self.poc.selected.saturating_sub(1)));
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let project = store
            .create("Notebook UI", &store.default_root, &[])
            .unwrap();
        let mut app = App::new(store);
        app.open_project(project);
        app.act(Action::Page(crate::app::POC));
        (temp, app)
    }
    fn key(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    #[test]
    fn named_tabs_editor_literal_input_autosave_reorder_and_cancelled_removal() {
        let (_temp, mut app) = fixture();
        key(&mut app, KeyCode::Char('n'));
        app.paste("First vulnerability");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            app.poc.book.as_ref().unwrap().notebook.name,
            "First vulnerability"
        );
        key(&mut app, KeyCode::Char('a'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert!(app.poc.editing);
        app.paste("print('qpm123/? λ')\n");
        key(&mut app, KeyCode::Esc);
        assert!(!app.quit);
        assert!(app.search.is_none());
        assert_eq!(app.page, crate::app::POC);
        let book = app.poc.book.as_ref().unwrap();
        assert_eq!(book.notebook.cells[0].input.kind, Kind::Python);
        assert!(book.notebook.cells[0].input.source.contains("qpm123/? λ"));
        key(&mut app, KeyCode::Char('a'));
        key(&mut app, KeyCode::Enter);
        app.paste("Explanation");
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('K'));
        assert_eq!(
            app.poc.book.as_ref().unwrap().notebook.cells[0].input.kind,
            Kind::Markdown
        );
        key(&mut app, KeyCode::Char('d'));
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.poc.book.as_ref().unwrap().notebook.cells.len(), 2);
        key(&mut app, KeyCode::Char('n'));
        app.paste("Second vulnerability");
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Char('!'));
        assert_eq!(
            app.poc.book.as_ref().unwrap().notebook.name,
            "First vulnerability"
        );
        key(&mut app, KeyCode::Char('E'));
        assert!(app.message.contains("Exported"));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(130, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            text.contains("[PoC]")
                && text.contains("First vulnerability")
                && text.contains("Second vulnerability")
        );
        app.save_editor().unwrap();
        let p = app.current.clone().unwrap();
        let mut restored = App::new(app.store.clone());
        restored.open_project(p);
        assert_eq!(restored.page, crate::app::POC);
        assert_eq!(restored.poc.book.as_ref().unwrap().notebook.cells.len(), 2);
    }
    #[test]
    fn add_evidence_destination_creates_a_notebook_and_keeps_code_nonexecutable() {
        let (_temp, mut app) = fixture();
        app.send_to_poc(CellInput::new("KLOW", Kind::Snippet, "void KLOW() {}"));
        key(&mut app, KeyCode::Enter);
        app.paste("CTF steps");
        key(&mut app, KeyCode::Enter);
        let c = &app.poc.book.as_ref().unwrap().notebook.cells[0];
        assert_eq!(c.input.kind, Kind::Snippet);
        assert_eq!(c.input.source, "void KLOW() {}");
        assert_eq!(app.page, crate::app::POC);
        let cell = c.id;
        let book = app.poc.book.as_ref().unwrap().notebook.id;
        app.poc.live.insert(
            (book, cell),
            vec![poc::Event {
                kind: "status".into(),
                message: "Legacy evidence output".into(),
            }],
        );
        app.poc_action(Command::Run);
        assert!(!app.poc.busy());
        app.poc_action(Command::Output);
        assert!(!app.poc.output_focus);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 28)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(!text.contains("Legacy evidence output"));
        assert!(
            !app.hits
                .iter()
                .any(|(_, action)| matches!(action, Action::Poc(Command::CellOutput(_))))
        );
    }
}

mod assistance;
mod capture;
pub(crate) use capture::draw as draw_capture;
mod popups;
mod render;
pub(crate) use render::draw;

#[cfg(test)]
mod cell_tests;
