//! Frontend adapter for the managed de-obfuscation API.
use crate::{
    api::Workspace,
    app::{Action, App},
    deobfuscation::{self, Options},
    input::Input,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
#[derive(Default)]
pub struct State {
    pub dialog: Option<Dialog>,
    pub run: Option<deobfuscation::Run>,
    pub message: String,
    pub latest: Option<deobfuscation::Checkpoint>,
}
pub struct Dialog {
    pub fields: [Input; 5],
    pub focus: usize,
}
impl State {
    pub fn busy(&self) -> bool {
        self.run.is_some()
    }
}
impl App {
    fn deobfuscation_app(&self) -> Result<crate::api::Application> {
        let project = self.current.as_ref().context("Open a project first")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("Choose an APK first")?;
        Workspace::with_store(self.store.clone()).application(project, Some(&apk.package))
    }
    pub(crate) fn open_deobfuscation(&mut self, file: bool) {
        let result = (|| -> Result<()> {
            let app = self.deobfuscation_app()?;
            let priority = if file {
                self.content
                    .opened
                    .as_ref()
                    .context("Open a Java file first")?
                    .strip_prefix(app.decompiler())?
                    .to_string_lossy()
                    .into_owned()
            } else {
                String::new()
            };
            self.deobfuscation.latest =
                Workspace::with_store(self.store.clone()).deobfuscation_status(&app)?;
            self.deobfuscation.dialog = Some(Dialog {
                fields: [
                    Input::new(priority),
                    Input::new("3".into()),
                    Input::new("30".into()),
                    Input::new("60".into()),
                    Input::default(),
                ],
                focus: 0,
            });
            Ok(())
        })();
        if let Err(e) = result {
            self.message = format!("{e:#}");
        }
    }
    pub(crate) fn deobfuscation_choice(&mut self, choice: usize) {
        if choice == 3 {
            self.deobfuscation.dialog = None;
            return;
        }
        let result = (|| -> Result<()> {
            let ws = Workspace::with_store(self.store.clone());
            if choice == 2 {
                if let Some(run) = &self.deobfuscation.run {
                    run.cancel();
                    self.deobfuscation.message = "Stopping; completed aliases are kept".into();
                } else {
                    self.deobfuscation.message =
                        ws.stop_deobfuscation(&self.deobfuscation_app()?)?;
                }
                return Ok(());
            }
            ensure!(
                !self.deobfuscation.busy(),
                "A de-obfuscation job is already running; stop it first"
            );
            ensure!(
                !self.rename.busy() && self.decompile_task.is_none(),
                "Wait for the active JADX operation before starting"
            );
            self.save_editor()?;
            let app = self.deobfuscation_app()?;
            let dialog = self
                .deobfuscation
                .dialog
                .as_ref()
                .context("Open settings first")?;
            let profile = dialog.fields[4].value.trim();
            let options = Options {
                priorities: dialog.fields[0]
                    .value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                max_depth: dialog.fields[1]
                    .value
                    .parse()
                    .context("Depth must be a number")?,
                max_classes: dialog.fields[2]
                    .value
                    .parse()
                    .context("Class limit must be a number")?,
                max_renames: dialog.fields[3]
                    .value
                    .parse()
                    .context("Rename limit must be a number")?,
                profile: (!profile.is_empty()).then(|| profile.to_string()),
                resume: choice == 1,
                ..Default::default()
            };
            self.deobfuscation.run = Some(ws.start_deobfuscation(&app, options)?);
            self.deobfuscation.message =
                "Indexing manifest entry points and JADX dependencies…".into();
            self.deobfuscation.dialog = None;
            Ok(())
        })();
        if let Err(e) = result {
            self.deobfuscation.message = format!("{e:#}");
        }
        self.message = self.deobfuscation.message.clone();
    }
    pub(crate) fn deobfuscation_key(&mut self, key: KeyEvent) -> bool {
        let Some(dialog) = &mut self.deobfuscation.dialog else {
            return false;
        };
        match key.code {
            KeyCode::Esc | KeyCode::F(7) => self.deobfuscation.dialog = None,
            KeyCode::Tab => dialog.focus = (dialog.focus + 1) % 9,
            KeyCode::BackTab => dialog.focus = (dialog.focus + 8) % 9,
            KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.deobfuscation_choice(0)
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(run) = &self.deobfuscation.run {
                    run.cancel();
                }
                self.quit = true;
            }
            KeyCode::Enter if dialog.focus >= 5 => {
                let choice = dialog.focus - 5;
                self.deobfuscation_choice(choice);
            }
            KeyCode::Enter => dialog.focus = (dialog.focus + 1) % 9,
            KeyCode::Left if dialog.focus >= 5 => dialog.focus = 5 + (dialog.focus + 3 - 5) % 4,
            KeyCode::Right if dialog.focus >= 5 => dialog.focus = 5 + (dialog.focus + 1 - 5) % 4,
            KeyCode::Char('u')
                if key.modifiers.contains(KeyModifiers::CONTROL) && dialog.focus < 5 =>
            {
                dialog.fields[dialog.focus] = Input::default()
            }
            _ if dialog.focus < 5
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let input = &mut dialog.fields[dialog.focus];
                if input.value.len() < 2048 || !matches!(key.code, KeyCode::Char(_)) {
                    input.key(key.code);
                }
            }
            _ => (),
        }
        true
    }
    pub(crate) fn poll_deobfuscation(&mut self) {
        let Some(run) = &mut self.deobfuscation.run else {
            return;
        };
        let matches = run.root == self.content.root;
        let (events, result) = run.poll();
        for event in events {
            match event {
                deobfuscation::Event::Renamed { change } if matches => self.accept_rename(&change),
                deobfuscation::Event::Progress {
                    message,
                    completed,
                    total,
                    renamed,
                } => {
                    self.deobfuscation.message = format!(
                        "De-obfuscation {completed}/{total} · {renamed} renamed · {message}"
                    );
                    self.message = self.deobfuscation.message.clone();
                }
                deobfuscation::Event::Finished { message, .. } => {
                    self.deobfuscation.message = message;
                    self.message = self.deobfuscation.message.clone();
                }
                _ => (),
            }
        }
        if let Some(result) = result {
            self.deobfuscation.run = None;
            match result {
                Ok(state) => {
                    self.deobfuscation.message = state.message.clone();
                    self.deobfuscation.latest = Some(state);
                }
                Err(e) => self.deobfuscation.message = e,
            }
            self.message = self.deobfuscation.message.clone();
        }
    }
}
pub(crate) fn draw(f: &mut ratatui::Frame, app: &mut App) {
    use crate::ui::{ACCENT, BG, MUTED, SELECTED, TEXT, panel};
    use ratatui::{
        layout::{Constraint, Layout, Rect},
        style::Style,
        widgets::{Clear, Paragraph, Wrap},
    };
    let Some(dialog) = &app.deobfuscation.dialog else {
        return;
    };
    let width = 90.min(f.area().width.saturating_sub(4));
    let height = 16.min(f.area().height);
    let rect = Rect::new(
        (f.area().width - width) / 2,
        (f.area().height - height) / 2,
        width,
        height,
    );
    f.render_widget(Clear, rect);
    let block = panel("AI De-obfuscation · F7", true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(2),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    f.render_widget(Paragraph::new("Prioritize classes or CLASS#method, separated by commas. Blank priorities start from manifest components, then follow bytecode dependencies.").wrap(Wrap{trim:false}).style(Style::default().fg(MUTED)),rows[0]);
    for (i, label) in [
        "Priorities",
        "Depth",
        "Class limit",
        "Rename limit",
        "AI profile (blank = active)",
    ]
    .iter()
    .enumerate()
    {
        let cells =
            Layout::horizontal([Constraint::Length(29), Constraint::Min(1)]).split(rows[i + 1]);
        f.render_widget(
            Paragraph::new(*label).style(Style::default().fg(TEXT)),
            cells[0],
        );
        crate::ui::search_input_row(f, cells[1], &dialog.fields[i], "> ", dialog.focus == i);
    }
    let status = if !app.deobfuscation.message.is_empty() {
        app.deobfuscation.message.clone()
    } else if let Some(state) = &app.deobfuscation.latest {
        state.message.clone()
    } else {
        "No job started. Completed aliases survive Stop. Resume reuses saved bounds.".into()
    };
    f.render_widget(
        Paragraph::new(status)
            .wrap(Wrap { trim: false })
            .style(Style::default().fg(ACCENT)),
        rows[6],
    );
    let buttons = Layout::horizontal([Constraint::Ratio(1, 4); 4]).split(rows[7]);
    app.hits.clear();
    for (i, label) in ["Run", "Resume", "Stop", "Close"].iter().enumerate() {
        f.render_widget(
            Paragraph::new(*label).centered().style(
                Style::default()
                    .fg(if dialog.focus == i + 5 { ACCENT } else { TEXT })
                    .bg(if dialog.focus == i + 5 { SELECTED } else { BG }),
            ),
            buttons[i],
        );
        app.hits.push((buttons[i], Action::DeobfuscationChoice(i)));
    }
    f.render_widget(
        Paragraph::new("Tab focus · Enter choose · Ctrl+S run · Esc close · F7 progress/stop")
            .style(Style::default().fg(MUTED)),
        rows[8],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dialog_preserves_page_and_uses_shared_footer_and_menu_priority() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("Deobfuscation UI", &store.default_root, &[])
            .unwrap();
        project.apks.push(crate::store::Apk {
            name: "test.apk".into(),
            package: "ctf".into(),
            file: "Android/ctf/file.apk".into(),
            size: 0,
        });
        let root = project.path.join("Android/ctf/Decompiler");
        std::fs::create_dir_all(root.join("sources/ctf")).unwrap();
        let file = root.join("sources/ctf/Entry.java");
        std::fs::write(&file, "class Entry {}").unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = crate::app::Screen::Workspace;
        app.page = 1;
        app.content.root = root;
        app.content.preview(file).unwrap();
        app.key(KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE));
        assert!(app.deobfuscation.dialog.is_some());
        assert_eq!(app.page, 1);
        app.paste("ctf.Entry#a(I)I");
        assert_eq!(
            app.deobfuscation.dialog.as_ref().unwrap().fields[0].value,
            "ctf.Entry#a(I)I"
        );
        for (w, h) in [(120, 35), (64, 23)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(text.contains("AI De-obfuscation"));
            assert!(text.contains("Resume"));
            assert!(text.contains("Stop"));
        }
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.deobfuscation.dialog.is_none());
        assert!(!app.deobfuscation.busy());
        app.open_deobfuscation(true);
        assert_eq!(
            app.deobfuscation.dialog.as_ref().unwrap().fields[0].value,
            "sources/ctf/Entry.java"
        );
        assert_eq!(app.page, 1);
    }
}
