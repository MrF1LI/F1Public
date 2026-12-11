//! Keyboard/mouse question cards. Responses carry question IDs to reject stale UI actions.
use super::*;
use crate::ui::{BG, SELECTED, TEXT, panel};
use crossterm::event::KeyEventKind;
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    widgets::{List, ListItem, ListState, Paragraph},
};

#[derive(Default)]
pub(super) struct State {
    pub selected: usize,
    pub text_mode: bool,
    pub command_mode: bool,
    pub input: Input,
    pub scroll: usize,
    pub error: Option<String>,
    width: u16,
    lines: Vec<Line<'static>>,
}
impl State {
    pub fn open(&mut self, question: &ai::Question) {
        *self = Self {
            selected: usize::from(question.kind == ai::QuestionKind::Approval),
            text_mode: question.kind == ai::QuestionKind::Question && question.options.is_empty(),
            ..Default::default()
        };
    }
    pub fn key(
        &mut self,
        question: &ai::Question,
        key: KeyEvent,
        command: &mut Input,
    ) -> Option<Command> {
        self.error = None;
        if self.command_mode {
            match key.code {
                KeyCode::Esc => {
                    self.command_mode = false;
                    *command = Input::default();
                }
                KeyCode::Enter if key.kind != KeyEventKind::Repeat => return Some(Command::Send),
                KeyCode::Char(_) if command.value.len() >= 16380 => (),
                code => command.key(code),
            }
            return None;
        }
        match key.code {
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(5);
                return None;
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(5);
                return None;
            }
            _ => (),
        }
        if self.text_mode {
            match key.code {
                KeyCode::Enter if key.kind != KeyEventKind::Repeat => {
                    return Some(Command::QuestionText(question.id));
                }
                KeyCode::Esc if question.options.is_empty() => {
                    return Some(Command::QuestionPick(question.id, 1));
                }
                KeyCode::Esc | KeyCode::Tab | KeyCode::BackTab => {
                    self.text_mode = false;
                    self.selected = question.options.len();
                }
                KeyCode::Char(_) if self.input.value.len() >= 16380 => (),
                code => self.input.key(code),
            }
            return None;
        }
        if question.kind == ai::QuestionKind::Approval {
            match key.code {
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                    self.selected = 1 - self.selected.min(1)
                }
                KeyCode::Enter | KeyCode::Char(' ') if key.kind != KeyEventKind::Repeat => {
                    return Some(Command::QuestionPick(question.id, self.selected));
                }
                KeyCode::Char('y' | 'Y') => self.selected = 0,
                KeyCode::Char('n' | 'N') => self.selected = 1,
                KeyCode::Esc if key.kind != KeyEventKind::Repeat => {
                    return Some(Command::QuestionPick(question.id, 1));
                }
                _ => (),
            }
        } else {
            let end = question.options.len() + 1;
            match key.code {
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down => self.selected = (self.selected + 1).min(end),
                KeyCode::Tab | KeyCode::BackTab => {
                    self.text_mode = true;
                }
                KeyCode::Enter | KeyCode::Char(' ') if key.kind != KeyEventKind::Repeat => {
                    return Some(Command::QuestionPick(question.id, self.selected));
                }
                KeyCode::Esc => return Some(Command::QuestionPick(question.id, end)),
                KeyCode::Char(c @ '1'..='8') if key.kind != KeyEventKind::Repeat => {
                    let index = c as usize - '1' as usize;
                    if index < question.options.len() {
                        self.selected = index;
                    }
                }
                _ => (),
            }
        }
        if key.code == KeyCode::Char('/') {
            self.command_mode = true;
            *command = Input::new("/".into());
        }
        None
    }
    pub fn paste(&mut self, question: &ai::Question, text: &str, command: &mut Input) {
        if self.command_mode
            || (question.kind == ai::QuestionKind::Approval && text.starts_with('/'))
        {
            self.command_mode = true;
            if command.value.len() + text.len() <= 16384 {
                command.insert(text);
            }
        } else if question.kind == ai::QuestionKind::Question
            && self.input.value.len() + text.len() <= 16384
        {
            self.text_mode = true;
            self.input.insert(text);
        }
    }
    pub fn response(&self, question: &ai::Question, index: usize) -> Result<Option<ai::Response>> {
        if question.kind == ai::QuestionKind::Approval {
            ensure!(index <= 1, "Invalid confirmation choice");
            return Ok(Some(if index == 0 {
                ai::Response::Approve
            } else {
                ai::Response::Decline
            }));
        }
        Ok(if let Some(option) = question.options.get(index) {
            Some(ai::Response::Answer {
                value: option.clone(),
            })
        } else if index == question.options.len() {
            None
        } else {
            ensure!(
                index == question.options.len() + 1,
                "Invalid question choice"
            );
            Some(ai::Response::Decline)
        })
    }
}
impl App {
    pub(super) fn ai_question_response(&mut self, id: u64, response: ai::Response) -> Result<()> {
        let question = self
            .ai
            .pending_question
            .as_ref()
            .context("No AI question is waiting")?;
        ensure!(question.id == id, "This AI question is no longer current");
        let label = match &response {
            ai::Response::Approve => "Yes".to_owned(),
            ai::Response::Decline => if question.kind == ai::QuestionKind::Approval {
                "No"
            } else {
                "Skipped"
            }
            .to_owned(),
            ai::Response::Answer { value } => value.clone(),
        };
        self.ai
            .run
            .as_ref()
            .context("AI task has ended")?
            .respond(id, response)?;
        self.ai
            .transcript
            .push_str(&format!("\n\n**Your answer:** {}\n\n", clean(&label)));
        if let Some(at) = self.ai.question_at.take()
            && let Some(started) = &mut self.ai.started_at
        {
            *started += at.elapsed();
        }
        self.ai.pending_question = None;
        self.ai.questions = State::default();
        self.ai.input = Input::default();
        self.ai.status = "Answer sent · continuing AI task".into();
        self.ai.follow = true;
        Ok(())
    }
    pub(super) fn ai_question_pick(&mut self, id: u64, index: usize) -> Result<()> {
        let question = self
            .ai
            .pending_question
            .as_ref()
            .context("No AI question is waiting")?;
        ensure!(question.id == id, "This AI question is no longer current");
        if let Some(response) = self.ai.questions.response(question, index)? {
            self.ai_question_response(id, response)
        } else {
            self.ai.questions.text_mode = true;
            Ok(())
        }
    }
    pub(super) fn ai_question_text(&mut self, id: u64) -> Result<()> {
        ensure!(
            self.ai
                .pending_question
                .as_ref()
                .is_some_and(|q| q.id == id),
            "This AI question is no longer current"
        );
        let value = self.ai.questions.input.value.trim().to_owned();
        if value == "/exit" {
            return self.ai_slash(super::commands::Slash::Exit);
        }
        if value == "/cancel" {
            self.ai.stop();
            return Ok(());
        }
        ensure!(!value.is_empty(), "Enter an answer first");
        self.ai_question_response(id, ai::Response::Answer { value })
    }
}
fn button(f: &mut Frame, app: &mut App, area: Rect, label: &str, selected: bool, command: Command) {
    f.render_widget(
        Paragraph::new(format!("[ {label} ]")).centered().style(
            Style::default()
                .fg(if selected { BG } else { ACCENT })
                .bg(if selected { ACCENT } else { BG }),
        ),
        area,
    );
    app.hits.push((area, Action::Ai(command)));
}
pub(super) fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(question) = app.ai.pending_question.clone() else {
        return;
    };
    let approval = question.kind == ai::QuestionKind::Approval;
    let label = if approval {
        "AI confirmation"
    } else {
        "AI question"
    };
    let title = app
        .ai
        .questions
        .error
        .as_ref()
        .map_or_else(|| label.to_owned(), |error| format!("{label} · {error}"));
    let block = panel(&title, app.ai.focused);
    let inner = if area.height >= 4 {
        block.inner(area)
    } else {
        area
    };
    if inner.is_empty() {
        return;
    }
    let ui = &mut app.ai.questions;
    if ui.width != inner.width || ui.lines.is_empty() {
        ui.width = inner.width;
        let text = format!(
            "{}{}{}",
            clean(&question.prompt),
            if question.details.is_empty() {
                ""
            } else {
                "\n\n"
            },
            clean(&question.details)
        );
        let text = if question.options.is_empty() {
            text
        } else {
            format!(
                "{text}\n\nChoices:\n{}",
                question
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, s)| format!("{}. {s}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        };
        ui.lines = crate::markdown::wrap(
            text.split('\n')
                .map(|s| Line::styled(s.to_owned(), Style::default().fg(TEXT)))
                .collect(),
            inner.width,
        );
    }
    let choices_height = if approval || ui.text_mode || ui.command_mode {
        1
    } else {
        (question.options.len() + 2)
            .min(6)
            .min((inner.height as usize / 2).max(1)) as u16
    };
    let rows = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(choices_height),
        Constraint::Length(u16::from(ui.text_mode && !ui.command_mode)),
    ])
    .split(inner);
    let max = ui.lines.len().saturating_sub(rows[0].height as usize);
    ui.scroll = ui.scroll.min(max);
    if area.height >= 4 {
        f.render_widget(
            block.title_bottom(Line::styled(
                format!(
                    " PgUp/PgDn · {}–{}/{} ",
                    ui.scroll + 1,
                    (ui.scroll + rows[0].height as usize).min(ui.lines.len()),
                    ui.lines.len()
                ),
                Style::default().fg(MUTED),
            )),
            area,
        );
    }
    f.render_widget(
        Paragraph::new(
            ui.lines
                .iter()
                .skip(ui.scroll)
                .take(rows[0].height as usize)
                .cloned()
                .collect::<Vec<_>>(),
        ),
        rows[0],
    );
    if ui.command_mode {
        crate::ui::search_input_row(f, rows[1], &app.ai.input, "", app.ai.focused);
    } else if approval {
        let choices = Layout::horizontal([
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Min(0),
        ])
        .split(rows[1]);
        let selected = ui.selected;
        button(
            f,
            app,
            choices[0],
            "Yes",
            selected == 0,
            Command::QuestionPick(question.id, 0),
        );
        button(
            f,
            app,
            choices[1],
            "No",
            selected == 1,
            Command::QuestionPick(question.id, 1),
        );
    } else if ui.text_mode {
        crate::ui::search_input_row(f, rows[1], &ui.input, "Answer: ", app.ai.focused);
        let choices = Layout::horizontal([
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Min(0),
        ])
        .split(rows[2]);
        button(
            f,
            app,
            choices[0],
            "Send",
            true,
            Command::QuestionText(question.id),
        );
        button(
            f,
            app,
            choices[1],
            "Skip",
            false,
            Command::QuestionPick(question.id, question.options.len() + 1),
        );
    } else {
        let labels = question
            .options
            .iter()
            .cloned()
            .chain(["Write an answer…".into(), "Skip".into()])
            .collect::<Vec<_>>();
        let mut state = ListState::default().with_selected(Some(ui.selected));
        let items = labels
            .iter()
            .map(|label| {
                ListItem::new(crate::ui::truncate_status(label, rows[1].width))
                    .style(Style::default().fg(TEXT))
            })
            .collect::<Vec<_>>();
        f.render_stateful_widget(
            List::new(items).highlight_style(Style::default().bg(SELECTED).fg(ACCENT)),
            rows[1],
            &mut state,
        );
        for row in 0..rows[1].height as usize {
            let index = state.offset() + row;
            if index < labels.len() {
                app.hits.push((
                    Rect::new(rows[1].x, rows[1].y + row as u16, rows[1].width, 1),
                    Action::Ai(Command::QuestionPick(question.id, index)),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    fn question(kind: ai::QuestionKind) -> ai::Question {
        ai::Question {
            id: 42,
            kind,
            prompt: "Choose how to continue".into(),
            options: vec![],
            details: "Exact action\n".repeat(40) + "END OF DETAILS",
        }
    }
    #[test]
    fn confirmation_defaults_no_requires_activation_and_preserves_command_escape() {
        let q = question(ai::QuestionKind::Approval);
        let mut ui = State::default();
        ui.open(&q);
        let mut command = Input::default();
        assert_eq!(ui.selected, 1);
        assert!(matches!(
            ui.key(
                &q,
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &mut command
            ),
            Some(Command::QuestionPick(42, 1))
        ));
        assert!(
            ui.key(
                &q,
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut command
            )
            .is_none()
        );
        assert_eq!(ui.selected, 0);
        let mut repeated = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        repeated.kind = KeyEventKind::Repeat;
        assert!(ui.key(&q, repeated, &mut command).is_none());
        assert!(matches!(
            ui.key(
                &q,
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &mut command
            ),
            Some(Command::QuestionPick(42, 0))
        ));
        assert!(matches!(
            ui.response(&q, 0).unwrap(),
            Some(ai::Response::Approve)
        ));
        ui.key(
            &q,
            KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
            &mut command,
        );
        assert!(ui.command_mode);
        assert_eq!(command.value, "/");
        ui.key(
            &q,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut command,
        );
        assert!(!ui.command_mode);
    }
    #[test]
    fn choice_questions_and_custom_answers_use_the_same_typed_responses() {
        let mut q = question(ai::QuestionKind::Question);
        q.options = vec!["Stop here".into(), "Fix notebook".into()];
        let mut ui = State::default();
        ui.open(&q);
        let mut command = Input::default();
        ui.key(
            &q,
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            &mut command,
        );
        assert!(
            matches!(ui.response(&q,ui.selected).unwrap(),Some(ai::Response::Answer {value}) if value=="Fix notebook")
        );
        assert!(ui.response(&q, 2).unwrap().is_none());
        ui.key(
            &q,
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            &mut command,
        );
        ui.paste(&q, "Only change the failing cell", &mut command);
        assert_eq!(ui.input.value, "Only change the failing cell");
        assert!(matches!(
            ui.key(
                &q,
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &mut command
            ),
            Some(Command::QuestionText(42))
        ));
        assert!(matches!(
            ui.response(&q, 3).unwrap(),
            Some(ai::Response::Decline)
        ));
    }
    #[test]
    fn question_cards_keep_buttons_visible_and_allow_full_detail_review() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        });
        app.current = Some(
            app.store
                .create("Questions", &app.store.default_root, &[])
                .unwrap(),
        );
        app.screen = crate::app::Screen::Workspace;
        app.ai.visible = true;
        app.ai.focused = true;
        for (w, h, logs) in [
            (64, 23, false),
            (120, 35, false),
            (180, 45, false),
            (64, 23, true),
        ] {
            app.logcat.visible = logs;
            let q = question(ai::QuestionKind::Approval);
            app.ai.questions.open(&q);
            app.ai.pending_question = Some(q);
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let text = |terminal: &Terminal<TestBackend>| {
                terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
            };
            assert!(text(&terminal).contains("[ Yes ]") && text(&terminal).contains("[ No ]"));
            assert!(!text(&terminal).contains("type yes"));
            let buttons = app
                .hits
                .iter()
                .filter(|(_, a)| matches!(a, Action::Ai(Command::QuestionPick(42, _))))
                .collect::<Vec<_>>();
            assert_eq!(buttons.len(), 2);
            assert!(
                buttons
                    .iter()
                    .all(|(r, _)| app.ai.area.contains((r.x, r.y).into()))
            );
            app.ai_action(Command::Scroll(10000));
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            assert!(text(&terminal).contains("END OF DETAILS"));
            assert!(
                app.ai_question_pick(41, 0)
                    .unwrap_err()
                    .to_string()
                    .contains("no longer current")
            );
            assert_eq!(app.ai.pending_question.as_ref().unwrap().id, 42);
        }
    }
}
