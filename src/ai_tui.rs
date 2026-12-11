mod commands;
mod questions;
use crate::markdown;
mod view;
use crate::ui::{ACCENT, MUTED};
use crate::{
    ai,
    api::Workspace,
    app::{Action, App},
    input::Input,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::Line,
};
use std::{path::PathBuf, time::Instant};
pub use view::draw;
#[derive(Clone, Copy)]
pub enum Command {
    Toggle,
    Focus,
    Prompt,
    History,
    Send,
    Cancel,
    New,
    Copy,
    ToggleTools,
    ClearSelection,
    Scroll(i16),
    Complete(usize),
    QuestionPick(u64, usize),
    QuestionText(u64),
}
pub struct State {
    pub visible: bool,
    pub focused: bool,
    pub input: Input,
    profile: Option<String>,
    execution: Option<ai::ExecutionMode>,
    profile_execution: ai::ExecutionMode,
    running_execution: ai::ExecutionMode,
    model_label: String,
    models: Vec<commands::Model>,
    pocs: Vec<crate::poc::Summary>,
    command_selected: usize,
    command_dismissed: bool,
    markdown: markdown::Cache,
    pub run: Option<ai::Run>,
    pub selection: Option<ai::Selection>,
    pub conversation: ai::Conversation,
    pub task: ai::skills::TaskKind,
    pub skills: Vec<String>,
    pub tasks: Vec<ai::ProgressTask>,
    pub plan: Vec<ai::TaskStep>,
    pub transcript: String,
    pub answer: String,
    pub status: String,
    pub label: String,
    pub scroll: usize,
    pub follow: bool,
    pub history_focus: bool,
    pub tools: bool,
    pub area: Rect,
    pub pending_question: Option<ai::Question>,
    questions: questions::State,
    question_at: Option<Instant>,
    pub dynamic_changes: Vec<String>,
    pub dynamic_output: Vec<(String, u64, crate::dynamic::session::Event)>,
    pub annotation_changes: Vec<(String, PathBuf)>,
    pub rename_changes: Vec<(String, crate::renames::Change)>,
    started_at: Option<Instant>,
    timeout_seconds: u32,
    bound: Option<(PathBuf, Option<String>)>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            visible: false,
            focused: false,
            input: Input::default(),
            profile: None,
            execution: None,
            profile_execution: Default::default(),
            running_execution: Default::default(),
            model_label: "Configure a model in Settings".into(),
            models: vec![],
            pocs: vec![],
            command_selected: 0,
            command_dismissed: false,
            markdown: Default::default(),
            run: None,
            selection: None,
            conversation: ai::Conversation::default(),
            task: Default::default(),
            skills: Vec::new(),
            tasks: Vec::new(),
            plan: Vec::new(),
            transcript: String::new(),
            answer: String::new(),
            status: "Enter a question about this project".into(),
            label: "AI".into(),
            scroll: 0,
            follow: true,
            history_focus: false,
            tools: true,
            area: Rect::default(),
            bound: None,
            started_at: None,
            timeout_seconds: 0,
            pending_question: None,
            questions: Default::default(),
            question_at: None,
            dynamic_changes: Vec::new(),
            dynamic_output: Vec::new(),
            annotation_changes: Vec::new(),
            rename_changes: Vec::new(),
        }
    }
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
impl State {
    fn clock(&self) -> Option<String> {
        let started = self.started_at?;
        let elapsed = self
            .question_at
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(started)
            .as_secs();
        (self.timeout_seconds > 0).then(|| {
            format!(
                "{:02}:{:02} / {:02}:{:02}",
                elapsed / 60,
                elapsed % 60,
                self.timeout_seconds / 60,
                self.timeout_seconds % 60
            )
        })
    }
    fn fail(&mut self, error: String) {
        self.started_at = None;
        self.status = if error.starts_with("AI task exceeded its ") {
            format!(
                "Timed out after {}s · increase Timeout in Settings",
                self.timeout_seconds
            )
        } else {
            error.clone()
        };
        self.transcript
            .push_str(&format!("\n[{}]\n", clean(&error)));
        self.follow = true;
    }
    pub fn stop(&mut self) {
        if let Some(run) = &self.run {
            run.cancel();
            self.status = "Cancelling AI task…".into();
        }
    }
    pub fn reset(&mut self) {
        self.stop();
        self.run = None;
        self.started_at = None;
        self.timeout_seconds = 0;
        self.conversation = ai::Conversation::default();
        self.task = Default::default();
        self.skills.clear();
        self.transcript.clear();
        self.markdown = Default::default();
        self.command_selected = 0;
        self.command_dismissed = false;
        self.tasks.clear();
        self.plan.clear();
        self.answer.clear();
        self.selection = None;
        self.annotation_changes.clear();
        self.rename_changes.clear();
        self.pending_question = None;
        self.questions = Default::default();
        self.question_at = None;
        self.dynamic_changes.clear();
        self.dynamic_output.clear();
        self.scroll = 0;
        self.follow = true;
        self.status = "New conversation".into();
    }
    pub(crate) fn close_project(&mut self) {
        self.reset();
        self.visible = false;
        self.focused = false;
        self.history_focus = false;
        self.input = Input::default();
        self.area = Rect::default();
        self.label = "AI".into();
        self.bound = None;
        self.execution = None;
        self.pocs.clear();
    }
    pub fn bind(&mut self, project: PathBuf, package: Option<String>) {
        let next = Some((project, package));
        if self.bound != next {
            self.reset();
            self.label = "AI".into();
            self.bound = next;
        }
    }
    pub fn poll(&mut self) {
        let Some(run) = &mut self.run else {
            return;
        };
        let (events, result) = run.poll();
        for event in events {
            match event {
                ai::Event::Started {
                    profile,
                    model,
                    project,
                    timeout_seconds,
                    ..
                } => {
                    self.started_at = Some(Instant::now());
                    self.timeout_seconds = timeout_seconds;
                    self.label = format!("AI · {project} · {profile}");
                    self.status = format!("{model} · reading project context");
                }
                ai::Event::Text { delta } => {
                    let delta = clean(&delta);
                    self.transcript.push_str(&delta);
                    self.answer.push_str(&delta);
                }
                ai::Event::Progress { task } => self.progress(task),
                ai::Event::Plan { steps } => {
                    self.plan = steps;
                }
                ai::Event::Tool { name, status } => self.status = format!("{name} · {status}"),
                ai::Event::Status { message } => self.status = message,
                ai::Event::AnnotationSaved { package, file, .. } => {
                    self.annotation_changes.push((package, file))
                }
                ai::Event::SourceRenamed { package, change } => {
                    self.rename_changes.push((package, change))
                }
                ai::Event::Question { question } => {
                    self.transcript.push_str(&format!(
                        "\n\n### AI question\n\n{}\n\n",
                        clean(&question.prompt)
                    ));
                    self.questions.open(&question);
                    self.status = "Choose an answer · PgUp/PgDn reviews details".into();
                    self.pending_question = Some(question);
                    self.question_at = Some(Instant::now());
                    self.visible = true;
                    self.focused = true;
                    self.history_focus = false;
                    self.input = Input::default();
                    self.follow = true;
                }
                ai::Event::PocChanged { notebook_id } => {
                    self.status = format!("Saved PoC {notebook_id}");
                }
                ai::Event::PocOutput {
                    notebook_id,
                    cell_id,
                    event,
                } => {
                    self.transcript.push_str(&format!(
                        "\nPoC {notebook_id} · cell {cell_id} · {}\n",
                        clean(&event.message)
                    ));
                }
                ai::Event::DynamicSaved { package, .. } => self.dynamic_changes.push(package),
                ai::Event::DynamicOutput {
                    package,
                    tab_id,
                    event,
                } => {
                    self.transcript.push_str(&format!(
                        "\nFrida · {} · {}\n",
                        clean(&event.kind),
                        clean(&event.message)
                    ));
                    self.dynamic_output.push((package, tab_id, event));
                }
                ai::Event::Usage {
                    input_tokens,
                    output_tokens,
                } => self.status = format!("Tokens: {input_tokens} in · {output_tokens} out"),
                ai::Event::Finished { .. } => (),
            }
        }
        if let Some(result) = result {
            self.run = None;
            self.pending_question = None;
            self.question_at = None;
            self.started_at = None;
            match result {
                Ok(outcome) => {
                    self.status = if outcome.task == ai::skills::TaskKind::Analyze {
                        outcome
                            .diagnostics
                            .annotation_status(outcome.annotations_enabled)
                    } else {
                        "Answer complete".into()
                    };
                    if outcome.history.is_some() {
                        self.status.push_str(" · conversation saved");
                    }
                    self.conversation = outcome.conversation;
                }
                Err(error) => {
                    for task in &mut self.tasks {
                        if task.status == ai::TaskStatus::InProgress {
                            task.status = ai::TaskStatus::Failed;
                        }
                    }
                    for step in &mut self.plan {
                        if step.status == ai::TaskStatus::InProgress {
                            step.status = ai::TaskStatus::Failed;
                        }
                    }
                    self.fail(error);
                }
            }
        }
        if self.transcript.len() > 2 * 1024 * 1024 {
            let mut start = self.transcript.len() - 1024 * 1024;
            while !self.transcript.is_char_boundary(start) {
                start += 1;
            }
            self.transcript.drain(..start);
        }
    }
    fn progress(&mut self, mut task: ai::ProgressTask) {
        task.title = clean(&task.title);
        if let Some(existing) = self.tasks.iter_mut().find(|p| p.id == task.id) {
            *existing = task.clone();
        } else {
            if self.tasks.len() >= 80 {
                self.tasks.remove(0);
            }
            self.tasks.push(task.clone());
        }
        self.status = format!("{} {}", task.status.symbol(), task.title);
    }
    fn task_lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![];
        if !self.plan.is_empty() {
            let done = self
                .plan
                .iter()
                .filter(|s| s.status == ai::TaskStatus::Completed)
                .count();
            let filled = done * 10 / self.plan.len();
            lines.push(Line::styled(
                format!(
                    "Tasks {done}/{}  {}{}",
                    self.plan.len(),
                    "━".repeat(filled),
                    "─".repeat(10 - filled)
                ),
                Style::default().fg(ACCENT),
            ));
            let active = self
                .plan
                .iter()
                .position(|s| s.status == ai::TaskStatus::InProgress)
                .unwrap_or(self.plan.len().saturating_sub(1));
            for step in self.plan.iter().skip(active.saturating_sub(1)).take(2) {
                lines.push(self.progress_line(&step.title, &step.status));
            }
        }
        for task in self.tasks.iter().skip(self.tasks.len().saturating_sub(3)) {
            lines.push(self.progress_line(&task.title, &task.status));
        }
        if self.run.is_some()
            && !self
                .tasks
                .iter()
                .any(|t| t.status == ai::TaskStatus::InProgress)
        {
            lines.push(Line::styled(
                format!(
                    "{} {}",
                    self.spinner(),
                    if self.pending_question.is_some() {
                        "Waiting for your answer"
                    } else if self.answer.is_empty() {
                        "Thinking / preparing tools"
                    } else {
                        "Writing response"
                    }
                ),
                Style::default().fg(ACCENT),
            ));
        }
        lines
    }
    fn spinner(&self) -> &'static str {
        const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        if self.pending_question.is_some() {
            return "◇";
        }
        FRAMES[self.started_at.map_or(0, |t| {
            (t.elapsed().as_millis() / 90) as usize % FRAMES.len()
        })]
    }
    fn progress_line(&self, title: &str, status: &ai::TaskStatus) -> Line<'static> {
        let symbol = if *status == ai::TaskStatus::InProgress && self.run.is_some() {
            self.spinner()
        } else {
            status.symbol()
        };
        Line::styled(
            format!("{symbol} {}", clean(title)),
            Style::default().fg(match status {
                ai::TaskStatus::InProgress => ACCENT,
                ai::TaskStatus::Failed => Color::Rgb(255, 112, 112),
                _ => MUTED,
            }),
        )
    }
    pub fn key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('c' | 'x') => Some(Command::Cancel),
                KeyCode::Char('l') => Some(Command::New),
                KeyCode::Char('u') => {
                    if self.pending_question.is_some() && self.questions.text_mode {
                        self.questions.input = Input::default();
                    } else {
                        self.input = Input::default();
                    }
                    self.command_dismissed = false;
                    self.command_selected = 0;
                    None
                }
                _ => None,
            };
        }
        if let Some(question) = &self.pending_question {
            return self.questions.key(question, key, &mut self.input);
        }
        if !self.history_focus {
            let suggestions = self.suggestions();
            if !suggestions.is_empty() {
                self.command_selected = self.command_selected.min(suggestions.len() - 1);
                match key.code {
                    KeyCode::Up => {
                        self.command_selected = self.command_selected.saturating_sub(1);
                        return None;
                    }
                    KeyCode::Down => {
                        self.command_selected =
                            (self.command_selected + 1).min(suggestions.len() - 1);
                        return None;
                    }
                    KeyCode::Tab => {
                        self.complete(self.command_selected);
                        return None;
                    }
                    KeyCode::Enter
                        if self.input.value.trim() != suggestions[self.command_selected].insert =>
                    {
                        self.complete(self.command_selected);
                        return None;
                    }
                    KeyCode::Esc => {
                        self.command_dismissed = true;
                        return None;
                    }
                    _ => (),
                }
            }
        }
        match key.code {
            KeyCode::Esc => {
                self.focused = false;
                None
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.history_focus = !self.history_focus;
                None
            }
            KeyCode::Enter if !self.history_focus => Some(Command::Send),
            KeyCode::PageUp => Some(Command::Scroll(-10)),
            KeyCode::PageDown => Some(Command::Scroll(10)),
            KeyCode::Up if self.history_focus => Some(Command::Scroll(-1)),
            KeyCode::Down if self.history_focus => Some(Command::Scroll(1)),
            KeyCode::End if self.history_focus => {
                self.follow = true;
                None
            }
            KeyCode::Char('y') if self.history_focus => Some(Command::Copy),
            KeyCode::Char('t') if self.history_focus => Some(Command::ToggleTools),
            KeyCode::Char('d') if self.history_focus => Some(Command::ClearSelection),
            code if !self.history_focus => {
                if self.input.value.len() < 16380 || !matches!(code, KeyCode::Char(_)) {
                    self.input.key(code);
                    self.command_dismissed = false;
                    self.command_selected = 0;
                }
                None
            }
            _ => None,
        }
    }
    pub fn paste(&mut self, text: &str) {
        if let Some(question) = &self.pending_question {
            self.questions.paste(question, text, &mut self.input);
            return;
        }
        if !self.history_focus && self.input.value.len() + text.len() <= 16384 {
            self.input.insert(text);
            self.command_dismissed = false;
            self.command_selected = 0;
        }
    }
    pub fn hint(&self) -> &'static str {
        if self.pending_question.is_some() && self.questions.command_mode {
            return "AI · /exit end session  /cancel stop task  enter run  esc back";
        }
        if self
            .pending_question
            .as_ref()
            .is_some_and(|q| q.kind == ai::QuestionKind::Approval)
        {
            "AI · ←→/tab choose  enter confirm  esc No  PgUp/PgDn details  ctrl+x stop"
        } else if self.pending_question.is_some() {
            "AI · ↑↓ choose  enter answer  tab write  PgUp/PgDn details  esc skip  ctrl+x stop"
        } else if !self.suggestions().is_empty() {
            "AI · ↑↓ commands  tab/enter complete  enter run  esc dismiss"
        } else if self.history_focus {
            "AI · tab prompt  ↑↓ scroll  y copy  t tools  d detach  esc page"
        } else {
            "AI · / commands  enter send  tab answer  ctrl+x stop  ctrl+l new  esc page"
        }
    }
}
impl App {
    pub(crate) fn ai_action(&mut self, command: Command) {
        if self.settings.secret_input() {
            self.message = "Finish or cancel API key entry first".into();
            return;
        }
        if !self.has_project_context() && !matches!(command, Command::Cancel) {
            self.ai.close_project();
            self.message = "Open a project to use AI".into();
            return;
        }
        if matches!(command, Command::Toggle | Command::Prompt | Command::Focus)
            && let Err(error) = self.ai_models()
        {
            self.ai.status = error.to_string();
        }
        if matches!(command, Command::Toggle | Command::Prompt | Command::Focus)
            && let Err(error) = self.ai_pocs()
        {
            self.ai.status = error.to_string();
        }
        match command {
            Command::QuestionPick(id, index) => {
                self.ai.focused = true;
                if let Err(error) = self.ai_question_pick(id, index) {
                    self.ai.status = error.to_string();
                    self.ai.questions.error = Some(error.to_string());
                }
            }
            Command::QuestionText(id) => {
                self.ai.focused = true;
                if let Err(error) = self.ai_question_text(id) {
                    self.ai.status = error.to_string();
                    self.ai.questions.error = Some(error.to_string());
                }
            }
            Command::Complete(index) => {
                self.ai.complete(index);
                self.ai.focused = true;
                self.ai.history_focus = false;
            }
            Command::Toggle => {
                self.ai.visible = !self.ai.visible;
                self.ai.focused = self.ai.visible;
            }
            Command::Prompt => {
                self.ai.visible = true;
                self.ai.focused = true;
                self.ai.history_focus = false;
            }
            Command::History => {
                self.ai.visible = true;
                self.ai.focused = true;
                self.ai.history_focus = true;
            }
            Command::Focus => {
                self.ai.visible = true;
                self.ai.focused = !self.ai.focused;
            }
            Command::Cancel => self.ai.stop(),
            Command::New => self.ai.reset(),
            Command::ToggleTools => {
                if self.ai.run.is_none() {
                    self.ai.tools = !self.ai.tools;
                    self.ai.status = format!(
                        "Project tools {}",
                        if self.ai.tools { "enabled" } else { "disabled" }
                    );
                }
            }
            Command::ClearSelection => {
                if self.ai.run.is_none() {
                    self.ai.selection = None;
                    self.ai.status = "Selection detached".into();
                }
            }
            Command::Scroll(amount) if self.ai.pending_question.is_some() => {
                self.ai.questions.scroll = self
                    .ai
                    .questions
                    .scroll
                    .saturating_add_signed(amount as isize);
            }
            Command::Scroll(amount) => {
                self.ai.history_focus = true;
                self.ai.follow = false;
                self.ai.scroll = self.ai.scroll.saturating_add_signed(amount as isize);
            }
            Command::Copy => {
                let text = self.ai.answer.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                self.action_job = Some(rx);
                std::thread::spawn(move || {
                    let _ =
                        tx.send(crate::item_actions::copy(&text).unwrap_or_else(|e| e.to_string()));
                });
            }
            Command::Send => {
                if let Err(error) = self.ai_send() {
                    self.ai.status = error.to_string();
                    if self.ai.pending_question.is_some() {
                        self.ai.questions.error = Some(error.to_string());
                    }
                }
            }
        }
        if self.ai.focused {
            self.logcat.focused = false;
        }
    }
    pub(crate) fn ai_send(&mut self) -> Result<()> {
        if self.ai.input.value.trim() == "/exit" {
            return self.ai_slash(commands::Slash::Exit);
        }
        if self.ai.pending_question.is_some() {
            if self.ai.input.value.trim() == "/cancel" {
                self.ai.stop();
                return Ok(());
            }
            anyhow::bail!("Use the question choices or answer field; /exit ends the session");
        }
        if let Some(command) = commands::parse(self.ai.input.value.trim())? {
            return self.ai_slash(command);
        }
        let display = (self.ai.task != ai::skills::TaskKind::Chat).then(|| {
            format!(
                "{} · {}",
                self.ai.task.as_str(),
                self.ai
                    .selection
                    .as_ref()
                    .map(|s| s.file.display().to_string())
                    .unwrap_or_else(|| "project context".into())
            )
        });
        self.ai_start(
            self.ai.input.value.clone(),
            self.ai.task,
            self.ai.selection.clone(),
            display,
        )
    }
    pub(crate) fn ai_scan_vulnerabilities(&mut self, instructions: &str) -> Result<()> {
        ensure!(
            self.ai.run.is_none(),
            "Wait for or cancel the current AI task"
        );
        let ws = Workspace::with_store(self.store.clone());
        let project = self.current.as_ref().context("Open a project")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("Select an APK")?;
        let app = ws.application(project, Some(&apk.package))?;
        let mut context = ws.ai_vulnerability_context(&app)?;
        ensure!(
            instructions.len() <= 4096,
            "Additional instructions exceed 4 KiB"
        );
        if !instructions.is_empty() {
            context.prompt.push_str("\nAdditional instructions: ");
            context.prompt.push_str(instructions);
        }
        self.ai.tools = true;
        self.ai.skills.clear();
        self.ai.selection = None;
        self.ai_start(
            context.prompt,
            context.task,
            None,
            Some(format!("Vulnerability scan · {}", apk.package)),
        )?;
        self.ai.visible = true;
        self.ai.focused = true;
        self.logcat.focused = false;
        Ok(())
    }
    fn ai_start(
        &mut self,
        prompt: String,
        task: ai::skills::TaskKind,
        selection: Option<ai::Selection>,
        display: Option<String>,
    ) -> Result<()> {
        ensure!(
            self.ai.run.is_none(),
            "Wait for or cancel the current AI task"
        );
        ensure!(!prompt.trim().is_empty(), "Enter a question first");
        self.ai_models()?;
        let project = self
            .current
            .clone()
            .context("Open a project before asking AI")?;
        let package = project
            .apks
            .get(self.content.app)
            .map(|a| a.package.clone());

        ensure!(
            selection
                .as_ref()
                .is_none_or(|s| package.as_deref() == Some(&s.package)),
            "Attached code belongs to another APK; detach or select it again"
        );
        let skills = self.ai.skills.clone();
        self.ai.bind(project.path.clone(), package.clone());
        self.ai.skills = skills;
        let ws = Workspace::with_store(self.store.clone());
        let configured = ws.ai_settings().load()?;
        let execution = self
            .ai
            .execution
            .or_else(|| {
                self.ai
                    .profile
                    .as_deref()
                    .or(configured.active.as_deref())
                    .and_then(|id| configured.profile(id).ok())
                    .map(|p| p.execution)
            })
            .unwrap_or_default();
        let run = ws.ai_run(ai::Request {
            task,
            skills: self.ai.skills.clone(),
            device: self.device_override.clone(),
            project,
            package,
            profile: self.ai.profile.clone(),
            execution: Some(execution),
            prompt: prompt.clone(),
            selection: selection.clone(),
            conversation: self.ai.conversation.clone(),
            tools: self.ai.tools,
        })?;
        self.ai.running_execution = execution;
        self.ai.selection = selection;
        self.ai.task = ai::skills::TaskKind::Chat;
        self.ai.transcript.push_str(&format!(
            "\n\n### You\n\n{}\n\n### Assistant\n\n",
            clean(display.as_deref().unwrap_or(&prompt))
        ));
        self.ai.answer.clear();
        self.ai.tasks.clear();
        self.ai.plan.clear();
        self.ai.input = Input::default();
        self.ai.started_at = Some(Instant::now());
        self.ai.timeout_seconds = 0;
        self.ai.run = Some(run);
        self.ai.follow = true;
        self.ai.status = "Starting AI analysis…".into();
        Ok(())
    }
    pub(crate) fn ai_dynamic_selection(&mut self) {
        self.ai_dynamic_code(false);
    }
    pub(crate) fn ai_dynamic_poc(&mut self) {
        self.ai_dynamic_code(true);
    }
    fn ai_dynamic_code(&mut self, poc: bool) {
        let result = (|| -> Result<()> {
            ensure!(
                self.ai.run.is_none(),
                "Cancel or finish the current AI task first"
            );
            let project = self.current.as_ref().context("No project selected")?;
            let apk = project
                .apks
                .get(self.content.app)
                .context("No APK selected")?;
            let view = self
                .dynamic
                .visual
                .as_ref()
                .context("Select script code first")?;
            let (start, end) = view.selection().context("Select script code first")?;
            let code = self.dynamic.selected_text().context("Selection is empty")?;
            let tab = &self.dynamic.config.tabs[self.dynamic.config.active];
            let script = &tab.scripts[tab.selected_script];
            use sha2::{Digest, Sha256};
            let selection = ai::Selection {
                package: apk.package.clone(),
                file: PathBuf::from(format!("Dynamic/Scripts/{}/{}", tab.id, script.name)),
                start,
                end,
                source_hash: format!("{:x}", Sha256::digest(script.source.as_bytes())),
                code,
            };
            self.ai
                .bind(project.path.clone(), Some(apk.package.clone()));
            self.ai.selection = Some(selection);
            self.ai.visible = true;
            self.ai.focused = true;
            if poc {
                self.ai.tools = true;
            }
            self.ai.task = if poc {
                ai::skills::TaskKind::WritePoc
            } else {
                ai::skills::TaskKind::Analyze
            };
            self.ai.input = Input::new(if poc {
                "Write and SAVE a PoC from the selected Frida editor buffer. Preserve the selected script as an executable Frida cell. Save for review without executing it.".into()
            } else {
                "Explain this Frida code and review it for correctness. The selection is the current editor buffer.".into()
            });
            self.ai_send()
        })();
        if let Err(error) = result {
            self.message = error.to_string();
            self.ai.status = error.to_string();
        }
    }
    /// Use a whole-file context without changing the viewer's cursor or visual selection.
    fn ai_file_context(&self) -> Result<crate::api::AiPocContext> {
        let project = self.current.as_ref().context("No project selected")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("No APK selected")?;
        let path = self
            .content
            .opened
            .as_ref()
            .context("Open a source file first")?;
        let workspace = Workspace::with_store(self.store.clone());
        let app = workspace.application(project, Some(&apk.package))?;
        let context =
            workspace.ai_analysis_context(&app, path, crate::api::AiPocScope::File, "")?;
        ensure!(
            context.source_hash == crate::annotations::source_hash(&self.content.code),
            "Source changed on disk; reopen the file before analyzing it"
        );
        Ok(context)
    }
    pub(crate) fn ai_current_file(&mut self) {
        let result = (|| -> Result<()> {
            ensure!(
                self.ai.run.is_none(),
                "Cancel or finish the current AI task first"
            );
            let context = self.ai_file_context()?;
            let project = self.current.as_ref().unwrap();
            let package = project.apks[self.content.app].package.clone();
            self.ai.bind(project.path.clone(), Some(package));
            self.ai.task = context.task;
            self.ai.selection = context.selection;
            self.ai.visible = true;
            self.ai.focused = true;
            self.ai.input = Input::new(context.prompt);
            self.ai_send()
        })();
        if let Err(error) = result {
            self.message = error.to_string();
            self.ai.status = error.to_string();
        }
    }
    pub(crate) fn ai_selected_code(&mut self) {
        let result = (|| -> Result<()> {
            ensure!(
                self.ai.run.is_none(),
                "Cancel or finish the current AI task first"
            );
            let project = self.current.as_ref().context("No project selected")?;
            let apk = project
                .apks
                .get(self.content.app)
                .context("No APK selected")?;
            let (start, end) = self.content.selection().context("Select code first")?;
            let file = self
                .content
                .opened
                .as_ref()
                .context("Open a source file first")?;
            let ws = Workspace::with_store(self.store.clone());
            let app = ws.application(project, Some(&apk.package))?;
            let selection = ws.ai_selection(&app, file, start, end)?;
            // Do not substitute newer disk contents for the selection the user reviewed.
            ensure!(
                crate::annotations::quote(&self.content.code, start, end).as_deref()
                    == Some(selection.code.as_str()),
                "Source changed on disk; reopen it and select code again"
            );
            self.ai
                .bind(project.path.clone(), Some(apk.package.clone()));
            let context = ws.ai_analysis_context(
                &app,
                file,
                crate::api::AiPocScope::Selection { start, end },
                "",
            )?;
            self.ai.task = context.task;
            self.ai.selection = context.selection;
            self.ai.visible = true;
            self.ai.focused = true;
            self.ai.input = Input::new(context.prompt);
            self.ai_send()
        })();
        if let Err(e) = result {
            self.message = e.to_string();
            self.ai.status = e.to_string();
        }
    }
}

