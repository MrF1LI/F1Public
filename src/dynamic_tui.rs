//! Dynamic presentation and input state. Device operations live in `dynamic`.
use crate::ui::{ACCENT, BG, MUTED, SELECTED, TEXT, navigation_label, panel};
use crate::{
    app::{Action, App},
    dynamic::{
        self, Config,
        session::{Event, Run},
    },
    input::Input,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool, mpsc},
};
use unicode_width::UnicodeWidthStr;
mod catalog;
mod components;
mod execution_menu;
mod popups;
mod selection;
#[derive(Clone, Copy)]
pub enum Command {
    ExecutionChoice(usize),
    ExecutionDismiss,
    Focus(usize),
    Field(usize),
    Builtin(usize),
    Script(usize),
    ToggleScript,
    Run,
    Stop,
    ProxyStart,
    ProxyStop,
    Tab(usize),
    CloseTab,
    NewScript,
    RemoveScript,
    ClearLogs,
    OutputMenu,
    OutputDismiss,
    CopyLogs,
    Complete(usize),
    IntentField(usize),
    IntentChoices,
    IntentDropdown(usize),
    IntentChoice(usize),
    LaunchIntent,
    Enumerate,
    Method(usize),
    InsertHook,
}
#[derive(Default)]
pub struct State {
    pub library: Option<crate::scripts::Store>,
    pub builtins: Vec<crate::scripts::Entry>,
    pub catalog: catalog::Catalog,
    pub delete_requested: bool,
    pub close_requested: Option<u64>,
    pub methods: Vec<dynamic::component::Method>,
    refresh_after_launch: bool,
    requested_serial: Option<String>,
    pub enumeration: Option<dynamic::component::Enumeration>,
    pub method_row: usize,
    pub hook_menu: bool,
    pub intent_input: Input,
    pub choices: Option<(Vec<String>, usize)>,
    observed_source: String,
    autosave_at: Option<std::time::Instant>,
    autosave_failed: bool,
    pub completion: Option<crate::completion::Suggestions>,
    pub output_menu: Option<usize>,
    clipboard_job: Option<mpsc::Receiver<Result<String, String>>>,
    pub visual: Option<crate::content::Content>,
    pub annotations: crate::annotations::Annotations,
    annotation_source: Option<(PathBuf, String)>,
    pub selection_menu: bool,
    pub editor_area: Rect,
    pub intent_area: Rect,
    pub execution_menu: Option<execution_menu::Menu>,
    pub execution_request: Option<(execution_menu::Kind, usize, u64)>,
    selection_drag: bool,
    pub base: PathBuf,
    pub config: Config,
    fingerprint: Option<String>,
    pub dirty: bool,
    undo: VecDeque<(String, usize)>,
    redo: VecDeque<(String, usize)>,
    pub focus: usize,
    pub row: usize,
    pub editing: bool,
    pub host: Input,
    pub port: Input,
    pub naming: Option<Input>,
    pub cursor: usize,
    pub scroll: usize,
    pub horizontal: usize,
    pub logs: VecDeque<Event>,
    pub log_scroll: usize,
    pub log_column: usize,
    pub run: Option<Run>,
    pub running_tab: Option<u64>,
    pub proxy_busy: bool,
    proxy_job: Option<mpsc::Receiver<Result<String, String>>>,
    proxy_worker: Option<std::thread::JoinHandle<()>>,
    proxy_cancel: Option<Arc<AtomicBool>>,
    pub proxy_status: String,
    cached: String,
    pub highlighted: Vec<Line<'static>>,
    pub load_error: Option<String>,
}
impl State {
    pub fn load(&mut self, base: PathBuf) -> Result<()> {
        if self.base == base {
            return Ok(());
        }
        self.save()?;
        self.shutdown();
        let library = self.library.clone();
        let builtins = if let Some(library) = &library {
            library.entries()?
        } else {
            crate::scripts::bundled()
        };
        let (config, fingerprint) = match dynamic::load(&base) {
            Ok(value) => value,
            Err(error) => {
                *self = Self {
                    base,
                    library,
                    builtins,
                    load_error: Some(format!("{error:#}")),
                    ..Default::default()
                };
                return Err(error);
            }
        };
        *self = Self {
            base,
            library,
            builtins,
            config,
            fingerprint,
            ..Default::default()
        };
        self.fields();
        Ok(())
    }
    fn fields(&mut self) {
        self.catalog = Default::default();
        let tab = &self.config.tabs[self.config.active];
        self.host = Input::new(tab.host.clone());
        self.port = Input::new(tab.port.to_string());
        self.cursor = 0;
        self.scroll = 0;
        self.horizontal = 0;
        self.editing = false;
        self.undo.clear();
        self.redo.clear();
        self.visual = None;
        self.cached.clear();
        self.completion = None;
        self.output_menu = None;
        self.execution_menu = None;
        self.execution_request = None;
        self.methods.clear();
        self.enumeration = None;
        self.choices = None;
        self.hook_menu = false;
    }
    pub fn accept_workspace(&mut self, config: dynamic::Config, fingerprint: String) {
        self.config = config;
        self.fingerprint = Some(fingerprint);
    }
    pub fn prepare_component(&mut self, serial: Option<String>) -> Result<()> {
        self.fields();
        self.requested_serial = serial.clone();
        self.focus = 1;
        if self.config.tabs[self.config.active].target.is_some() {
            self.action(Command::Enumerate, "", serial)?;
        }
        Ok(())
    }
    pub fn save(&mut self) -> Result<()> {
        if self.load_error.is_some() || self.base.as_os_str().is_empty() || !self.dirty {
            return Ok(());
        }
        self.commit_fields()?;
        self.fingerprint = Some(dynamic::save(
            &self.base,
            &self.config,
            self.fingerprint.as_deref(),
        )?);
        self.dirty = false;
        self.autosave_failed = false;
        Ok(())
    }
    fn commit_fields(&mut self) -> Result<()> {
        let port = self
            .port
            .value
            .parse::<u16>()
            .context("Port must be between 1 and 65535")?;
        dynamic::proxy::validate(&self.host.value, port)?;
        let tab = &mut self.config.tabs[self.config.active];
        tab.host = self.host.value.clone();
        tab.port = port;
        Ok(())
    }
    pub fn log(&mut self, event: Event) {
        let lines = event
            .message
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>();
        for message in if lines.is_empty() {
            vec![String::new()]
        } else {
            lines
        } {
            if self.logs.len() >= 5000 {
                self.logs.pop_front();
            }
            if self.log_scroll > 0 {
                self.log_scroll = self.log_scroll.saturating_add(1).min(4999);
            }
            self.logs.push_back(Event {
                message,
                kind: event.kind.clone(),
                script: event.script.clone(),
                data: None,
            });
        }
    }
    pub fn reload(&mut self) -> Result<()> {
        ensure!(
            self.run.is_none() && !self.proxy_busy,
            "Stop instrumentation and wait for proxy operations before reloading"
        );
        let (config, fingerprint) = dynamic::load(&self.base)?;
        if let Some(library) = &self.library {
            self.builtins = library.entries()?;
        }
        if self.dirty {
            let recovery = self.base.join("Dynamic").join(format!(
                "recovery-{}.json",
                chrono::Utc::now().format("%Y%m%dT%H%M%S%.9f")
            ));
            crate::api::write_json(
                &recovery,
                &serde_json::json!({"workspace":self.config,"host_input":self.host.value,"port_input":self.port.value}),
            )?;
            self.log(Event::new(
                "info",
                format!("Unsaved workspace backed up to {}", recovery.display()),
            ));
        }
        self.config = config;
        self.fingerprint = fingerprint;
        self.dirty = false;
        self.load_error = None;
        self.fields();
        self.log(Event::new("info", "Reloaded Dynamic workspace"));
        Ok(())
    }
    pub fn poll(&mut self) -> Option<String> {
        self.catalog.poll();
        let mut status = None;
        if let Some(receiver) = &self.clipboard_job
            && let Ok(result) = receiver.try_recv()
        {
            self.clipboard_job = None;
            status = Some(result.unwrap_or_else(|error| error));
        }
        if !self.base.as_os_str().is_empty() && self.load_error.is_none() {
            let source = self.source().to_string();
            if source != self.observed_source {
                self.observed_source = source;
                self.autosave_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(500));
                self.autosave_failed = false;
            }
            if !self.autosave_failed
                && self.dirty
                && self
                    .autosave_at
                    .is_some_and(|at| std::time::Instant::now() >= at)
            {
                self.autosave_at = None;
                if let Err(error) = self.save() {
                    self.autosave_failed = true;
                    status = Some(format!("Autosave failed; edits retained: {error:#}"));
                }
            }
        }
        if let Some(enumeration) = &mut self.enumeration
            && let Some(result) = enumeration.poll()
        {
            self.enumeration = None;
            match result {
                Ok(methods) => {
                    self.methods = methods;
                    self.method_row = 0;
                    self.log(Event::new(
                        "info",
                        format!(
                            "Enumerated {} declared methods/constructors",
                            self.methods.len()
                        ),
                    ));
                }
                Err(error) => self.log(Event::new(
                    "error",
                    format!("Method enumeration: {error:#}. Launch the app and press E to retry."),
                )),
            }
        }
        if let Some(run) = &mut self.run {
            let (events, result) = run.poll();
            for event in events {
                self.log(event);
            }
            if let Some(result) = result {
                self.run = None;
                self.running_tab = None;
                if let Err(e) = result {
                    self.log(Event::new("error", &e));
                    status = Some(e);
                }
            }
        }
        if let Some(receiver) = &self.proxy_job {
            match receiver.try_recv() {
                Ok(result) => {
                    if let Some(worker) = self.proxy_worker.take() {
                        let _ = worker.join();
                    }
                    self.proxy_job = None;
                    self.proxy_busy = false;
                    self.proxy_cancel = None;
                    match result {
                        Ok(msg) => {
                            self.proxy_status = msg.clone();
                            self.log(Event::new("info", &msg));
                            status = Some(msg);
                        }
                        Err(e) => {
                            self.proxy_status = e.clone();
                            self.log(Event::new("error", &e));
                            status = Some(e);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.proxy_job = None;
                    self.proxy_busy = false;
                    self.proxy_cancel = None;
                    status = Some("Proxy worker stopped".into());
                }
                _ => (),
            }
        }
        if !self.proxy_busy && self.refresh_after_launch {
            self.refresh_after_launch = false;
            if self.config.tabs[self.config.active].target.is_some()
                && let Err(error) =
                    self.action(Command::Enumerate, "", self.requested_serial.clone())
            {
                self.log(Event::new("error", format!("{error:#}")));
            }
        }
        status
    }
    pub(crate) fn reset_editor(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.cursor = 0;
        self.scroll = 0;
        self.horizontal = 0;
        self.visual = None;
        self.completion = None;
        self.cached.clear();
        self.editing = false;
    }
    pub(crate) fn clear_project(&mut self) {
        self.shutdown();
        let library = self.library.clone();
        let builtins = self.builtins.clone();
        *self = Self {
            library,
            builtins,
            ..Default::default()
        };
    }
    pub fn stop(&mut self) {
        if let Some(run) = &self.run {
            run.stop();
        }
    }
    pub fn shutdown(&mut self) {
        self.catalog = Default::default();
        self.stop();
        self.run.take();
        self.enumeration = None;
        if let Some(cancel) = &self.proxy_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(worker) = self.proxy_worker.take() {
            let _ = worker.join();
        }
    }
    pub fn action(&mut self, action: Command, package: &str, serial: Option<String>) -> Result<()> {
        if execution_menu::action(self, action) {
            return Ok(());
        }

        if matches!(action, Command::CloseTab) {
            let index = self.config.active;
            ensure!(index > 0, "Global cannot be closed");
            self.close_requested = Some(self.config.tabs[index].id);
            return Ok(());
        }
        if popups::action(self, action)? {
            return Ok(());
        }
        self.completion = None;
        self.visual = None;
        self.output_menu = None;
        if components::action(self, action, serial.clone())? {
            return Ok(());
        }
        match action {
            Command::ExecutionChoice(_) | Command::ExecutionDismiss => unreachable!(),
            Command::OutputMenu
            | Command::OutputDismiss
            | Command::CopyLogs
            | Command::Complete(_) => unreachable!(),
            Command::IntentDropdown(_)
            | Command::IntentField(_)
            | Command::IntentChoices
            | Command::IntentChoice(_)
            | Command::LaunchIntent
            | Command::Enumerate
            | Command::Method(_)
            | Command::InsertHook => unreachable!(),
            Command::Focus(focus) => {
                if focus != 2 {
                    self.catalog.remote = None;
                }
                if focus != 1 {
                    self.catalog.input = None;
                }
                self.focus = focus;
                self.row = 0;
                self.editing = false;
            }
            Command::Field(row) => {
                self.focus = 0;
                self.row = row;
                self.editing = true;
            }
            Command::Builtin(row) => {
                self.focus = 1;
                self.row = row;
                let id = self
                    .builtins
                    .get(row)
                    .context("Built-in script was not found")?
                    .id
                    .clone();
                self.config.tabs[self.config.active].toggle_builtin(&id);
                self.dirty = true;
            }
            Command::Script(index) => {
                self.config.tabs[self.config.active].selected_script = index;
                self.undo.clear();
                self.redo.clear();
                self.cursor = 0;
                self.scroll = 0;
                self.horizontal = 0;
                self.dirty = true;
                self.focus = 2;
                self.editing = false;
            }
            Command::ToggleScript => {
                let script = self.script_mut();
                script.enabled = !script.enabled;
                self.dirty = true;
            }
            Command::Run => {
                ensure!(
                    self.run.is_none(),
                    "Stop the current Frida session before starting another"
                );
                self.save()?;
                let tab = self.config.tabs[self.config.active].clone();
                let id = tab.id;
                self.run = Some(Run::start_with_options(
                    tab,
                    package.into(),
                    serial,
                    None,
                    dynamic::session::RunOptions {
                        event_capacity: None,
                        wait_seconds: 0,
                        library: self.library.clone(),
                    },
                )?);
                self.running_tab = Some(id);
                self.log(Event::new("command", format!("Frida → {package}")));
            }
            Command::Stop => self.stop(),
            Command::ProxyStart | Command::ProxyStop => {
                ensure!(!self.proxy_busy, "Proxy operation is already running");
                self.commit_fields()?;
                self.save()?;
                let tab = self.config.tabs[self.config.active].clone();
                let start = matches!(action, Command::ProxyStart);
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = cancel.clone();
                self.proxy_cancel = Some(cancel);
                self.proxy_job = Some(rx);
                self.proxy_busy = true;
                self.proxy_status = if start {
                    "Configuring device proxy…".into()
                } else {
                    "Restoring device proxy…".into()
                };
                self.proxy_worker = Some(std::thread::spawn(move || {
                    let result = if start {
                        dynamic::proxy::start(serial.as_deref(), &tab.host, tab.port, &stop).map(
                            |s| {
                                format!(
                                    "Proxy {}:{} · {} (Stop restores previous settings)",
                                    s.host, s.port, s.serial
                                )
                            },
                        )
                    } else {
                        dynamic::proxy::stop(serial.as_deref(), &stop)
                            .map(|s| format!("Restored proxy settings · {}", s.serial))
                    };
                    let _ = tx.send(result.map_err(|e| format!("{e:#}")));
                }));
            }
            Command::Tab(index) => {
                self.save()?;
                self.config.active = index;
                self.dirty = true;
                self.prepare_component(serial)?;
            }
            Command::NewScript => self.naming = Some(Input::default()),
            Command::CloseTab => unreachable!(),
            Command::RemoveScript => {
                ensure!(
                    self.config.tabs[self.config.active].scripts.len() > 1,
                    "Keep at least one custom script"
                );
                self.delete_requested = true;
            }
            Command::ClearLogs => {
                self.logs.clear();
                self.log_scroll = 0;
                self.log_column = 0;
            }
        }
        Ok(())
    }
    pub(crate) fn close_tab(&mut self, id: u64) -> Result<()> {
        let index = self
            .config
            .tabs
            .iter()
            .position(|tab| tab.id == id)
            .context("Dynamic tab is no longer open")?;
        ensure!(index > 0, "Global cannot be closed");
        ensure!(
            self.running_tab != Some(id),
            "Stop this tab's Frida session before closing it"
        );
        self.save()?;
        let mut config = self.config.clone();
        config.close_tab(index)?;
        let fingerprint = dynamic::save(&self.base, &config, self.fingerprint.as_deref())?;
        self.accept_workspace(config, fingerprint);
        self.dirty = false;
        self.fields();
        Ok(())
    }
    fn script_mut(&mut self) -> &mut dynamic::Script {
        let tab = &mut self.config.tabs[self.config.active];
        &mut tab.scripts[tab.selected_script]
    }
    pub fn source(&self) -> &str {
        let tab = &self.config.tabs[self.config.active];
        &tab.scripts[tab.selected_script].source
    }
    pub fn refresh_highlight(&mut self) {
        if self.cached != self.source() {
            self.cached = self.source().to_string();
            self.highlighted = crate::highlight::lines(
                std::path::Path::new("custom.js"),
                &self
                    .cached
                    .split('\n')
                    .map(|s| s.replace('\t', "    "))
                    .collect::<Vec<_>>(),
            );
        }
    }
    fn checkpoint(&mut self) {
        let snapshot = (self.source().to_string(), self.cursor);
        if self.undo.len() >= 40 {
            self.undo.pop_front();
        }
        self.undo.push_back(snapshot);
        self.redo.clear();
    }
    fn history(&mut self, redo: bool) {
        self.visual = None;
        let next = if redo {
            self.redo.pop_back()
        } else {
            self.undo.pop_back()
        };
        if let Some((source, cursor)) = next {
            let old = (self.source().to_string(), self.cursor);
            if redo {
                self.undo.push_back(old);
            } else {
                self.redo.push_back(old);
            }
            self.script_mut().source = source;
            self.cursor = cursor;
            self.dirty = true;
        }
    }
    pub fn insert(&mut self, text: &str) {
        if self.execution_menu.is_some() {
            return;
        }
        if self.catalog.paste(text) {
            return;
        }
        self.completion = None;
        self.visual = None;
        if self.config.tabs[self.config.active].target.is_some() && self.focus == 1 && self.editing
        {
            self.intent_input.insert(text);
            components::commit(self);
            return;
        }

        if let Some(input) = &mut self.naming {
            input.insert(text);
            return;
        }
        if self.focus == 0 && self.editing {
            if self.row == 0 {
                self.host.insert(text);
            } else {
                self.port.insert(text);
            }
            self.dirty = true;
            return;
        }
        if self.focus != 2 || !self.editing {
            return;
        }
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .collect();
        let cursor = self.cursor;
        if self.source().len() + clean.len() > 256 * 1024 {
            return;
        }
        if clean.is_empty() {
            return;
        }
        self.checkpoint();
        self.script_mut().source.insert_str(cursor, &clean);
        self.cursor += clean.len();
        self.dirty = true;
    }
    pub(crate) fn reload_annotations(&mut self) {
        self.annotation_source = None;
        self.refresh_annotations();
    }
    pub(crate) fn refresh_annotations(&mut self) {
        if self.base.as_os_str().is_empty() {
            return;
        }
        let tab = &self.config.tabs[self.config.active];
        let script = &tab.scripts[tab.selected_script];
        if let Ok(path) = crate::dynamic::script_path(&self.base, tab.id, &script.name) {
            let code = crate::annotations::normalize(self.source());
            let hash = crate::annotations::source_hash(&code);
            if self.annotation_source.as_ref() != Some(&(path.clone(), hash.clone())) {
                self.annotations =
                    crate::annotations::Annotations::load(&self.base.join("Dynamic"), &path, &code);
                self.annotation_source = Some((path, hash));
            }
        }
    }
    fn edit_key(&mut self, code: KeyCode) {
        if let Some(change) = crate::code_edit::paired_edit(
            self.source(),
            self.cursor,
            code,
            crate::code_edit::Syntax::JavaScript,
        ) {
            let changed = change.modifies_text();
            if self.source().len() - change.range.len() + change.text.len() > 256 * 1024 {
                return;
            }
            if changed {
                self.checkpoint();
            }
            let mut cursor = self.cursor;
            change.apply(&mut self.script_mut().source, &mut cursor);
            self.cursor = cursor;
            self.dirty |= changed;
            self.visual = None;
            return;
        }
        let source = self.source();
        let at = self.cursor.min(source.len());
        let line = source[..at].rfind('\n').map_or(0, |x| x + 1);
        let end = source[at..].find('\n').map_or(source.len(), |x| at + x);
        let previous = source[..at].char_indices().last().map_or(0, |(i, _)| i);
        let next = source[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8());
        match code {
            KeyCode::Char(c) => self.insert(&c.to_string()),
            KeyCode::Enter => self.insert("\n"),
            KeyCode::Left => self.cursor = previous,
            KeyCode::Right => self.cursor = next,
            KeyCode::Home => self.cursor = line,
            KeyCode::End => self.cursor = end,
            KeyCode::Up | KeyCode::Down => {
                let column = source[line..at].chars().count();
                let target = if code == KeyCode::Up {
                    line.checked_sub(1).map(|before| {
                        let start = source[..before].rfind('\n').map_or(0, |x| x + 1);
                        (start, before)
                    })
                } else if end < source.len() {
                    let start = end + 1;
                    Some((
                        start,
                        source[start..]
                            .find('\n')
                            .map_or(source.len(), |x| start + x),
                    ))
                } else {
                    None
                };
                if let Some((start, end)) = target {
                    self.cursor = start
                        + source[start..end]
                            .char_indices()
                            .nth(column)
                            .map_or(end - start, |(i, _)| i);
                }
            }
            KeyCode::Backspace if at > 0 => {
                self.checkpoint();
                self.script_mut().source.drain(previous..at);
                self.cursor = previous;
                self.dirty = true;
            }
            KeyCode::Delete if next > at => {
                self.checkpoint();
                self.script_mut().source.drain(at..next);
                self.dirty = true;
            }
            _ => (),
        }
    }
    pub fn key(&mut self, key: KeyEvent, package: &str, serial: Option<String>) -> Result<bool> {
        use KeyCode::*;
        if self.execution_menu.is_some() {
            return Ok(execution_menu::key(self, key));
        }
        if catalog::key(self, key)? {
            return Ok(true);
        }
        if execution_menu::key(self, key) {
            return Ok(true);
        }
        if self.selection_key(key) {
            return Ok(true);
        }
        if popups::key(self, key)? {
            return Ok(true);
        }
        if key.code == Char('r') && !self.editing && self.naming.is_none() {
            self.reload()?;
            return Ok(true);
        }
        if self.load_error.is_some() {
            return Ok(false);
        }
        if components::key(self, key, serial.clone())? {
            return Ok(true);
        }

        if let Some(input) = &mut self.naming {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                if key.code == Char('u') {
                    *input = Input::default();
                }
                return Ok(true);
            }
            match key.code {
                Esc => self.naming = None,
                Enter => {
                    let name = input.value.clone();
                    dynamic::valid_name(&name)?;
                    let t = &mut self.config.tabs[self.config.active];
                    t.add_script(name, dynamic::TEMPLATE.into())?;
                    self.undo.clear();
                    self.redo.clear();
                    self.cursor = 0;
                    self.scroll = 0;
                    self.focus = 2;
                    self.dirty = true;
                    self.naming = None;
                    self.save()?;
                }
                code => input.key(code),
            }
            return Ok(true);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                Char('z') if self.focus == 2 && self.editing => {
                    self.history(false);
                    return Ok(true);
                }
                Char('y') if self.focus == 2 && self.editing => {
                    self.history(true);
                    return Ok(true);
                }
                Char('s') => {
                    self.save()?;
                    return Ok(true);
                }
                Char('t') if self.editing && self.focus == 2 => {
                    self.insert("    ");
                    return Ok(true);
                }
                Char('n') => {
                    self.action(Command::NewScript, package, serial)?;
                    return Ok(true);
                }
                Char('u') if self.focus == 0 && self.editing => {
                    if self.row == 0 {
                        self.host = Input::default();
                    } else {
                        self.port = Input::default();
                    }
                    self.dirty = true;
                    return Ok(true);
                }
                _ => return Ok(true),
            }
        }
        if !self.editing
            && key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, Left | Right)
        {
            let len = self.config.tabs.len();
            let next = (self.config.active + if key.code == Right { 1 } else { len - 1 }) % len;
            self.action(Command::Tab(next), package, serial)?;
            return Ok(true);
        }
        if !self.editing
            && key.modifiers.contains(KeyModifiers::SHIFT)
            && let Char(ch @ '1'..='9') = key.code
        {
            let index = ch as usize - '1' as usize;
            if index < self.config.tabs.len() {
                self.action(Command::Tab(index), package, serial)?;
            }
            return Ok(true);
        }
        match key.code {
            F(5) => self.action(Command::Run, package, serial)?,
            F(6) => self.action(Command::Stop, package, serial)?,
            Tab | BackTab => {
                self.focus = (self.focus + if key.code == Tab { 1 } else { 3 }) % 4;
                self.row = 0;
                self.editing = false;
            }
            Enter if self.editing && self.focus == 0 => {
                self.commit_fields()?;
                self.editing = false;
            }
            Esc if self.editing => self.editing = false,
            code if self.editing => {
                if self.focus == 0 {
                    if self.row == 0 {
                        self.host.key(code);
                    } else {
                        self.port.key(code);
                    }
                    self.dirty = true;
                } else if self.focus == 2 {
                    self.edit_key(code);
                    if matches!(code,Char(c) if c.is_alphanumeric()||c=='_'||c=='$'||c=='.')
                        || matches!(code, Backspace | Delete)
                    {
                        self.refresh_completion(false);
                    } else {
                        self.completion = None;
                    }
                }
            }
            Char('x') => self.action(Command::CloseTab, package, serial)?,
            Char('s') if self.focus == 0 => self.action(Command::ProxyStart, package, serial)?,
            Char('s') if self.focus == 2 => {
                self.config.tabs[self.config.active].spawn =
                    !self.config.tabs[self.config.active].spawn
            }
            Char('d') if self.focus == 0 => self.action(Command::ProxyStop, package, serial)?,
            Char('t') if self.focus == 2 => self.action(Command::ToggleScript, package, serial)?,
            Char('d') if self.focus == 2 => self.action(Command::RemoveScript, package, serial)?,
            Enter if self.focus == 3 => self.action(Command::OutputMenu, package, serial)?,
            Char('c') if self.focus == 3 => self.action(Command::ClearLogs, package, serial)?,
            Char('[') | Char(']') => {
                let tab = &self.config.tabs[self.config.active];
                let count = tab.scripts.len();
                let index = (tab.selected_script
                    + if key.code == Char(']') { 1 } else { count - 1 })
                    % count;
                self.action(Command::Script(index), package, serial)?;
            }
            Char('!') | Char('@') | Char('#') | Char('$') | Char('%') | Char('^') | Char('&')
            | Char('*') | Char('(') => {
                let ch = if let Char(c) = key.code { c } else { '!' };
                let index = "!@#$%^&*(".find(ch).unwrap();
                if index < self.config.tabs.len() {
                    self.action(Command::Tab(index), package, serial)?;
                }
            }
            Enter | Char('e') if self.focus == 0 && self.row < 2 => self.editing = true,
            Enter | Char(' ') if self.focus == 0 => self.action(
                if self.row == 2 {
                    Command::ProxyStart
                } else {
                    Command::ProxyStop
                },
                package,
                serial,
            )?,
            Enter | Char(' ') if self.focus == 1 => {
                self.action(Command::Builtin(self.row), package, serial)?
            }
            Enter | Char('e') if self.focus == 2 => {
                self.visual = None;
                self.editing = true;
            }
            Down | Up if self.focus < 2 => {
                let max = if self.focus == 0 {
                    3
                } else {
                    self.builtins.len().saturating_sub(1)
                };
                self.row = if key.code == Down {
                    (self.row + 1).min(max)
                } else {
                    self.row.saturating_sub(1)
                };
            }
            Up | PageUp if self.focus == 3 => {
                self.log_scroll = self
                    .log_scroll
                    .saturating_add(if key.code == PageUp { 10 } else { 1 })
                    .min(self.logs.len().saturating_sub(1))
            }
            Down | PageDown if self.focus == 3 => {
                self.log_scroll =
                    self.log_scroll
                        .saturating_sub(if key.code == PageDown { 10 } else { 1 })
            }
            Left if self.focus == 3 => self.log_column = self.log_column.saturating_sub(4),
            Right if self.focus == 3 => {
                self.log_column = self.log_column.saturating_add(4).min(16000)
            }
            End if self.focus == 3 => {
                self.log_scroll = 0;
                self.log_column = 0;
            }
            _ => return Ok(false),
        }
        if self.focus == 2 && key.code == Char('s') && !self.editing {
            self.dirty = true;
        }
        Ok(true)
    }
}
fn hit(f: &mut Frame, app: &mut App, area: Rect, text: String, active: bool, command: Command) {
    f.render_widget(
        Paragraph::new(text).style(
            Style::default()
                .fg(if active { ACCENT } else { TEXT })
                .bg(if active { SELECTED } else { BG }),
        ),
        area,
    );
    app.hits.push((area, Action::Dynamic(command)));
}
fn nav_hit(f: &mut Frame, app: &mut App, area: Rect, text: String, active: bool, command: Command) {
    f.render_widget(
        Paragraph::new(text).style(
            Style::default()
                .fg(if active { ACCENT } else { TEXT })
                .bg(BG),
        ),
        area,
    );
    app.hits.push((area, Action::Dynamic(command)));
}
fn row(area: Rect, index: u16) -> Rect {
    Rect::new(
        area.x,
        area.y.saturating_add(index),
        area.width,
        u16::from(index < area.height),
    )
}
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    app.dynamic.intent_area = Rect::default();
    if let Some(error) = &app.dynamic.load_error {
        f.render_widget(
            Paragraph::new(format!(
                "Cannot open Dynamic workspace: {error}\nSaved data was preserved."
            ))
            .wrap(Wrap { trim: false })
            .block(panel("Dynamic", true)),
            area,
        );
        return;
    }
    let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
    let left_width = (rows[0].width * 3 / 10).max(24).min(rows[0].width / 2);
    let columns =
        Layout::horizontal([Constraint::Length(left_width), Constraint::Min(1)]).split(rows[0]);
    let left = Layout::vertical([
        Constraint::Length(10.min(columns[0].height.saturating_sub(5))),
        Constraint::Min(4),
    ])
    .split(columns[0]);
    let right = Layout::vertical([
        Constraint::Min(5),
        Constraint::Length((columns[1].height / 3).clamp(4, 12)),
    ])
    .split(columns[1]);
    if app.dynamic.config.tabs[app.dynamic.config.active]
        .target
        .is_some()
    {
        components::draw(f, app, columns[0]);
        for (index, rect) in [(2, right[0]), (3, right[1])] {
            f.render_widget(
                panel(
                    if index == 2 {
                        catalog::editor_title(&app.dynamic.catalog)
                    } else {
                        "Output"
                    },
                    app.dynamic.focus == index,
                ),
                rect,
            );
            app.hits
                .push((rect, Action::Dynamic(Command::Focus(index))));
        }
    } else {
        for (index, rect) in [left[0], left[1], right[0], right[1]]
            .into_iter()
            .enumerate()
        {
            let title = match index {
                0 => "Traffic",
                1 => catalog::builtins_title(&app.dynamic.catalog),
                2 => catalog::editor_title(&app.dynamic.catalog),
                _ => "Output",
            };
            f.render_widget(panel(title, app.dynamic.focus == index), rect);
            app.hits
                .push((rect, Action::Dynamic(Command::Focus(index))));
        }
        let traffic = left[0].inner(ratatui::layout::Margin::new(1, 1));
        for (index, label, value) in [
            (0, "Host", app.dynamic.host.value.clone()),
            (1, "Port", app.dynamic.port.value.clone()),
        ] {
            hit(
                f,
                app,
                row(traffic, index),
                format!("{label}: {value}"),
                app.dynamic.focus == 0 && app.dynamic.row == index as usize,
                Command::Field(index as usize),
            );
        }
        hit(
            f,
            app,
            row(traffic, 3),
            if app.dynamic.proxy_busy {
                "[ Working… ]".into()
            } else {
                "[ Start proxy ]".into()
            },
            app.dynamic.focus == 0 && app.dynamic.row == 2,
            Command::ProxyStart,
        );
        hit(
            f,
            app,
            row(traffic, 4),
            "[ Stop / restore ]".into(),
            app.dynamic.focus == 0 && app.dynamic.row == 3,
            Command::ProxyStop,
        );
        f.render_widget(
            Paragraph::new("Existing HTTP(S) listener\nLoopback uses ADB reverse")
                .style(Style::default().fg(MUTED)),
            Rect::new(
                traffic.x,
                traffic.y + 5,
                traffic.width,
                traffic.height.saturating_sub(5),
            ),
        );
        let builtins = left[1].inner(ratatui::layout::Margin::new(1, 1));
        catalog::draw_builtins(f, app, builtins);
    }
    app.search_regions.push((
        crate::search::Scope::DynamicCode,
        Rect {
            height: right[0].height.saturating_sub(2),
            ..right[0]
        },
    ));
    let inner = right[0].inner(ratatui::layout::Margin::new(1, 1));
    let editor = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);
    let tab = &app.dynamic.config.tabs[app.dynamic.config.active];
    let script = &tab.scripts[tab.selected_script];
    let enabled = script.enabled;
    let spawn = tab.spawn;
    let running = app.dynamic.run.is_some();
    let status = format!(
        "{} · {}{}",
        if spawn { "Spawn" } else { "Attach" },
        if running {
            "RUNNING"
        } else {
            "F5 Run  F6 Stop"
        },
        if app.dynamic.dirty { " · unsaved" } else { "" }
    );
    let toolbar = Layout::horizontal([Constraint::Length(13), Constraint::Min(1)]).split(editor[0]);
    hit(
        f,
        app,
        toolbar[0],
        format!("[{}] enabled", if enabled { 'x' } else { ' ' }),
        enabled,
        Command::ToggleScript,
    );
    f.render_widget(
        Paragraph::new(status).style(Style::default().fg(MUTED)),
        toolbar[1],
    );
    app.dynamic.refresh_highlight();
    app.dynamic.refresh_annotations();
    let source = app.dynamic.source();
    let at = app.dynamic.cursor.min(source.len());
    let line = source[..at].bytes().filter(|b| *b == b'\n').count();
    let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let col = UnicodeWidthStr::width(source[start..at].replace('\t', "    ").as_str());
    let height = editor[1].height.max(1) as usize;
    let width = editor[1].width.saturating_sub(6).max(1) as usize;
    if line < app.dynamic.scroll {
        app.dynamic.scroll = line;
    } else if line >= app.dynamic.scroll + height {
        app.dynamic.scroll = line + 1 - height;
    }
    if col < app.dynamic.horizontal {
        app.dynamic.horizontal = col;
    } else if col >= app.dynamic.horizontal + width {
        app.dynamic.horizontal = col + 1 - width;
    }
    let search_matches=app.last_scope==Some(crate::search::Scope::DynamicCode) && app.last_hits.first().is_some_and(|hit|matches!(&hit.target,crate::search::Target::Dynamic {tab,script,hash,..} if *tab==app.dynamic.config.tabs[app.dynamic.config.active].id && *script==app.dynamic.config.tabs[app.dynamic.config.active].scripts[app.dynamic.config.tabs[app.dynamic.config.active].selected_script].name && *hash==crate::dynamic::script_hash(app.dynamic.source())));
    let brackets = if app.dynamic.focus == 2
        && !app.logcat.focused
        && !app.ai.focused
        && app.dynamic.naming.is_none()
        && app.dynamic.execution_menu.is_none()
        && app.item_menu.is_none()
        && app.code_menu.is_none()
        && app.annotation_draft.is_none()
        && app.menu.is_none()
        && app.project_menu.is_none()
        && app.dynamic.catalog.input.is_none()
        && app.dynamic.catalog.remote.is_none()
        && app.search.is_none()
        && !app.dynamic.hook_menu
        && app.dynamic.output_menu.is_none()
    {
        crate::highlight::BracketHighlight::new(
            app.dynamic.source(),
            at,
            crate::code_edit::Syntax::JavaScript,
        )
    } else {
        None
    };
    let lines: Vec<Line> = app
        .dynamic
        .highlighted
        .iter()
        .enumerate()
        .skip(app.dynamic.scroll)
        .take(height)
        .map(|(i, l)| {
            let mut spans = vec![Span::styled(
                format!("{:>4} │", i + 1),
                Style::default().fg(MUTED),
            )];
            let selected = app.dynamic.visual.as_ref().and_then(|view| {
                view.selection().map(|(a, b)| {
                    let expanded = |p: crate::annotations::Position| crate::annotations::Position {
                        column: view
                            .code
                            .get(p.line)
                            .map(|line| {
                                line.chars()
                                    .take(p.column)
                                    .map(|c| {
                                        if c == '\t' {
                                            4
                                        } else if c.is_control() {
                                            0
                                        } else {
                                            1
                                        }
                                    })
                                    .sum()
                            })
                            .unwrap_or(0),
                        ..p
                    };
                    (expanded(a), expanded(b))
                })
            });
            let painted = crate::annotations::paint(l, i, &app.dynamic.annotations, selected);
            let marked = if search_matches {
                crate::highlight::mark(&painted, &app.last_query)
            } else {
                painted
            };
            let marked = brackets
                .as_ref()
                .map_or_else(|| marked.clone(), |pair| pair.paint(&marked, i));
            let clipped = crate::highlight::clip(&marked, app.dynamic.horizontal);
            spans.extend(clipped);
            Line::from(spans)
        })
        .collect();
    app.dynamic.editor_area = editor[1];
    f.render_widget(Paragraph::new(lines), editor[1]);
    if app.dynamic.focus == 2
        && app.dynamic.naming.is_none()
        && app.item_menu.is_none()
        && app.code_menu.is_none()
        && app.annotation_draft.is_none()
        && app.menu.is_none()
        && app.project_menu.is_none()
        && !app.dynamic.hook_menu
        && app.dynamic.output_menu.is_none()
        && app.dynamic.execution_menu.is_none()
        && !app.logcat.focused
        && editor[1].width > 6
        && editor[1].height > 0
        && !app.ai.focused
    {
        f.set_cursor_position((
            editor[1].x + 6 + (col - app.dynamic.horizontal) as u16,
            editor[1].y + (line - app.dynamic.scroll) as u16,
        ));
    }
    let tab = &app.dynamic.config.tabs[app.dynamic.config.active];
    let selected = tab.selected_script;
    let labels: Vec<_> = tab
        .scripts
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.name.clone()))
        .collect();
    let mut x = editor[2].x;
    // Start at active script if the row cannot fit all labels.
    let start = if labels.iter().map(|(_, s)| s.len() + 3).sum::<usize>() > editor[2].width as usize
    {
        selected
    } else {
        0
    };
    for (i, name) in labels.into_iter().skip(start) {
        let text = navigation_label(&name, i == selected);
        let w =
            (UnicodeWidthStr::width(text.as_str()) as u16).min(editor[2].right().saturating_sub(x));
        if w == 0 {
            break;
        }
        nav_hit(
            f,
            app,
            Rect::new(x, editor[2].y, w, editor[2].height),
            text,
            i == selected,
            Command::Script(i),
        );
        x = x.saturating_add(w + 1);
    }
    let output = right[1].inner(ratatui::layout::Margin::new(1, 1));
    let count = output.height as usize;
    let start = app
        .dynamic
        .logs
        .len()
        .saturating_sub(app.dynamic.log_scroll + count);
    let lines: Vec<_> = app
        .dynamic
        .logs
        .iter()
        .skip(start)
        .take(count)
        .map(|e| {
            let color = match e.kind.as_str() {
                "error" => Color::Rgb(242, 114, 126),
                "warn" => Color::Rgb(234, 183, 93),
                "command" => ACCENT,
                _ => TEXT,
            };
            let text = format!(
                "{}{} {}",
                if e.script.is_empty() {
                    String::new()
                } else {
                    format!("[{}] ", e.script)
                },
                e.kind,
                e.message
                    .chars()
                    .map(|c| if c == '\n' {
                        '↵'
                    } else if c.is_control() {
                        ' '
                    } else {
                        c
                    })
                    .collect::<String>()
            );
            Line::styled(text, Style::default().fg(color))
        })
        .collect();
    f.render_widget(
        Paragraph::new(lines).scroll((0, app.dynamic.log_column as u16)),
        output,
    );
    let active = app.dynamic.config.active;
    let labels: Vec<_> = app
        .dynamic
        .config
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| (i, t.name.clone()))
        .collect();
    let mut x = rows[1].x;
    let start = if labels.iter().map(|(_, s)| s.len() + 3).sum::<usize>() > rows[1].width as usize {
        active
    } else {
        0
    };
    for (i, name) in labels.into_iter().skip(start) {
        let label = navigation_label(&name, i == active);
        let width =
            (UnicodeWidthStr::width(label.as_str()) as u16).min(rows[1].right().saturating_sub(x));
        if width == 0 {
            break;
        }
        nav_hit(
            f,
            app,
            Rect::new(x, rows[1].y, width, 1),
            label,
            i == active,
            Command::Tab(i),
        );
        x = x.saturating_add(width + 1);
    }
    let traffic = left[0].inner(ratatui::layout::Margin::new(1, 1));
    if app.dynamic.config.tabs[app.dynamic.config.active]
        .target
        .is_none()
        && app.dynamic.focus == 0
        && app.dynamic.editing
        && app.dynamic.row < 2
        && traffic.width > 7
    {
        let value = if app.dynamic.row == 0 {
            &app.dynamic.host
        } else {
            &app.dynamic.port
        };
        let offset = 6;
        let position = UnicodeWidthStr::width(&value.value[..value.cursor]);
        if !app.ai.focused {
            f.set_cursor_position((
                traffic.x + (offset + position as u16).min(traffic.width - 1),
                traffic.y + app.dynamic.row as u16,
            ));
        }
    }
    if let Some(input) = &app.dynamic.naming {
        let title = "New custom script";
        let width = inner.width.min(45);
        let area = Rect::new(inner.x, inner.y + 1, width, 3.min(inner.height));
        f.render_widget(ratatui::widgets::Clear, area);
        f.render_widget(
            Paragraph::new(input.value.clone()).block(panel(title, true)),
            area,
        );
    }
    popups::draw(f, app, editor[1], output);
    execution_menu::draw(f, app);
    catalog::draw_remote(f, app, inner);
}
pub fn hint(state: &State) -> &'static str {
    if state.execution_menu.is_some() {
        return "↑↓ select  enter apply  esc close";
    }
    if let Some(hint) = catalog::hint(&state.catalog) {
        return hint;
    }
    if state.visual.is_some() {
        return "arrows/hjkl select  enter actions  esc cancel";
    }
    if state.output_menu.is_some() {
        return "↑↓ select  enter copy/clear  esc close";
    }
    if state.completion.is_some() {
        return "↑↓ suggest  enter insert  esc dismiss  tab focus";
    }
    if state.config.tabs[state.config.active].target.is_some() {
        if state.focus == 0 {
            return "enter component actions  tab focus";
        }
        if state.hook_menu {
            return "enter insert hook  esc cancel";
        }
        if state.focus == 1 {
            return "enter edit/send  Shift+Enter actions  F4 choices  tab focus  F5 run  F6 stop";
        }
        if state.focus == 4 {
            return "E enumerate  ↑↓ select  enter hook  tab focus";
        }
    }
    if state.naming.is_some() {
        return "enter create  esc cancel";
    }
    if state.editing {
        return "esc done  ^space suggest  ^S save  F5 run  Shift+Enter actions";
    }
    match state.focus {
        0 => "enter edit  s proxy  d restore  tab focus",
        1 => "space toggle  / filter  F5 run  F6 stop  tab focus",
        2 => {
            "F5 run  Shift+Enter actions  F6 stop  e edit  / find  ? CodeShare  ^N script  [ ] switch  s mode"
        }
        _ => "enter copy/clear  ↑↓ scroll  end follow  tab focus",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::Screen,
        store::{Apk, Store},
    };
    use ratatui::{Terminal, backend::TestBackend};
    fn key(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    #[test]
    fn dynamic_layout_focus_editor_and_persistence() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Dynamic", &store.default_root, &[]).unwrap();
        project.apks.push(Apk {
            name: "app.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        let base = project.path.join("Android/com.test");
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 2;
        app.content.info.package = "com.test".into();
        app.poll_job();
        app.dynamic
            .log(Event::new("output", "fixture script output"));
        for (w, h) in [(64, 23), (120, 35), (180, 50)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal
                .draw(|frame| crate::ui::draw(frame, &mut app))
                .unwrap();
            let text = (0..h)
                .map(|y| {
                    (0..w)
                        .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            for label in [
                "Traffic",
                "Built-in Scripts",
                "Frida Script Editor",
                "Output",
                "[Global]",
                "fixture script output",
            ] {
                assert!(text.contains(label), "{w}x{h}: missing {label}\n{text}");
            }
        }
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.dynamic.focus, 1);
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(app.dynamic.config.tabs[0].builtins.len(), 2);
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Char('e'));
        for ch in "qpm123/?中".chars() {
            key(&mut app, KeyCode::Char(ch));
        }
        key(&mut app, KeyCode::Enter);
        app.paste("console.log('λ');\n");
        assert!(!app.quit);
        assert!(app.search.is_none());
        assert_eq!(app.page, 2);
        key(&mut app, KeyCode::Home);
        key(&mut app, KeyCode::Left);
        key(&mut app, KeyCode::Backspace);
        assert!(app.dynamic.source().is_char_boundary(app.dynamic.cursor));
        key(&mut app, KeyCode::Esc);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        let (config, _) = dynamic::load(&base).unwrap();
        assert!(config.tabs[0].scripts[0].source.contains("qpm123/?中"));
        key(&mut app, KeyCode::Char('n'));
        assert!(app.dynamic.naming.is_none());
        assert_eq!(app.dynamic.config.tabs.len(), 1);
        app.key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SHIFT));
        assert_eq!(app.dynamic.config.active, 0);
        assert_eq!(app.page, 2);
        key(&mut app, KeyCode::Char('x'));
        assert!(app.message.contains("Global cannot"));
        app.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        app.paste("hooks.js");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.dynamic.config.tabs[0].scripts.len(), 2);
        assert!(app.dynamic.config.tabs[0].scripts[1].enabled);
        app.save_editor().unwrap();
        assert_eq!(dynamic::load(&base).unwrap().0.tabs.len(), 1);
        app.logcat.visible = true;
        let mut terminal = Terminal::new(TestBackend::new(64, 23)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    }
    #[test]
    fn concurrent_reload_backs_up_unsaved_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::default();
        state.load(dir.path().into()).unwrap();
        state.focus = 2;
        state.editing = true;
        state.insert("// local edit\n");
        let (mut external, fingerprint) = dynamic::load(dir.path()).unwrap();
        external.tabs[0].set_builtin("root", true).unwrap();
        dynamic::save(dir.path(), &external, fingerprint.as_deref()).unwrap();
        assert!(state.save().is_err());
        assert!(state.source().starts_with("// local edit"));
        state.reload().unwrap();
        assert_eq!(state.config.tabs[0].builtins, vec!["root"]);
        let recovery = std::fs::read_dir(dir.path().join("Dynamic"))
            .unwrap()
            .flatten()
            .find(|entry| {
                entry.path().extension().is_some_and(|ext| ext == "json")
                    && entry.file_name().to_string_lossy().starts_with("recovery-")
            })
            .unwrap()
            .path();
        let backup: serde_json::Value =
            serde_json::from_slice(&std::fs::read(recovery).unwrap()).unwrap();
        assert!(
            backup["workspace"]["tabs"][0]["scripts"][0]["source"]
                .as_str()
                .unwrap()
                .starts_with("// local edit")
        );
    }
    #[test]
    fn preview_and_edit_modes_both_position_the_cursor() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Cursor", &store.default_root, &[]).unwrap();
        project.apks.push(Apk {
            name: "test.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 2;
        app.dynamic.focus = 2;
        app.dynamic.config.tabs[0].scripts[0].source = "one\ntwo".into();
        for editing in [false, true] {
            app.dynamic.editing = editing;
            app.dynamic.cursor = 4;
            let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
            terminal
                .draw(|frame| crate::ui::draw(frame, &mut app))
                .unwrap();
            let area = app.dynamic.editor_area;
            terminal
                .backend_mut()
                .assert_cursor_position((area.x + 6, area.y + 1));
            app.dynamic
                .key(
                    KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                    "com.test",
                    None,
                )
                .unwrap();
            terminal
                .draw(|frame| crate::ui::draw(frame, &mut app))
                .unwrap();
            terminal
                .backend_mut()
                .assert_cursor_position((area.x + 7, area.y + 1));
        }
    }
    #[test]
    fn malformed_workspace_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Dynamic")).unwrap();
        let file = dynamic::path(dir.path());
        std::fs::write(&file, "broken").unwrap();
        let mut state = State::default();
        assert!(state.load(dir.path().into()).is_err());
        state.dirty = true;
        state.save().unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), "broken");
    }
}

#[cfg(test)]
mod bracket_tests {
    use super::*;
    #[test]
    fn matching_brackets_render_yellow_in_edit_and_preview_modes_only_when_focused() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        });
        let source = "function test() {\n\tconsole.log(\"}\");\n}";
        app.dynamic.script_mut().source = source.into();
        app.dynamic.focus = 2;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
        for editing in [false, true] {
            app.dynamic.editing = editing;
            for cursor in [source.find('{').unwrap(), source.rfind('}').unwrap()] {
                app.dynamic.cursor = cursor;
                terminal.draw(|f| draw(f, &mut app, f.area())).unwrap();
                let yellow: Vec<_> = terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .filter(|cell| cell.fg == ratatui::style::Color::Yellow)
                    .collect();
                assert_eq!(yellow.len(), 2);
                assert!(yellow.iter().all(|cell| matches!(cell.symbol(), "{" | "}")));
            }
        }
        app.dynamic.focus = 0;
        terminal.draw(|f| draw(f, &mut app, f.area())).unwrap();
        assert!(
            !terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.fg == ratatui::style::Color::Yellow)
        );
        assert_eq!(app.dynamic.source(), source);
    }
}
