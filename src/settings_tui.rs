pub(crate) mod shortcuts;
mod view;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Profiles,
    Skills,
    Shortcuts,
    Android,
}
impl Section {
    pub const ALL: [Self; 4] = [Self::Profiles, Self::Skills, Self::Shortcuts, Self::Android];
    pub fn label(self) -> &'static str {
        match self {
            Self::Profiles => "AI Profiles",
            Self::Skills => "Skills",
            Self::Shortcuts => "Shortcuts",
            Self::Android => "Android Device",
        }
    }
}
use crate::{
    ai::{self, Credential, Profile, Settings},
    app::{Action, App},
    input::Input,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
pub use view::draw;
use zeroize::Zeroize;

const LABELS: [&str; 13] = [
    "Name",
    "Backend",
    "Model",
    "Endpoint",
    "Authentication",
    "Key variable",
    "Context tokens",
    "Output tokens",
    "Tool call limit",
    "Timeout seconds",
    "Access",
    "Save history",
    "Execution",
];
#[derive(Clone, Copy)]
pub enum Command {
    Android(crate::android_tui::Command),
    New,
    Edit,
    Select(usize),
    Field(usize),
    Save,
    Cancel,
    Default,
    Remove,
    KeySet,
    KeyClear,
    Check,
    Reload,
    Skills,
    Section(Section),
    Shortcut(shortcuts::Command),
    SkillSelect(usize),
    SkillToggle,
    SkillInstall,
    SkillRemove,
}
pub struct State {
    pub android: crate::android_tui::State,
    pub store: ai::Store,
    pub settings: Settings,
    pub selected: usize,
    pub section: Section,
    pub shortcuts: shortcuts::State,
    pub sidebar_focus: bool,
    pub skills: Option<ai::skills::Catalog>,
    pub skill_selected: usize,
    pub skill_scroll: u16,
    pub skill_import: Option<Input>,
    pub skill_remove: Option<(String, bool)>,
    pub draft: Option<Draft>,
    secret: Option<SecretInput>,
    pub confirm: bool,
    pub message: String,
    pub error: bool,
    pub job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
}
pub struct Draft {
    pub profile: Profile,
    pub inputs: [Input; 13],
    pub field: usize,
    pub typing: bool,
    pub new: bool,
}
struct SecretInput {
    input: Input,
    profile: Profile,
}
impl Drop for SecretInput {
    fn drop(&mut self) {
        self.input.value.zeroize();
    }
}
impl Draft {
    fn new(profile: Profile, new: bool) -> Self {
        let values = [
            profile.name.clone(),
            profile.backend_label().into(),
            profile.model.clone(),
            if profile.backend == ai::BackendKind::Opencode {
                profile.executable.clone()
            } else {
                profile.endpoint.clone()
            },
            "".into(),
            match &profile.credential {
                Credential::Environment { variable } => variable.clone(),
                _ => String::new(),
            },
            profile.context_tokens.to_string(),
            profile.output_tokens.to_string(),
            profile.max_tool_calls.to_string(),
            profile.timeout_seconds.to_string(),
            "".into(),
            "".into(),
            "".into(),
        ];
        Self {
            profile,
            inputs: values.map(Input::new),
            field: if new { 0 } else { 2 },
            typing: new,
            new,
        }
    }
    fn profile(&self) -> Result<Profile> {
        let mut p = self.profile.clone();
        p.name = self.inputs[0].value.clone();
        p.model = self.inputs[2].value.clone();
        if p.backend == ai::BackendKind::Opencode {
            p.executable = self.inputs[3].value.clone();
        } else {
            p.endpoint = self.inputs[3].value.clone();
        }
        if let Credential::Environment { variable } = &mut p.credential {
            *variable = self.inputs[5].value.clone();
        }
        p.context_tokens = self.inputs[6]
            .value
            .parse()
            .context("Context tokens must be a number")?;
        p.output_tokens = self.inputs[7]
            .value
            .parse()
            .context("Output tokens must be a number")?;
        p.max_tool_calls = self.inputs[8]
            .value
            .parse()
            .context("Tool call limit must be a number")?;
        p.timeout_seconds = self.inputs[9]
            .value
            .parse()
            .context("Timeout must be a number")?;
        p.validate()?;
        Ok(p)
    }
    fn label(&self, field: usize) -> &str {
        if field == 3 && self.profile.backend == ai::BackendKind::Opencode {
            "Executable"
        } else {
            LABELS[field]
        }
    }
    fn value(&self, field: usize) -> String {
        match field {
            1 => format!("< {} >", self.profile.backend_label()),
            4 if self.profile.backend == ai::BackendKind::Opencode => "Managed by OpenCode".into(),
            4 => format!(
                "< {} >",
                match self.profile.credential {
                    Credential::None => "None",
                    Credential::Environment { .. } => "Environment",
                    Credential::Keychain => "Keychain",
                }
            ),
            10 => format!("< {} >", self.profile.access.label()),
            12 => format!("< {} >", self.profile.execution.label()),
            11 => format!(
                "< {} >",
                if self.profile.save_history {
                    "Yes"
                } else {
                    "No"
                }
            ),
            _ => self.inputs[field].value.clone(),
        }
    }
    fn cycle(&mut self, reverse: bool) {
        let offset = usize::from(!reverse);
        match self.field {
            1 => {
                let mut choices: Vec<Option<ai::Provider>> =
                    if ai::BackendKind::ModelApi.available() {
                        ai::Provider::ALL.into_iter().map(Some).collect()
                    } else {
                        Vec::new()
                    };
                if ai::BackendKind::Opencode.available() {
                    choices.push(None);
                }
                if choices.is_empty() {
                    return;
                }
                let current = if self.profile.backend == ai::BackendKind::Opencode {
                    None
                } else {
                    Some(self.profile.provider)
                };
                let next = choices
                    .iter()
                    .position(|choice| *choice == current)
                    .map(|i| (i + if reverse { choices.len() - 1 } else { 1 }) % choices.len())
                    .unwrap_or(0);
                if let Some(provider) = choices[next] {
                    self.profile.backend = ai::BackendKind::ModelApi;
                    self.profile.provider = provider;
                    self.profile.credential = provider.credential();
                } else {
                    self.profile.backend = ai::BackendKind::Opencode;
                    self.profile.credential = Credential::None;
                }
                self.inputs[2] = Input::default();
                self.inputs[3] = Input::new(if self.profile.backend == ai::BackendKind::Opencode {
                    self.profile.executable.clone()
                } else {
                    self.profile.provider.endpoint().into()
                });
                self.inputs[5] = Input::new(match &self.profile.credential {
                    Credential::Environment { variable } => variable.clone(),
                    _ => String::new(),
                });
            }
            4 if self.profile.backend == ai::BackendKind::Opencode => (),
            5 if self.profile.backend == ai::BackendKind::Opencode => (),
            4 => {
                let i = match self.profile.credential {
                    Credential::None => 0,
                    Credential::Environment { .. } => 1,
                    Credential::Keychain => 2,
                };
                self.profile.credential = match (i + if offset == 1 { 1 } else { 2 }) % 3 {
                    0 => Credential::None,
                    1 => {
                        if self.inputs[5].value.is_empty() {
                            self.inputs[5] = Input::new("F1_AI_API_KEY".into());
                        }
                        Credential::Environment {
                            variable: self.inputs[5].value.clone(),
                        }
                    }
                    _ => Credential::Keychain,
                };
            }
            10 => {
                let i = ai::Access::ALL
                    .iter()
                    .position(|p| *p == self.profile.access)
                    .unwrap();
                self.profile.access = ai::Access::ALL[(i + if offset == 1 {
                    1
                } else {
                    ai::Access::ALL.len() - 1
                }) % ai::Access::ALL.len()];
            }
            12 => {
                self.profile.execution = if self.profile.execution == ai::ExecutionMode::Ask {
                    ai::ExecutionMode::Auto
                } else {
                    ai::ExecutionMode::Ask
                }
            }
            11 => self.profile.save_history = !self.profile.save_history,
            _ => self.typing = true,
        }
    }
}
impl State {
    pub fn new(store: ai::Store) -> Self {
        Self {
            android: crate::android_tui::State::new(store.path.clone()),
            shortcuts: shortcuts::State::new(store.path.with_file_name("shortcuts.json")),
            store,
            settings: Settings::default(),
            selected: 0,
            section: Section::Profiles,
            sidebar_focus: true,
            skills: None,
            skill_selected: 0,
            skill_scroll: 0,
            skill_import: None,
            skill_remove: None,
            draft: None,
            secret: None,
            confirm: false,
            message: String::new(),
            error: false,
            job: None,
        }
    }
    pub fn reload(&mut self) {
        let result = self.store.load();
        match result {
            Ok(s) => {
                self.settings = s;
                self.selected = self
                    .selected
                    .min(self.settings.profiles.len().saturating_sub(1));
                self.message = "AI profiles · F8 opens the analysis panel".into();
                self.error = false;
                if self.section == Section::Skills
                    && let Err(error) = self.reload_skills()
                {
                    self.fail(error);
                }
            }
            Err(e) => self.fail(e),
        }
    }
    fn reload_skills(&mut self) -> Result<()> {
        let catalog = ai::skill_catalog(&self.store)?;
        self.skill_selected = self
            .skill_selected
            .min(catalog.list().len().saturating_sub(1));
        self.skills = Some(catalog);
        self.skill_scroll = 0;
        self.message = "AI skills · changes apply to new AI tasks".into();
        Ok(())
    }
    fn selected_skill(&self) -> Result<ai::skills::Entry> {
        self.skills
            .as_ref()
            .context("Reload AI skills first")?
            .list()
            .get(self.skill_selected)
            .cloned()
            .context("No skill selected")
    }
    fn install_skill(&mut self, path: &str) -> Result<()> {
        let path = crate::store::expand_path(path.trim());
        let catalog = self.skills.as_mut().context("Reload AI skills first")?;
        let entry = catalog.install(&path, false)?;
        self.skill_selected = catalog
            .list()
            .iter()
            .position(|s| s.skill.id == entry.skill.id)
            .unwrap_or(0);
        self.skill_scroll = 0;
        self.message = format!(
            "Installed skill {} · review its instructions and tools before use",
            entry.skill.id
        );
        Ok(())
    }
    fn fail(&mut self, e: impl std::fmt::Display) {
        self.error = true;
        self.message = e.to_string();
    }
    pub fn poll(&mut self) {
        self.android.poll();
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("Credential operation stopped unexpectedly".into())
            }
        };
        self.job = None;
        if let Ok(settings) = self.store.load() {
            self.settings = settings;
            self.selected = self
                .selected
                .min(self.settings.profiles.len().saturating_sub(1));
        }
        match result {
            Ok(s) => {
                self.message = s;
                self.error = false;
            }
            Err(e) => self.fail(e),
        }
    }
    pub fn action(&mut self, command: Command) {
        if (self.shortcuts.capture.is_some() || self.shortcuts.reset_all.is_some())
            && !matches!(
                command,
                Command::Shortcut(
                    shortcuts::Command::Commit
                        | shortcuts::Command::Cancel
                        | shortcuts::Command::ResetChoice(_)
                )
            )
        {
            return;
        }
        if (self.secret.is_some()
            || self.confirm
            || self.skill_import.is_some()
            || self.skill_remove.is_some())
            && !matches!(command, Command::Cancel)
        {
            return;
        }
        if self.job.is_some() {
            return;
        }
        let result = (|| -> Result<()> {
            if matches!(
                command,
                Command::Select(_)
                    | Command::SkillSelect(_)
                    | Command::Field(_)
                    | Command::New
                    | Command::Edit
                    | Command::SkillToggle
                    | Command::SkillInstall
                    | Command::SkillRemove
            ) {
                self.sidebar_focus = false;
            }
            match command {
                Command::Android(command) => {
                    self.sidebar_focus = false;
                    self.android.action(command);
                }
                Command::Skills | Command::Section(_) => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    self.section = match command {
                        Command::Section(section) => section,
                        _ => {
                            if self.section == Section::Skills {
                                Section::Profiles
                            } else {
                                Section::Skills
                            }
                        }
                    };
                    self.sidebar_focus = matches!(command, Command::Section(_));
                    if self.section == Section::Skills {
                        self.reload_skills()?;
                    } else if self.section == Section::Android {
                        if !self.android.loaded && !self.android.busy() {
                            self.android.action(crate::android_tui::Command::Refresh);
                        }
                    } else if self.section == Section::Shortcuts {
                        self.shortcuts.reload();
                    } else {
                        self.message = "AI profiles · s manages task skills".into();
                    }
                }
                Command::Shortcut(command) => {
                    self.sidebar_focus = false;
                    self.shortcuts.action(command);
                }
                Command::SkillSelect(index) => {
                    self.skill_selected = index.min(
                        self.skills
                            .as_ref()
                            .map_or(0, |c| c.list().len().saturating_sub(1)),
                    );
                    self.skill_scroll = 0;
                }
                Command::SkillToggle => {
                    let entry = self.selected_skill()?;
                    self.skills
                        .as_mut()
                        .context("Reload AI skills first")?
                        .set_enabled(&entry.skill.id, !entry.enabled)?;
                    self.message = format!(
                        "{} {} · applies to new AI tasks",
                        entry.skill.name,
                        if entry.enabled { "disabled" } else { "enabled" }
                    );
                }
                Command::SkillInstall => {
                    self.skill_import = Some(Input::default());
                    self.message = "Enter the path to a local F1 skill JSON manifest".into();
                }
                Command::SkillRemove => {
                    let entry = self.selected_skill()?;
                    ensure!(
                        !entry.built_in,
                        "Built-in skills can be disabled, not removed"
                    );
                    self.skill_remove = Some((entry.skill.id, false));
                }
                Command::Reload if self.section == Section::Skills => {
                    self.reload_skills()?;
                }
                Command::Reload => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile before reloading"
                    );
                    self.reload();
                }
                Command::New => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    self.draft = Some(Draft::new(
                        Profile::new(String::new(), ai::Provider::Openai, String::new()),
                        true,
                    ));
                }
                Command::Edit => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    let p = self
                        .settings
                        .profiles
                        .get(self.selected)
                        .context("Create an AI profile first")?;
                    self.draft = Some(Draft::new(p.clone(), false));
                }
                Command::Select(i) => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    self.selected = i.min(self.settings.profiles.len().saturating_sub(1));
                }
                Command::Field(i) => {
                    if let Some(d) = &mut self.draft {
                        d.field = i.min(11);
                        d.typing = false;
                    }
                }
                Command::Cancel => {
                    self.draft = None;
                    self.secret = None;
                    self.confirm = false;
                    self.skill_import = None;
                    self.skill_remove = None;
                    self.message = "Changes cancelled".into();
                }
                Command::Save => {
                    let draft = self.draft.as_ref().context("No profile is being edited")?;
                    let profile = draft.profile()?;
                    let id = profile.id.clone();
                    let mut next = self.settings.clone();
                    next.upsert(profile)?;
                    self.settings = self.store.save(&next)?;
                    self.selected = self
                        .settings
                        .profiles
                        .iter()
                        .position(|p| p.id == id)
                        .unwrap();
                    self.draft = None;
                    self.message = "AI profile saved".into();
                }
                Command::Default => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    let p = self
                        .settings
                        .profiles
                        .get(self.selected)
                        .context("Create an AI profile first")?;
                    let mut next = self.settings.clone();
                    next.active = Some(p.id.clone());
                    self.settings = self.store.save(&next)?;
                    self.message = "Default AI profile selected".into();
                }
                Command::Remove => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    ensure!(!self.settings.profiles.is_empty(), "No profile selected");
                    self.confirm = true;
                }
                Command::KeySet => {
                    ensure!(
                        self.draft.is_none(),
                        "Save the profile before adding its API key"
                    );
                    let p = self
                        .settings
                        .profiles
                        .get(self.selected)
                        .context("Create an AI profile first")?;
                    ensure!(
                        p.credential == Credential::Keychain,
                        "Edit this profile and select Keychain authentication first"
                    );
                    self.secret = Some(SecretInput {
                        input: Input::default(),
                        profile: p.clone(),
                    });
                }
                Command::KeyClear | Command::Check => {
                    ensure!(
                        self.draft.is_none(),
                        "Save or cancel the edited profile first"
                    );
                    let profile = self
                        .settings
                        .profiles
                        .get(self.selected)
                        .context("Create an AI profile first")?
                        .clone();
                    let store = self.store.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.job = Some(rx);
                    std::thread::spawn(move || {
                        let result = if matches!(command, Command::KeyClear) {
                            store
                                .clear_key(&profile)
                                .map(|_| "API key removed from the OS credential store".into())
                        } else {
                            store.credential_status(&profile).map(|s| {
                                format!(
                                    "Credential: {} · provider connection was not tested",
                                    s.label()
                                )
                            })
                        };
                        let _ = tx.send(result.map_err(|e| e.to_string()));
                    });
                    self.message = "Checking OS credential store…".into();
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.fail(e);
        } else {
            self.error = false;
        }
    }
    pub fn secret_input(&self) -> bool {
        self.secret.is_some()
    }
    pub fn leave(&mut self) {
        self.secret = None;
        self.confirm = false;
        self.skill_import = None;
        self.skill_remove = None;
        self.shortcuts.capture = None;
        self.shortcuts.reset_all = None;
        self.shortcuts.search = None;
    }
    pub fn paste(&mut self, text: &str) {
        if self.section == Section::Android {
            self.android.paste(text);
            return;
        }
        if self.section == Section::Shortcuts
            && let Some(input) = &mut self.shortcuts.search
        {
            input.insert(text);
            self.shortcuts.selected = 0;
            return;
        }
        if let Some(secret) = &mut self.secret {
            if secret.input.value.len() + text.len() <= 16384 {
                secret.input.insert(text);
            }
        } else if let Some(input) = &mut self.skill_import {
            if input.value.len() + text.len() <= 2048 {
                input.insert(text);
            }
        } else if let Some(d) = &mut self.draft
            && d.typing
            && d.inputs[d.field].value.len() + text.len() <= 2048
        {
            d.inputs[d.field].insert(text);
        }
    }
    pub fn key(&mut self, key: KeyEvent) -> bool {
        if self.section == Section::Android && (!self.sidebar_focus || self.android.modal()) {
            if !self.android.modal()
                && !self.android.busy()
                && matches!(key.code, KeyCode::BackTab | KeyCode::Esc | KeyCode::Left)
            {
                self.sidebar_focus = true;
                return true;
            }
            return self.android.key(key);
        }
        if self.section == Section::Shortcuts && self.shortcuts.modal() {
            return self.shortcuts.key(key);
        }
        if self.job.is_some() {
            return !matches!(
                key.code,
                KeyCode::Char('m' | 'q' | 'p' | '1'..='7') | KeyCode::Esc | KeyCode::F(10)
            );
        }
        if let Some(secret) = &mut self.secret {
            match key.code {
                KeyCode::Esc => self.secret = None,
                KeyCode::Enter => {
                    let profile = secret.profile.clone();
                    let value = std::mem::take(&mut secret.input.value);
                    self.secret = None;
                    let result = ai::Secret::new(value);
                    match result {
                        Err(e) => self.fail(e),
                        Ok(secret) => {
                            let store = self.store.clone();
                            let (tx, rx) = std::sync::mpsc::channel();
                            self.job = Some(rx);
                            std::thread::spawn(move || {
                                let _ = tx.send(
                                    store
                                        .set_key(&profile, &secret)
                                        .map(|_| "API key saved in the OS credential store".into())
                                        .map_err(|e| e.to_string()),
                                );
                            });
                            self.message = "Saving API key…".into();
                        }
                    }
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    secret.input.value.zeroize();
                    secret.input.cursor = 0;
                }
                c if secret.input.value.len() < 16380 || !matches!(c, KeyCode::Char(_)) => {
                    secret.input.key(c)
                }
                _ => (),
            }
            return true;
        }
        if self.confirm {
            match key.code {
                KeyCode::Esc => self.confirm = false,
                KeyCode::Enter => {
                    self.confirm = false;
                    let settings = self.settings.clone();
                    let profile = settings.profiles[self.selected].clone();
                    let store = self.store.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.job = Some(rx);
                    std::thread::spawn(move || {
                        let result = store
                            .remove_profile(&settings, &profile.id)
                            .map(|_| "AI profile removed".into())
                            .map_err(|e| e.to_string());
                        let _ = tx.send(result);
                    });
                    self.message = "Removing AI profile…".into();
                }
                _ => (),
            }
            return true;
        }
        if let Some(input) = &mut self.skill_import {
            match key.code {
                KeyCode::Esc => {
                    self.skill_import = None;
                }
                KeyCode::Enter => {
                    let path = input.value.clone();
                    match self.install_skill(&path) {
                        Ok(()) => {
                            self.skill_import = None;
                            self.error = false;
                        }
                        Err(error) => self.fail(error),
                    }
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    *input = Input::default()
                }
                code if input.value.len() < 2048 || !matches!(code, KeyCode::Char(_)) => {
                    input.key(code)
                }
                _ => (),
            }
            return true;
        }
        if let Some((id, approved)) = &mut self.skill_remove {
            match key.code {
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                    *approved = !*approved
                }
                KeyCode::Esc => {
                    self.skill_remove = None;
                }
                KeyCode::Enter => {
                    let id = id.clone();
                    let approved = *approved;
                    self.skill_remove = None;
                    if approved {
                        let result = self
                            .skills
                            .as_mut()
                            .context("Reload AI skills first")
                            .and_then(|c| c.remove(&id));
                        match result {
                            Ok(_) => {
                                self.skill_selected = self.skill_selected.min(
                                    self.skills
                                        .as_ref()
                                        .map_or(0, |c| c.list().len().saturating_sub(1)),
                                );
                                self.skill_scroll = 0;
                                self.error = false;
                                self.message = format!("Removed AI skill {id}");
                            }
                            Err(error) => self.fail(error),
                        }
                    }
                }
                _ => (),
            }
            return true;
        }
        if let Some(d) = &mut self.draft {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
                self.action(Command::Save);
                return true;
            }
            match key.code {
                KeyCode::Esc if d.typing => d.typing = false,
                KeyCode::Esc => self.action(Command::Cancel),
                KeyCode::Tab => {
                    d.field = (d.field + 1) % LABELS.len();
                    d.typing = false;
                }
                KeyCode::BackTab => {
                    d.field = (d.field + LABELS.len() - 1) % LABELS.len();
                    d.typing = false;
                }
                KeyCode::Char('u') if d.typing && key.modifiers.contains(KeyModifiers::CONTROL) => {
                    d.inputs[d.field] = Input::default()
                }
                KeyCode::Enter if d.typing => d.typing = false,
                c if d.typing => {
                    if d.inputs[d.field].value.len() < 2048 || !matches!(c, KeyCode::Char(_)) {
                        d.inputs[d.field].key(c);
                    }
                }
                KeyCode::Down => d.field = (d.field + 1) % LABELS.len(),
                KeyCode::Up => d.field = (d.field + LABELS.len() - 1) % LABELS.len(),
                KeyCode::Enter | KeyCode::Right | KeyCode::Char(' ') => d.cycle(false),
                KeyCode::Left => d.cycle(true),
                _ => (),
            }
            return true;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            self.sidebar_focus = !self.sidebar_focus;
            return true;
        }
        if self.sidebar_focus {
            match key.code {
                KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => {
                    let at = Section::ALL
                        .iter()
                        .position(|s| *s == self.section)
                        .unwrap_or(0);
                    let next = match key.code {
                        KeyCode::Up => at.saturating_sub(1),
                        KeyCode::Down => (at + 1).min(Section::ALL.len() - 1),
                        KeyCode::Home => 0,
                        _ => Section::ALL.len() - 1,
                    };
                    self.action(Command::Section(Section::ALL[next]));
                }
                KeyCode::Enter | KeyCode::Right => self.sidebar_focus = false,
                _ => {}
            }
            if matches!(
                key.code,
                KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Home
                    | KeyCode::End
                    | KeyCode::Enter
                    | KeyCode::Right
            ) {
                return true;
            }
        } else if matches!(key.code, KeyCode::Left | KeyCode::Esc) {
            self.sidebar_focus = true;
            return true;
        }
        if self.section == Section::Shortcuts {
            return if self.sidebar_focus {
                false
            } else {
                self.shortcuts.key(key)
            };
        }
        if key.code == KeyCode::Char('s') {
            self.action(Command::Skills);
            return true;
        }
        if self.section == Section::Skills {
            match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => self.action(Command::SkillToggle),
                KeyCode::Char('i') => self.action(Command::SkillInstall),
                KeyCode::Char('d') => self.action(Command::SkillRemove),
                KeyCode::Char('r') => self.action(Command::Reload),
                KeyCode::Down => {
                    self.action(Command::SkillSelect(self.skill_selected.saturating_add(1)))
                }
                KeyCode::Up => {
                    self.action(Command::SkillSelect(self.skill_selected.saturating_sub(1)))
                }
                KeyCode::PageDown => self.skill_scroll = self.skill_scroll.saturating_add(8),
                KeyCode::PageUp => self.skill_scroll = self.skill_scroll.saturating_sub(8),
                KeyCode::Home => self.action(Command::SkillSelect(0)),
                KeyCode::End => self.action(Command::SkillSelect(usize::MAX)),
                _ => return false,
            }
            return true;
        }
        match key.code {
            KeyCode::Char('n') => self.action(Command::New),
            KeyCode::Char('e') | KeyCode::Enter => self.action(Command::Edit),
            KeyCode::Char('u') => self.action(Command::Default),
            KeyCode::Char('d') => self.action(Command::Remove),
            KeyCode::Char('k') => self.action(Command::KeySet),
            KeyCode::Char('D') => self.action(Command::KeyClear),
            KeyCode::Char('c') => self.action(Command::Check),
            KeyCode::Char('r') => self.action(Command::Reload),
            KeyCode::Down => {
                self.selected =
                    (self.selected + 1).min(self.settings.profiles.len().saturating_sub(1))
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            _ => return false,
        }
        true
    }
    pub fn hint(&self) -> &'static str {
        if self.section == Section::Android && !self.sidebar_focus {
            return self.android.hint();
        }
        if self.section == Section::Shortcuts && self.shortcuts.capture.is_some() {
            return "press key combination  enter save  esc cancel";
        }
        if self.section == Section::Shortcuts && self.shortcuts.reset_all.is_some() {
            return "←→ choose  enter confirm  esc cancel";
        }
        if self.section == Section::Shortcuts && self.shortcuts.search.is_some() {
            return "live filter  enter done  esc done";
        }
        if self.section == Section::Shortcuts && !self.sidebar_focus {
            return "/ find  e/enter change  r reset selected  R reset all  l reload  tab settings";
        }
        if self.skill_import.is_some() {
            "Local skill JSON path · enter install  ctrl+u clear  esc cancel"
        } else if self.skill_remove.is_some() {
            "←→ choose  enter confirm  esc cancel"
        } else if self.secret.is_some() {
            "API key hidden · enter save  ctrl+u clear  esc cancel"
        } else if self.confirm {
            "enter remove profile  esc cancel"
        } else if self.draft.as_ref().is_some_and(|d| d.typing) {
            "enter done  tab next  ctrl+s save  esc stop editing"
        } else if self.draft.is_some() {
            "↑↓/tab field  enter edit/cycle  ctrl+s save  esc cancel"
        } else if self.sidebar_focus {
            "↑↓ settings section  enter/tab content  s switch section  m menu"
        } else if self.section == Section::Skills {
            "tab settings  ↑↓ skill  space enable/disable  i install  d remove  PgUp/PgDn details  r reload  s profiles"
        } else {
            "tab settings  n new  e edit  u default  k key  c check  d remove  s skills  m menu"
        }
    }
}

