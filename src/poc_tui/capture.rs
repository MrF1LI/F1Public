//! Project-bound Add to PoC dialog, independent of notebook navigation/editor state.
use super::*;
use crate::store::Project;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
#[derive(Clone, Copy)]
enum Hit {
    Choose(usize),
    Save,
    Cancel,
}
pub(super) struct Capture {
    project: Project,
    package: Option<String>,
    input: CellInput,
    catalog: poc::Catalog,
    selected: usize,
    name: Option<Input>,
    created: Option<u64>,
    error: String,
    area: Rect,
    hits: Vec<(Rect, Hit)>,
}
pub(super) fn start(app: &mut App, input: CellInput) {
    let result = (|| -> Result<Capture> {
        ensure!(!app.poc.capturing(), "Finish adding the current step first");
        ensure!(app.screen == Screen::Workspace, "Open a project first");
        app.save_poc()?;
        let project = app.current.clone().context("No project")?;
        let package = project.apks.get(app.content.app).map(|a| a.package.clone());
        let catalog = app.poc_ws().pocs(&project)?;
        let selected = catalog
            .notebooks
            .iter()
            .position(|b| Some(b.id) == catalog.active)
            .unwrap_or(0);
        Ok(Capture {
            project,
            package,
            input,
            catalog,
            selected,
            name: None,
            created: None,
            error: String::new(),
            area: Rect::default(),
            hits: vec![],
        })
    })();
    match result {
        Ok(capture) => {
            app.poc.capture = Some(capture);
            app.message.clear();
        }
        Err(e) => app.message = format!("{e:#}"),
    }
}
impl Capture {
    fn append(&mut self, app: &mut App, id: u64) -> Result<()> {
        let ws = app.poc_ws();
        let book = ws.poc(&self.project, id)?;
        let title = book.notebook.name.clone();
        let updated = ws.append_poc_cell(&self.project, id, &book.revision, self.input.clone())?;
        // Refresh an already loaded notebook without moving its selected cell or cursor.
        if app.poc.root == self.project.path {
            if app.poc.book.as_ref().is_some_and(|b| b.notebook.id == id) {
                app.poc.accept(updated);
            } else if app.poc.book.is_none() {
                app.poc.accept(updated);
                app.poc.select_cell(0);
            }
            if let Ok(catalog) = ws.pocs(&self.project) {
                app.poc.catalog = catalog;
            }
        }
        app.message = format!("Added step to PoC · {title}");
        Ok(())
    }
    fn submit(&mut self, app: &mut App) -> Result<bool> {
        ensure!(
            app.current
                .as_ref()
                .is_some_and(|p| p.path == self.project.path),
            "Project changed; cancel and add the step again"
        );
        if let Some(name) = &self.name {
            let id = if let Some(id) = self.created {
                id
            } else {
                let book =
                    app.poc_ws()
                        .create_poc(&self.project, &name.value, self.package.clone())?;
                self.created = Some(book.notebook.id);
                book.notebook.id
            };
            self.append(app, id)?;
            Ok(true)
        } else if let Some(book) = self.catalog.notebooks.get(self.selected) {
            self.append(app, book.id)?;
            Ok(true)
        } else {
            self.name = Some(Input::default());
            self.error.clear();
            Ok(false)
        }
    }
}
impl App {
    pub(crate) fn poc_capture_key(&mut self, key: KeyEvent) -> bool {
        let Some(mut capture) = self.poc.capture.take() else {
            return false;
        };
        if key.kind == crossterm::event::KeyEventKind::Release
            || matches!(key.code, KeyCode::Modifier(_))
            || (key.code == KeyCode::Enter && key.kind == crossterm::event::KeyEventKind::Repeat)
        {
            self.poc.capture = Some(capture);
            return true;
        }
        if key.code == KeyCode::Esc {
            return true;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return true;
        }
        let result = (|| -> Result<bool> {
            match key.code {
                KeyCode::Enter => return capture.submit(self),
                KeyCode::Up if capture.name.is_none() => {
                    capture.selected = (capture.selected + capture.catalog.notebooks.len())
                        % (capture.catalog.notebooks.len() + 1)
                }
                KeyCode::Down if capture.name.is_none() => {
                    capture.selected =
                        (capture.selected + 1) % (capture.catalog.notebooks.len() + 1)
                }
                KeyCode::Char('u')
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && capture.created.is_none() =>
                {
                    if let Some(name) = &mut capture.name {
                        *name = Input::default();
                    }
                }
                code if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && capture.created.is_none() =>
                {
                    if let Some(name) = &mut capture.name
                        && (!matches!(code, KeyCode::Char(_)) || name.value.len() < 256)
                    {
                        name.key(code);
                    }
                }
                _ => (),
            }
            Ok(false)
        })();
        match result {
            Ok(true) => (),
            result => {
                if let Err(e) = result {
                    capture.error = format!("{e:#}");
                }
                self.poc.capture = Some(capture);
            }
        }
        true
    }
    pub(crate) fn poc_capture_paste(&mut self, text: &str) -> bool {
        let Some(capture) = &mut self.poc.capture else {
            return false;
        };
        if capture.created.is_none()
            && let Some(name) = &mut capture.name
            && name.value.len() + text.len() <= 256
        {
            name.insert(text);
        }
        true
    }
    pub(crate) fn poc_capture_mouse(&mut self, event: MouseEvent) -> bool {
        let Some(capture) = &mut self.poc.capture else {
            return false;
        };
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            let hit = capture
                .hits
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains((event.column, event.row).into()))
                .map(|(_, hit)| *hit);
            match hit {
                Some(Hit::Choose(index)) => {
                    capture.selected = index;
                    self.poc_capture_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
                Some(Hit::Save) => {
                    self.poc_capture_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
                Some(Hit::Cancel) => self.poc.capture = None,
                None if !capture.area.contains((event.column, event.row).into()) => {
                    self.poc.capture = None
                }
                _ => (),
            }
        } else if capture.name.is_none()
            && matches!(
                event.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
        {
            self.poc_capture_key(KeyEvent::new(
                if event.kind == MouseEventKind::ScrollUp {
                    KeyCode::Up
                } else {
                    KeyCode::Down
                },
                KeyModifiers::NONE,
            ));
        }
        true
    }
}
pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    let Some(capture) = &mut app.poc.capture else {
        return;
    };
    let bounds = f.area().inner(ratatui::layout::Margin::new(2, 2));
    let width = bounds.width.min(58);
    let height = (if capture.name.is_some() {
        6
    } else {
        (capture.catalog.notebooks.len() + 5).min(15) as u16
    })
    .min(bounds.height);
    let area = Rect::new(
        bounds.x + (bounds.width - width) / 2,
        bounds.y + (bounds.height - height) / 2,
        width,
        height,
    );
    capture.area = area;
    capture.hits.clear();
    f.render_widget(Clear, area);
    let block = panel(
        if capture.name.is_some() {
            "New PoC · add step"
        } else {
            "Add to PoC"
        },
        true,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 2 {
        return;
    }
    if let Some(name) = &capture.name {
        crate::ui::search_input_row(
            f,
            Rect::new(inner.x, inner.y, inner.width, 1),
            name,
            "Name: ",
            capture.created.is_none(),
        );
        let save = Rect::new(inner.x, inner.y + 1, 10.min(inner.width), 1);
        f.render_widget(
            Paragraph::new(if capture.created.is_some() {
                "Retry add"
            } else {
                "[ Save ]"
            })
            .style(Style::default().fg(ACCENT)),
            save,
        );
        capture.hits.push((save, Hit::Save));
    } else {
        let rows = inner.height.saturating_sub(1) as usize;
        let first = capture.selected.saturating_sub(rows.saturating_sub(1));
        for index in (first..=capture.catalog.notebooks.len()).take(rows) {
            let rect = Rect::new(inner.x, inner.y + (index - first) as u16, inner.width, 1);
            let name = capture
                .catalog
                .notebooks
                .get(index)
                .map(|b| b.name.as_str())
                .unwrap_or("+ New PoC");
            f.render_widget(
                Paragraph::new(format!(" {name}")).style(
                    Style::default()
                        .fg(if index == capture.selected {
                            ACCENT
                        } else {
                            TEXT
                        })
                        .bg(if index == capture.selected {
                            SELECTED
                        } else {
                            BG
                        }),
                ),
                rect,
            );
            capture.hits.push((rect, Hit::Choose(index)));
        }
    }
    let footer = Rect::new(inner.x, inner.bottom() - 1, inner.width, 1);
    if capture.error.is_empty() {
        f.render_widget(
            Paragraph::new("Esc cancel").style(Style::default().fg(MUTED)),
            footer,
        );
        capture.hits.push((footer, Hit::Cancel));
    } else {
        f.render_widget(
            Paragraph::new(capture.error.as_str())
                .style(Style::default().fg(ratatui::style::Color::Red)),
            footer,
        );
    }
}
