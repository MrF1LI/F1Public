use crate::{
    input::Input,
    shortcuts::{self, Key, Keymap, OPERATIONS},
};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
#[derive(Clone, Copy)]
pub enum Command {
    Select(usize),
    Edit,
    Reset,
    ResetAll,
    Reload,
    Commit,
    Cancel,
    ResetChoice(bool),
}
#[derive(Default)]
pub struct Capture {
    pub candidate: Option<Key>,
    pub error: Option<String>,
}
pub struct State {
    pub store: shortcuts::Store,
    pub keymap: Keymap,
    pub selected: usize,
    pub search: Option<Input>,
    pub query: String,
    pub capture: Option<Capture>,
    pub reset_all: Option<bool>,
    pub message: String,
    pub error: bool,
}
impl State {
    pub fn new(path: std::path::PathBuf) -> Self {
        let mut state = Self {
            store: shortcuts::Store { path },
            keymap: Keymap::default(),
            selected: 0,
            search: None,
            query: String::new(),
            capture: None,
            reset_all: None,
            message: String::new(),
            error: false,
        };
        state.reload();
        state
    }
    pub fn reload(&mut self) {
        match self.store.load() {
            Ok(map) => {
                self.keymap = map;
                self.error = false;
                self.message="Changes apply immediately after saving. Navigation and text-entry keys stay fixed.".into();
            }
            Err(e) => {
                self.message = e.to_string();
                self.error = true;
            }
        }
    }
    pub fn visible(&self) -> Vec<usize> {
        let query = self
            .search
            .as_ref()
            .map(|i| i.value.as_str())
            .unwrap_or(&self.query)
            .to_lowercase();
        OPERATIONS
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                format!("{} {} {} {}", o.label, o.group, o.id, self.keymap.label(o))
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(i, _)| i)
            .collect()
    }
    fn update(&mut self, change: impl FnOnce(&mut Keymap) -> Result<()>) -> Result<()> {
        let mut next = self.keymap.clone();
        change(&mut next)?;
        let saved = self.store.save(&next)?;
        self.keymap = saved;
        self.error = false;
        self.message = "Shortcut saved · active immediately".into();
        Ok(())
    }
    pub fn action(&mut self, command: Command) {
        let result = (|| -> Result<()> {
            match command {
                Command::Commit => {
                    self.capture_key(KeyEvent::new(
                        KeyCode::Enter,
                        crossterm::event::KeyModifiers::NONE,
                    ));
                }
                Command::Cancel => {
                    self.capture = None;
                    self.reset_all = None;
                    self.search = None;
                }
                Command::ResetChoice(yes) => {
                    self.reset_all = Some(yes);
                    self.capture_key(KeyEvent::new(
                        KeyCode::Enter,
                        crossterm::event::KeyModifiers::NONE,
                    ));
                }
                Command::Select(row) => {
                    self.selected = row.min(self.visible().len().saturating_sub(1))
                }
                Command::Edit => {
                    if self.visible().get(self.selected).is_some() {
                        self.capture = Some(Capture::default());
                    }
                }
                Command::Reset => {
                    if let Some(&i) = self.visible().get(self.selected) {
                        self.update(|m| m.reset(Some(OPERATIONS[i].id)))?;
                    }
                }
                Command::ResetAll => self.reset_all = Some(false),
                Command::Reload => self.reload(),
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.error = true;
            self.message = e.to_string();
        }
    }
    pub fn modal(&self) -> bool {
        self.capture.is_some() || self.reset_all.is_some() || self.search.is_some()
    }
    pub fn capture_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release
            || key.kind == KeyEventKind::Repeat && key.code == KeyCode::Enter
        {
            return self.modal();
        }
        if let Some(approved) = &mut self.reset_all {
            match key.code {
                KeyCode::Esc => self.reset_all = None,
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                    *approved = !*approved
                }
                KeyCode::Enter => {
                    let approve = *approved;
                    self.reset_all = None;
                    if approve && let Err(e) = self.update(|m| m.reset(None)) {
                        self.error = true;
                        self.message = e.to_string();
                    }
                }
                _ => (),
            }
            return true;
        }
        if self.capture.is_some() {
            if key.code == KeyCode::Esc {
                self.capture = None;
                return true;
            }
            if key.code == KeyCode::Enter
                && key.modifiers.is_empty()
                && self.capture.as_ref().is_some_and(|c| c.candidate.is_some())
            {
                if let Some(&i) = self.visible().get(self.selected) {
                    let candidate = self.capture.as_ref().unwrap().candidate.unwrap();
                    match self.update(|m| m.set(OPERATIONS[i].id, candidate)) {
                        Ok(()) => self.capture = None,
                        Err(e) => self.capture.as_mut().unwrap().error = Some(e.to_string()),
                    }
                }
            } else {
                if key.modifiers.intersects(
                    crossterm::event::KeyModifiers::SUPER
                        | crossterm::event::KeyModifiers::HYPER
                        | crossterm::event::KeyModifiers::META,
                ) {
                    self.capture.as_mut().unwrap().error = Some(
                        "Use Ctrl, Alt, Shift or an F-key for portable terminal shortcuts".into(),
                    );
                    return true;
                }
                let candidate = Key::from_event(key);
                let mut trial = self.keymap.clone();
                let error = self
                    .visible()
                    .get(self.selected)
                    .and_then(|&i| trial.set(OPERATIONS[i].id, candidate).err())
                    .map(|e| e.to_string());
                self.capture = Some(Capture {
                    candidate: Some(candidate),
                    error,
                });
            }
            return true;
        }
        false
    }
    pub fn key(&mut self, key: KeyEvent) -> bool {
        if self.capture_key(key) {
            return true;
        }
        if let Some(input) = &mut self.search {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.query = input.value.clone();
                    self.search = None;
                }
                KeyCode::Char('u')
                    if key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
                {
                    *input = Input::default()
                }
                code => input.key(code),
            }
            self.selected = 0;
            return true;
        }
        let len = self.visible().len();
        match key.code {
            KeyCode::Char('/') => self.search = Some(Input::new(self.query.clone())),
            KeyCode::Down => self.selected = (self.selected + 1).min(len.saturating_sub(1)),
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(len.saturating_sub(1)),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = len.saturating_sub(1),
            KeyCode::Char('e') | KeyCode::Enter => self.action(Command::Edit),
            KeyCode::Char('r') => self.action(Command::Reset),
            KeyCode::Char('R') => self.action(Command::ResetAll),
            KeyCode::Char('l') => self.action(Command::Reload),
            _ => return false,
        }
        true
    }
}