impl State {
    pub(crate) fn shortcut_context(&self) -> Option<(crate::shortcuts::Context, bool)> {
        if self.section == Section::Android {
            return if self.android.modal() {
                None
            } else {
                Some((
                    crate::shortcuts::Context::AndroidDevice,
                    self.android.busy(),
                ))
            };
        }
        if self.secret.is_some()
            || self.confirm
            || self.skill_import.is_some()
            || self.skill_remove.is_some()
            || self.shortcuts.modal()
        {
            return None;
        }
        if self.draft.is_some() {
            return Some((crate::shortcuts::Context::ProfileEdit, true));
        }
        Some((
            match self.section {
                Section::Profiles => crate::shortcuts::Context::Profiles,
                Section::Skills => crate::shortcuts::Context::Skills,
                Section::Shortcuts => crate::shortcuts::Context::Shortcuts,
                Section::Android => crate::shortcuts::Context::AndroidDevice,
            },
            self.draft.is_some(),
        ))
    }
}

#[cfg(test)]
mod execution_mode_tests {
    use super::*;
    #[test]
    fn execution_mode_defaults_to_ask_and_saves_separately_from_access() {
        let mut draft = Draft::new(
            Profile::new("Fixture".into(), ai::Provider::Ollama, "test".into()),
            false,
        );
        draft.field = 12;
        draft.cycle(false);
        assert_eq!(draft.profile().unwrap().execution, ai::ExecutionMode::Auto);
        draft.field = 10;
        for _ in 0..4 {
            draft.cycle(false);
            draft.cycle(true);
        }
        assert_eq!(draft.profile().unwrap().execution, ai::ExecutionMode::Auto);
        let mut old = serde_json::to_value(&draft.profile).unwrap();
        old.as_object_mut().unwrap().remove("execution");
        let restored: Profile = serde_json::from_value(old).unwrap();
        assert_eq!(restored.execution, ai::ExecutionMode::Ask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use ratatui::{Terminal, backend::TestBackend};
    fn app() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let app = App::new(Store {
            index: temp.path().join("projects.json"),
            default_root: temp.path().join("projects"),
        });
        (temp, app)
    }
    fn key(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    fn text(terminal: &Terminal<TestBackend>) -> String {
        let b = terminal.backend().buffer();
        (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    #[test]
    fn settings_without_a_project_roundtrips_and_preserves_literal_input() {
        let (_temp, mut app) = app();
        key(&mut app, KeyCode::Char('s'));
        assert_eq!(app.page, crate::app::SETTINGS);
        app.act(Action::Settings(Command::New));
        app.paste("Local Qwen");
        key(&mut app, KeyCode::Enter);
        app.settings.draft.as_mut().unwrap().field = 1;
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter); // Ollama
        app.settings.draft.as_mut().unwrap().field = 2;
        key(&mut app, KeyCode::Enter);
        app.paste("qwen3:8b");
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(app.settings.draft.is_none(), "{}", app.settings.message);
        assert!(app.settings.store.path.exists());
        assert_eq!(
            app.settings.settings.profiles[0].provider,
            ai::Provider::Ollama
        );
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let shown = text(&terminal);
        assert!(shown.contains("[Settings]") && shown.contains("Local Qwen"));
        key(&mut app, KeyCode::Char('e')); // model field defaults to selection
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Char('/'));
        key(&mut app, KeyCode::Char('?'));
        key(&mut app, KeyCode::Char('m'));
        assert!(app.search.is_none() && app.menu.is_none());
        assert!(
            app.settings.draft.as_ref().unwrap().inputs[2]
                .value
                .ends_with("/?m")
        );
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Esc);
        assert!(app.settings.draft.is_none());
        assert_eq!(
            app.settings.store.load().unwrap().profiles[0].model,
            "qwen3:8b"
        );
    }
    #[test]
    fn hidden_keys_never_render_and_cancel_without_persisting() {
        let (_temp, mut app) = app();
        app.act(Action::Page(crate::app::SETTINGS));
        let mut p = Profile::new("Cloud".into(), ai::Provider::Openai, "user-model".into());
        p.credential = Credential::Keychain;
        app.settings.settings.upsert(p).unwrap();
        app.settings.settings = app.settings.store.save(&app.settings.settings).unwrap();
        app.settings.action(Command::KeySet);
        app.paste("do-not-render-this-key");
        assert_eq!(
            app.settings.secret.as_ref().unwrap().profile.id,
            app.settings.settings.profiles[0].id
        );
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(text(&terminal).contains("[hidden]"));
        assert!(!text(&terminal).contains("do-not-render"));
        key(&mut app, KeyCode::Esc);
        assert!(app.settings.secret.is_none());
        assert!(
            !std::fs::read_to_string(&app.settings.store.path)
                .unwrap()
                .contains("do-not-render")
        );
    }
    #[test]
    fn task_skills_can_be_managed_without_a_project_or_provider() {
        let (_temp, mut app) = app();
        app.act(Action::Page(crate::app::SETTINGS));
        key(&mut app, KeyCode::Char('s'));
        assert!(app.settings.section == Section::Skills);
        let entry = app.settings.selected_skill().unwrap();
        assert!(entry.built_in && entry.enabled);
        key(&mut app, KeyCode::Char(' '));
        assert!(
            !ai::skill_catalog(&app.settings.store)
                .unwrap()
                .show(&entry.skill.id)
                .unwrap()
                .enabled
        );
        key(&mut app, KeyCode::Char('d'));
        assert!(app.settings.error);
        assert!(app.settings.skill_remove.is_none());
        key(&mut app, KeyCode::Char('r'));
        assert!(!app.settings.selected_skill().unwrap().enabled);
        for (width, height) in [(64, 23), (80, 24), (120, 35)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let shown = text(&terminal);
            assert!(shown.contains("Settings") && shown.contains("Skill details"));
        }
        key(&mut app, KeyCode::Enter);
        assert!(
            ai::skill_catalog(&app.settings.store)
                .unwrap()
                .show(&entry.skill.id)
                .unwrap()
                .enabled
        );
        key(&mut app, KeyCode::Char('s'));
        assert!(app.settings.section != Section::Skills);
    }

    #[test]
    fn left_sidebar_selects_sections_and_keeps_navigation_separate_from_content() {
        let (_temp, mut app) = app();
        app.act(Action::Page(crate::app::SETTINGS));
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let profile = app
            .hits
            .iter()
            .find(|(_, a)| matches!(a, Action::Settings(Command::Section(Section::Profiles))))
            .unwrap()
            .0;
        let skills = app
            .hits
            .iter()
            .find(|(_, a)| matches!(a, Action::Settings(Command::Section(Section::Skills))))
            .unwrap()
            .0;
        assert_eq!(profile.x, skills.x);
        assert!(skills.y > profile.y && profile.width < 24);
        assert!(text(&terminal).contains("AI Profiles"));
        assert!(app.settings.sidebar_focus);
        key(&mut app, KeyCode::Down);
        assert!(app.settings.section == Section::Skills && app.settings.sidebar_focus);
        let before = app.settings.selected_skill().unwrap();
        key(&mut app, KeyCode::Enter);
        assert!(!app.settings.sidebar_focus);
        assert_eq!(
            app.settings.selected_skill().unwrap().enabled,
            before.enabled
        );
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Up);
        assert!(app.settings.section != Section::Skills && app.settings.sidebar_focus);
        app.settings.action(Command::New);
        key(&mut app, KeyCode::Char('s'));
        assert!(app.settings.draft.is_some() && app.settings.section != Section::Skills);
    }