impl State {
    fn execution_mode(&self, _settings: &ai::Settings) -> ai::ExecutionMode {
        if self.run.is_some() {
            self.running_execution
        } else {
            self.execution.unwrap_or(self.profile_execution)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn current_file_analysis_includes_all_code_without_changing_viewer_selection() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("Whole file", &store.default_root, &[])
            .unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        let root = project.path.join("Android/com.fixture/Decompiler");
        std::fs::create_dir_all(root.join("sources")).unwrap();
        let path = root.join("sources/Main.java");
        let code = "class Main {\n    void first() {}\n    void last() {}\n}\n";
        std::fs::write(&path, code).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = crate::app::Screen::Workspace;
        app.page = 1;
        app.content.root = root;
        app.content.preview(path.clone()).unwrap();
        app.content.focus = 1;
        let cursor = crate::annotations::Position { line: 1, column: 4 };
        let anchor = crate::annotations::Position { line: 1, column: 0 };
        app.content.cursor = cursor;
        app.content.anchor = Some(anchor);
        let context = app.ai_file_context().unwrap();
        let selection = context.selection.unwrap();
        assert!(selection.code.contains("first()") && selection.code.contains("last()"));
        assert_eq!(selection.start, crate::annotations::Position::default());
        assert_eq!(selection.file, std::path::Path::new("sources/Main.java"));
        assert!(context.prompt.contains("\"whole_file\":true"));
        assert_eq!(context.task, ai::skills::TaskKind::Analyze);
        assert_eq!(app.content.cursor, cursor);
        assert_eq!(app.content.anchor, Some(anchor));
        app.content.anchor = None;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Open in Vim") && text.contains("Add to PoC"));
        app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            text.contains("Analyze") && text.contains("Deobfuscate") && text.contains("Write PoC")
        );
        assert!(app.open_in_vim.is_none());
        std::fs::write(&path, "class Changed {}\n").unwrap();
        assert!(
            app.ai_file_context()
                .unwrap_err()
                .to_string()
                .contains("changed on disk")
        );
        std::fs::write(&path, "// full-file large-context fixture\n".repeat(1500)).unwrap();
        app.content.opened = None;
        app.content.preview(path).unwrap();
        let context = app.ai_file_context().unwrap();
        assert!(context.selection.is_none());
        assert!(
            context.prompt.contains("bounded pages")
                && context.prompt.contains("\"total_lines\":1500")
        );
    }
    #[test]
    fn panel_skill_commands_are_local_and_explicit_selections_reset() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.ai.input = Input::new("/skills".into());
        app.ai_send().unwrap();
        assert!(app.ai.run.is_none() && app.current.is_none());
        assert!(app.ai.transcript.contains("analysis"));
        app.ai.input = Input::new("/skill poc".into());
        app.ai_send().unwrap();
        assert_eq!(app.ai.skills, ["poc"]);
        app.ai.input = Input::new("/skill absent".into());
        assert!(app.ai_send().is_err());
        assert_eq!(app.ai.skills, ["poc"]);
        app.ai.input = Input::new("/skill clear".into());
        app.ai_send().unwrap();
        assert!(app.ai.skills.is_empty());
        app.ai.task = ai::skills::TaskKind::WritePoc;
        app.ai.reset();
        assert_eq!(app.ai.task, ai::skills::TaskKind::Chat);
    }
    #[test]
    fn ai_task_cards_stay_below_full_width_navigation() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let project = store.create("AI Layout", &store.default_root, &[]).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = crate::app::Screen::Workspace;
        app.ai.visible = true;
        app.ai.focused = true;
        app.ai.plan = vec![ai::TaskStep {
            title: "Inspect target classes".into(),
            status: ai::TaskStatus::InProgress,
        }];
        let task = ai::ProgressTask {
            id: "f1:1".into(),
            title: "Read sources/MainActivity.java · lines 1–20".into(),
            status: ai::TaskStatus::InProgress,
        };
        app.ai.progress(task.clone());
        app.ai.progress(ai::ProgressTask {
            status: ai::TaskStatus::Completed,
            ..task
        });
        assert_eq!(app.ai.tasks.len(), 1);
        assert!(
            app.ai.transcript.is_empty(),
            "Progress must update cards, not duplicate chat text"
        );
        assert_eq!(app.ai.tasks[0].status, ai::TaskStatus::Completed);
        for (w, h) in [(64, 23), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            assert!(app.ai.area.y >= 3);
            let buffer = terminal.backend().buffer();
            let navigation: String = (0..w).map(|x| buffer[(x, 1)].symbol()).collect();
            for label in crate::app::PAGES {
                let label = if label == "Vulnerabilities" && w < 76 {
                    "Vulns"
                } else {
                    label
                };
                assert!(navigation.contains(label), "{w}x{h}: {navigation}");
            }
            for (rect, action) in &app.hits {
                if matches!(action, Action::Page(_)) {
                    assert_eq!(rect.y, 1);
                    assert!(rect.right() <= w);
                }
            }
        }
    }
    #[test]
    fn project_panel_focus_literal_input_and_small_layouts() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.key(KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE));
        assert!(!app.ai.visible);
        app.current = Some(
            app.store
                .create("Panel", &app.store.default_root, &[])
                .unwrap(),
        );
        app.screen = crate::app::Screen::Workspace;
        app.key(KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE));
        assert!(app.ai.visible && app.ai.focused);
        app.paste("explain / ? m é中");
        assert_eq!(app.ai.input.value, "explain / ? m é中");
        assert!(app.search.is_none() && app.menu.is_none());
        for (w, h) in [(64, 23), (80, 24), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            assert!(app.ai.area.width > 0);
            let cursor = terminal.get_cursor_position().unwrap();
            assert!(app.ai.area.contains((cursor.x, cursor.y).into()));
        }
        let mut project = app
            .store
            .create("Layout", &app.store.default_root, &[])
            .unwrap();
        project.apks.push(crate::store::Apk {
            name: "file.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        app.current = Some(project);
        app.screen = crate::app::Screen::Workspace;
        for page in 0..crate::app::PAGES.len() {
            app.page = page;
            for (w, h) in [(64, 23), (120, 35)] {
                let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
                terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            }
        }
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.ai.focused && app.ai.visible);
        app.key(KeyEvent::new(KeyCode::F(9), KeyModifiers::NONE));
        assert!(app.ai.focused);
        app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.quit);
        app.ai_action(Command::History);
        assert!(app.ai.history_focus && app.ai.focused);
        app.ai_action(Command::Prompt);
        assert!(!app.ai.history_focus);
    }
    #[test]
    fn credential_entry_cannot_be_redirected_into_an_ai_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.act(Action::Page(crate::app::SETTINGS));
        let mut p = ai::Profile::new(
            "Key".into(),
            ai::Provider::Openai,
            "configured-model".into(),
        );
        p.credential = ai::Credential::Keychain;
        app.settings.settings.upsert(p).unwrap();
        app.settings.settings = app.settings.store.save(&app.settings.settings).unwrap();
        app.settings.action(crate::settings_tui::Command::KeySet);
        app.key(KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE));
        // A background question must never redirect a credential paste into AI input.
        app.ai.visible = true;
        app.ai.focused = true;
        app.poll_job();
        assert!(!app.ai.focused);
        app.paste("hidden-key-fixture");
        app.ai.visible = false;
        assert!(!app.ai.visible);
        assert!(app.ai.input.value.is_empty());
        app.ai_action(Command::Focus);
        assert!(!app.ai.focused);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.settings.secret_input());
    }
}