    #[test]
    fn local_skill_install_and_removal_preserve_modal_input_and_default_to_cancel() {
        let (temp, mut app) = app();
        app.act(Action::Page(crate::app::SETTINGS));
        key(&mut app, KeyCode::Char('s'));
        let file = temp.path().join("custom skill.json");
        std::fs::write(
            &file,
            serde_json::to_vec(&ai::skills::Skill {
                version: 1,
                id: "fixture-review".into(),
                name: "Fixture review".into(),
                description: "Read source using the existing API".into(),
                instructions: "Inspect source without executing anything.".into(),
                tools: vec!["read_file".into()],
            })
            .unwrap(),
        )
        .unwrap();
        key(&mut app, KeyCode::Char('i'));
        app.paste(&file.to_string_lossy());
        assert!(app.settings.skill_import.is_some());
        key(&mut app, KeyCode::Enter);
        assert!(
            app.settings.skill_import.is_none(),
            "{}",
            app.settings.message
        );
        assert_eq!(
            app.settings.selected_skill().unwrap().skill.id,
            "fixture-review"
        );
        key(&mut app, KeyCode::Char('d'));
        assert!(matches!(app.settings.skill_remove, Some((_, false))));
        key(&mut app, KeyCode::Enter);
        assert!(
            ai::skill_catalog(&app.settings.store)
                .unwrap()
                .show("fixture-review")
                .is_ok()
        );
        key(&mut app, KeyCode::Char('d'));
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Enter);
        assert!(
            ai::skill_catalog(&app.settings.store)
                .unwrap()
                .show("fixture-review")
                .is_err()
        );
        key(&mut app, KeyCode::Char('i'));
        for code in ['m', 's', '?'] {
            key(&mut app, KeyCode::Char(code));
        }
        assert_eq!(app.settings.skill_import.as_ref().unwrap().value, "ms?");
        assert!(app.menu.is_none() && app.search.is_none());
        key(&mut app, KeyCode::Esc);
        assert!(app.settings.skill_import.is_none());
    }

    #[test]
    fn menu_reaches_settings_and_layout_fits_small_terminals() {
        let (_temp, mut app) = app();
        app.act(Action::Page(crate::app::SETTINGS));
        key(&mut app, KeyCode::Char('m'));
        key(&mut app, KeyCode::End);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.page, crate::app::SETTINGS);
        for (w, h) in [(64, 23), (80, 24), (120, 35)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            assert!(text(&terminal).contains("Settings"));
        }
    }
}