#[cfg(test)]
mod annotation_refresh_tests {
    use super::*;
    #[test]
    fn dynamic_script_events_refresh_the_editor_and_preserve_unsaved_work() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Fixture", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "fixture.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        let base = project.path.join("Android/com.fixture");
        std::fs::create_dir_all(&base).unwrap();
        let workspace = Workspace::with_store(store.clone());
        let application = workspace
            .application(&project, Some("com.fixture"))
            .unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = crate::app::Screen::Workspace;
        app.dynamic.load(base.clone()).unwrap();
        app.dynamic.config.tabs[0].scripts[0].source = "console.log('unsaved manual work');".into();
        app.dynamic.dirty = true;
        let saved = workspace
            .put_dynamic_script(
                &application,
                crate::api::DynamicScriptInput {
                    tab_id: Some(0),
                    component: None,
                    name: "ai-helper".into(),
                    source: "console.log('AI helper');".into(),
                    expected_source_hash: None,
                    intent: None,
                    spawn: None,
                },
            )
            .unwrap();
        app.ai.dynamic_changes.push("com.fixture".into());
        app.poll_job();
        assert!(app.ai.dynamic_changes.is_empty());
        assert_eq!(
            app.dynamic.config.tabs[0].scripts[app.dynamic.config.tabs[0].selected_script].name,
            saved.name
        );
        let recovery = std::fs::read_dir(base.join("Dynamic"))
            .unwrap()
            .flatten()
            .find(|e| {
                e.path().extension().is_some_and(|ext| ext == "json")
                    && e.file_name().to_string_lossy().starts_with("recovery-")
            })
            .unwrap();
        let recovered = std::fs::read_to_string(recovery.path()).unwrap();
        assert!(recovered.contains("unsaved manual work"), "{recovered}");
        assert!(app.dynamic.source().contains("AI helper"));
    }
    #[test]
    fn saved_annotation_events_refresh_preview_without_moving_cursor_or_selection() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Fixture", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "fixture.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        let root = project.path.join("Android/com.fixture/Decompiler");
        std::fs::create_dir_all(root.join("sources")).unwrap();
        std::fs::write(
            root.join("sources/Test.java"),
            "class Test {\n    void helper() {}\n}\n",
        )
        .unwrap();
        let ws = Workspace::with_store(store.clone());
        let application = ws.application(&project, Some("com.fixture")).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.content.root = root.clone();
        app.content.preview(root.join("sources/Test.java")).unwrap();
        app.content.cursor = crate::annotations::Position { line: 1, column: 4 };
        app.content.anchor = Some(crate::annotations::Position { line: 1, column: 0 });
        let source = ws
            .source(&application, std::path::Path::new("sources/Test.java"))
            .unwrap();
        ws.annotate_verified(
            &application,
            std::path::Path::new("sources/Test.java"),
            crate::api::VerifiedAnnotation {
                source_hash: source.source_hash(),
                quote: "    void helper() {}".into(),
                category: crate::annotations::Category::Interesting,
                description: "Helper function".into(),
            },
            crate::annotations::Origin::Ai,
        )
        .unwrap();
        assert!(app.content.annotations.items.is_empty());
        app.ai
            .annotation_changes
            .push(("com.fixture".into(), "sources/Test.java".into()));
        app.poll_job();
        assert_eq!(app.content.annotations.items.len(), 1);
        assert_eq!(
            app.content.annotations.items[0].description,
            "Helper function"
        );
        assert_eq!(
            app.content.cursor,
            crate::annotations::Position { line: 1, column: 4 }
        );
        assert!(app.content.anchor.is_some());
    }
}

#[cfg(test)]
mod timeout_ui_tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn timeout_details_are_visible_and_clock_fits_narrow_panels() {
        use ratatui::{Terminal, backend::TestBackend};
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.current = Some(
            app.store
                .create("Clock", &app.store.default_root, &[])
                .unwrap(),
        );
        app.screen = crate::app::Screen::Workspace;
        app.ai.visible = true;
        app.ai.started_at = Some(Instant::now());
        app.ai.timeout_seconds = 600;
        for (width, height) in [(64, 23), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let buffer = terminal.backend().buffer();
            let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert!(text.contains("10:00"));
        }
        app.ai.follow = false;
        app.ai.fail("AI task exceeded its 600s timeout. Run f1 ai profile set 'OpenCode' --timeout-seconds 1200.".into());
        assert!(app.ai.status.contains("600s") && app.ai.status.contains("Settings"));
        assert!(app.ai.transcript.contains("--timeout-seconds 1200"));
        assert!(app.ai.follow && app.ai.clock().is_none());
    }
    #[test]
    fn running_clock_uses_actual_profile_limit_and_clears_on_reset() {
        let mut state = State {
            started_at: Some(Instant::now() - Duration::from_secs(65)),
            timeout_seconds: 600,
            ..State::default()
        };
        assert_eq!(state.clock().unwrap(), "01:05 / 10:00");
        state.timeout_seconds = 180;
        assert_eq!(state.clock().unwrap(), "01:05 / 03:00");
        state.reset();
        assert!(state.clock().is_none());
    }
}