#[cfg(all(test, feature = "ai-opencode", feature = "ai-model-api"))]
mod agent_tests {
    use super::*;
    #[test]
    fn settings_select_external_agent_without_api_credentials_and_restore_direct_backend() {
        let mut draft = Draft::new(
            Profile::new("Agent".into(), ai::Provider::Openai, "old-model".into()),
            false,
        );
        draft.field = 1;
        for _ in 0..4 {
            draft.cycle(false);
        }
        assert_eq!(draft.profile.backend, ai::BackendKind::Opencode);
        assert_eq!(draft.label(3), "Executable");
        assert_eq!(draft.value(4), "Managed by OpenCode");
        draft.inputs[2] = Input::new("opencode/model-free".into());
        draft.inputs[3] = Input::new("/opt/tools/opencode".into());
        let profile = draft.profile().unwrap();
        assert_eq!(profile.executable, "/opt/tools/opencode");
        assert_eq!(profile.credential, Credential::None);
        draft.cycle(false);
        assert_eq!(draft.profile.backend, ai::BackendKind::ModelApi);
        assert_eq!(draft.profile.provider, ai::Provider::Openai);
        assert!(matches!(
            draft.profile.credential,
            Credential::Environment { .. }
        ));
        assert_eq!(draft.label(3), "Endpoint");
    }
}
