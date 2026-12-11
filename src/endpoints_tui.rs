//! API inventory presentation; discovery and writes go through Workspace on cancellable workers.
use crate::{
    api::{Application, Workspace},
    app::{Action, App, Screen},
    endpoints::{Input as EndpointInput, Inventory},
    input::Input,
    ui::{ACCENT, MUTED, SELECTED, TEXT, panel},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Cell, Clear, Paragraph, Row, Table, TableState, Wrap},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
mod capture;
mod menu;
mod repeater;
#[derive(Clone, Copy)]
pub enum Command {
    Scan,
    Cancel,
    Add,
    Save,
    Field(usize),
    Row(usize),
    Focus(usize),
    Ai,
    ReviewAi,
    TableMenu,
    Edit,
    Export,
    SendRequest,
    RequestTarget,
    RequestMenu,
    RequestPoc,
    EndpointPoc,
    CaptureStart(bool),
    CaptureStop,
    Open,
    Sort,
    Filter,
    MenuChoice(usize, bool),
    MenuDismiss,
    Remove,
    ConfirmRemove,
}
enum Work {
    Load,
    Reload,
    Scan,
    Add(EndpointInput),
    Edit(String, crate::endpoints::Edit),
    Export,
    Remove(String),
}
enum Outcome {
    Inventory(Inventory),
    Export(crate::endpoints::BurpExport),
}
struct Job {
    rx: mpsc::Receiver<Result<Outcome, String>>,
    progress: mpsc::Receiver<String>,
    cancel: Arc<AtomicBool>,
}
struct Form {
    fields: [Input; 4],
    field: usize,
    editing: Option<(String, String)>,
}
#[derive(Default)]
pub struct State {
    pub inventory: Inventory,
    pub selected: usize,
    pub focus: usize,
    pub query: Input,
    pub searching: bool,
    pub scroll: u16,
    repeater: repeater::Repeater,
    capture: capture::State,
    view: crate::endpoints::view::TableView,
    menu: Option<menu::Menu>,
    menu_anchor: (u16, u16),
    request_area: Rect,
    form: Option<Form>,
    remove: Option<String>,
    job: Option<Job>,
    base: Option<PathBuf>,
    pub status: String,
    pub reload: bool,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl State {
    fn start(&mut self, ws: Workspace, app: Application, work: Work) {
        self.menu = None;
        self.job = None;
        self.base = Some(app.base.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let (ptx, progress) = mpsc::sync_channel(1);
        self.status = match &work {
            Work::Scan => "Discovering API endpoints…",
            Work::Export => "Exporting endpoints for Burp…",
            Work::Edit(..) | Work::Add(..) => "Saving endpoint…",
            Work::Remove(..) => "Removing endpoint…",
            _ => "Loading API inventory…",
        }
        .into();
        std::thread::spawn(move || {
            let ws = ws.with_cancel(worker);
            let result = (|| -> Result<Outcome> {
                let scan = || {
                    ws.discover_api_endpoints(&app, |n, path| {
                        let _ =
                            ptx.try_send(format!("Reading source {} · {}", n + 1, path.display()));
                    })
                };
                let data = match work {
                    Work::Export => {
                        return Ok(Outcome::Export(ws.export_api_endpoints_for_burp(&app)?));
                    }
                    Work::Edit(id, edit) => ws.edit_api_endpoint(&app, &id, edit),
                    Work::Scan => scan(),
                    Work::Load => {
                        let data = ws.api_endpoints(&app)?;
                        if data.scanned_at.is_none() {
                            scan()
                        } else {
                            Ok(data)
                        }
                    }
                    Work::Reload => ws.api_endpoints(&app),
                    Work::Add(input) => ws.add_api_endpoint(&app, input),
                    Work::Remove(id) => ws.remove_api_endpoint(&app, &id),
                }?;
                Ok(Outcome::Inventory(data))
            })()
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
        });
        self.job = Some(Job {
            rx,
            progress,
            cancel,
        });
    }
    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        for progress in job.progress.try_iter() {
            self.status = progress
        }
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("API worker stopped".into()),
        };
        self.job = None;
        match result {
            Ok(Outcome::Export(export)) => {
                self.status = format!(
                    "Exported {} endpoints · {} unresolved skipped · {}",
                    export.exported,
                    export.skipped,
                    export.path.display()
                )
            }
            Ok(Outcome::Inventory(data)) => {
                self.status = format!(
                    "{} endpoints · {} files scanned · {} skipped",
                    data.endpoints.len(),
                    data.files_scanned,
                    data.skipped_files
                );
                if data.enrichment_incomplete {
                    self.status.push_str(" · some values unresolved");
                }
                let selected = self.selected().map(|e| e.id.clone());
                self.inventory = data;
                self.reconcile_selection(selected.as_deref());
            }
            Err(e) => self.status = e,
        }
    }
    fn visible(&self) -> Vec<usize> {
        self.view
            .indices(&self.inventory.endpoints, &self.query.value)
    }
    fn selected(&self) -> Option<&crate::endpoints::Endpoint> {
        self.visible()
            .get(self.selected)
            .and_then(|i| self.inventory.endpoints.get(*i))
    }
    pub fn hint(&self) -> &'static str {
        if self.menu.is_some() {
            "↑/↓ select  →/tab values  enter choose  esc close"
        } else if self.form.is_some() {
            "tab field  ctrl+s/enter save  esc cancel"
        } else if self.remove.is_some() {
            "enter remove  esc cancel"
        } else if self.searching {
            "type to filter  enter done  esc clear"
        } else if self.focus == 2 && (self.repeater.editing || self.repeater.target_edit) {
            "esc done  shift+enter actions  F5/ctrl+enter send  tab focus"
        } else if self.focus == 2 {
            "tab focus  e edit request  t target  shift+enter actions  F5 send  c stop  r reset"
        } else if self.focus == 3 {
            "tab focus  ↑/↓ scroll response  F5 send  c cancel"
        } else {
            "tab focus  / search  f filter  s sort  enter item  shift+enter table  e edit  n add  r scan  c stop"
        }
    }
    pub fn request_status(&self) -> &str {
        &self.repeater.status
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    fn paste(&mut self, text: &str) {
        if self.menu.is_some() {
            return;
        }
        if self.focus == 2 && (self.repeater.editing || self.repeater.target_edit) {
            self.repeater.paste(text);
            return;
        }
        if let Some(form) = &mut self.form {
            if form.fields[form.field].value.len() + text.len() <= 4096 {
                form.fields[form.field].insert(text)
            }
        } else if self.searching && self.query.value.len() + text.len() <= 256 {
            self.query.insert(text);
            self.selected = 0;
            self.scroll = 0
        }
    }
}
impl App {
    fn open_endpoint_declaration(&mut self, file: crate::endpoints::Evidence) -> Result<()> {
        let (_, app) = self.endpoints_context()?;
        let path = crate::source::path(&app.decompiler(), &file.file)?;
        self.content.open(path)?;
        self.content.set_cursor(crate::annotations::Position {
            line: file.line.saturating_sub(1),
            column: 0,
        });
        self.act(Action::Page(1));
        self.content.focus = 1;
        Ok(())
    }
    fn endpoints_context(&self) -> Result<(Workspace, Application)> {
        let ws = Workspace::with_store(self.store.clone());
        let project = self.current.as_ref().context("Open a project first")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("Import an APK first")?;
        let app = ws.application(project, Some(&apk.package))?;
        Ok((ws, app))
    }
    pub(crate) fn poll_endpoints(&mut self) {
        self.endpoints.poll();
        self.endpoints.repeater.poll();
        if self.endpoints.capture.poll() {
            self.endpoints.reload = true;
        }
        if self.endpoints.capture.updated {
            self.endpoints.status = self.endpoints.capture.status.clone();
        }
        if self.screen != Screen::Workspace || self.page != crate::app::API {
            return;
        }
        if let Ok((ws, app)) = self.endpoints_context() {
            if self.endpoints.base.as_ref() != Some(&app.base) {
                self.endpoints = State::default();
                self.endpoints.start(ws, app, Work::Load);
                self.restore_page_focus();
            } else if self.endpoints.reload && !self.endpoints.busy() {
                self.endpoints.reload = false;
                self.endpoints.start(ws, app, Work::Reload)
            }
        }
        self.sync_endpoint_request(false);
    }
    pub(crate) fn endpoints_action(&mut self, command: Command) {
        let result = (|| -> Result<()> {
            match command {
                Command::Cancel => {
                    if let Some(job) = &self.endpoints.job {
                        job.cancel.store(true, Ordering::Relaxed);
                        self.endpoints.status = "Cancelling API scan…".into()
                    }
                    self.endpoints.form = None;
                    self.endpoints.remove = None;
                    self.endpoints.menu = None;
                    self.endpoints.repeater.cancel();
                    self.endpoints.capture.stop();
                }
                Command::CaptureStart(spawn) => self.start_api_capture(spawn)?,
                Command::CaptureStop => {
                    self.endpoints.capture.stop();
                    self.endpoints.menu = None;
                }
                Command::TableMenu => self.endpoints.open_menu(menu::Kind::Table),
                Command::RequestMenu => self.endpoints.open_menu(menu::Kind::Request),
                Command::Export => {
                    ensure!(!self.endpoints.busy(), "Wait for the current API operation");
                    let (ws, app) = self.endpoints_context()?;
                    self.endpoints.start(ws, app, Work::Export);
                }
                Command::RequestPoc => {
                    self.sync_endpoint_request(false);
                    let request = crate::endpoints::http::Request {
                        target: self.endpoints.repeater.target.value.clone(),
                        raw: self.endpoints.repeater.raw.value.clone(),
                    };
                    let cell = Workspace::with_store(self.store.clone())
                        .http_poc_cell("HTTP request", &request)?;
                    self.send_to_poc(cell);
                }
                Command::EndpointPoc => {
                    let (ws, app) = self.endpoints_context()?;
                    let endpoint = self.endpoints.selected().context("Select an endpoint")?;
                    let cell = ws.api_endpoint_http_cell(&app, &endpoint.id)?;
                    self.send_to_poc(cell);
                }
                Command::SendRequest => self.send_endpoint_request()?,
                Command::RequestTarget => {
                    self.endpoints.focus = 2;
                    self.endpoints.repeater.target_edit = true;
                }
                Command::Edit => {
                    let e = self
                        .endpoints
                        .selected()
                        .context("Select an endpoint first")?;
                    self.endpoints.form = Some(Form {
                        fields: [
                            Input::new(e.method.clone()),
                            Input::new(e.path.clone()),
                            Input::new(e.base_urls.first().cloned().unwrap_or_default()),
                            Input::new(e.notes.clone()),
                        ],
                        field: 0,
                        editing: Some((e.id.clone(), e.revision())),
                    });
                }
                Command::Sort => self.endpoints.open_menu(menu::Kind::Sort),
                Command::Filter => self.endpoints.open_menu(menu::Kind::Filter),
                Command::MenuDismiss => self.endpoints.menu = None,
                Command::MenuChoice(index, child) => self.endpoints_menu_choice(index, child)?,
                Command::Add => {
                    self.endpoints.form = Some(Form {
                        fields: [
                            Input::new("GET".into()),
                            Input::default(),
                            Input::default(),
                            Input::default(),
                        ],
                        field: 0,
                        editing: None,
                    })
                }
                Command::Field(i) => {
                    if let Some(f) = &mut self.endpoints.form {
                        f.field = i.min(3)
                    }
                }
                Command::Row(i) => {
                    self.endpoints.selected = i;
                    self.endpoints.focus = 0;
                    self.endpoints.scroll = 0
                }
                Command::Focus(i) => self.endpoints.focus = i.min(3),
                Command::Save => {
                    let f = self.endpoints.form.as_ref().context("No endpoint form")?;
                    let input = EndpointInput {
                        method: f.fields[0].value.clone(),
                        path: f.fields[1].value.clone(),
                        base_url: Some(f.fields[2].value.clone()).filter(|s| !s.is_empty()),
                        notes: f.fields[3].value.clone(),
                    };
                    crate::endpoints::endpoint(
                        input.clone(),
                        crate::endpoints::Origin::Manual,
                        None,
                    )?;
                    ensure!(!self.endpoints.busy(), "Wait for the current API operation");
                    let (ws, app) = self.endpoints_context()?;
                    let work = if let Some((id, revision)) = f.editing.clone() {
                        Work::Edit(
                            id,
                            crate::endpoints::Edit {
                                input,
                                expected_revision: revision,
                                validation: None,
                            },
                        )
                    } else {
                        Work::Add(input)
                    };
                    self.endpoints.start(ws, app, work);
                    self.endpoints.form = None;
                }
                Command::Scan => {
                    ensure!(
                        !self.endpoints.busy(),
                        "API discovery is already running; c cancels"
                    );
                    let (ws, app) = self.endpoints_context()?;
                    self.endpoints.start(ws, app, Work::Scan)
                }
                Command::Remove => {
                    self.endpoints.remove = self.endpoints.selected().map(|e| e.id.clone());
                }
                Command::ConfirmRemove => {
                    ensure!(!self.endpoints.busy(), "Wait for the current API operation");
                    if let Some(id) = self.endpoints.remove.take() {
                        let (ws, app) = self.endpoints_context()?;
                        self.endpoints.start(ws, app, Work::Remove(id));
                    }
                }
                Command::Open => {
                    self.endpoints.open_menu(menu::Kind::Actions);
                }
                Command::Ai | Command::ReviewAi => {
                    ensure!(
                        self.ai.run.is_none(),
                        "Finish or cancel the current AI task first"
                    );
                    let (_, app) = self.endpoints_context()?;
                    self.ai
                        .bind(app.project.path.clone(), Some(app.apk.package));
                    self.ai.selection = None;
                    let review = matches!(command, Command::ReviewAi);
                    self.endpoints.menu = None;
                    self.ai.task = if review {
                        crate::ai::skills::TaskKind::CleanApi
                    } else {
                        crate::ai::skills::TaskKind::DiscoverApi
                    };
                    self.ai.skills.clear();
                    self.ai.tools = true;
                    self.ai.visible = true;
                    self.ai.focused = true;
                    self.ai.input=Input::new("Find API endpoints missed by deterministic Retrofit parsing in this APK. First list_api_endpoints. Search/read source and configuration, including DI providers, OkHttp/URL construction, constants, dynamic URL callers and native bridges. Save only source-supported additional endpoints with save_api_endpoint using a current source_hash and unique exact quote. Do not duplicate existing entries. Keep unresolved domains explicit; never invent base-to-service links or make network/device requests. Summarize saved endpoints and remaining limits.".into());
                    if review {
                        self.ai.input =
                            Input::new(crate::ai::skills::ENDPOINT_REVIEW_PROMPT.into());
                    }
                    self.ai_send()?;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.message = e.to_string();
            self.endpoints.status = e.to_string()
        }
    }
    pub(crate) fn endpoints_key(&mut self, key: KeyEvent) -> bool {
        if self.screen != Screen::Workspace
            || self.page != crate::app::API
            || self.menu.is_some()
            || self.project_menu.is_some()
            || self.browser.is_some()
        {
            return false;
        }
        if key.kind == crossterm::event::KeyEventKind::Release {
            return true;
        }
        if self.endpoints_menu_key(key) {
            return true;
        }
        if self.endpoints.form.is_some() {
            match key.code {
                KeyCode::Esc => self.endpoints.form = None,
                KeyCode::Tab => {
                    let f = self.endpoints.form.as_mut().unwrap();
                    f.field = (f.field + 1) % 4
                }
                KeyCode::BackTab => {
                    let f = self.endpoints.form.as_mut().unwrap();
                    f.field = (f.field + 3) % 4
                }
                KeyCode::Enter => {
                    let field = self.endpoints.form.as_ref().unwrap().field;
                    if field < 3 {
                        self.endpoints.form.as_mut().unwrap().field += 1
                    } else {
                        self.endpoints_action(Command::Save)
                    }
                }
                KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.endpoints_action(Command::Save)
                }
                code => {
                    let f = self.endpoints.form.as_mut().unwrap();
                    if f.fields[f.field].value.len() < 4096 || !matches!(code, KeyCode::Char(_)) {
                        f.fields[f.field].key(code)
                    }
                }
            }
            return true;
        }
        if self.endpoints.remove.is_some() {
            match key.code {
                KeyCode::Esc => self.endpoints.remove = None,
                KeyCode::Enter => self.endpoints_action(Command::ConfirmRemove),
                _ => {}
            }
            return true;
        }
        if self.endpoints.searching {
            match key.code {
                KeyCode::Enter => self.endpoints.searching = false,
                KeyCode::Esc => {
                    self.endpoints.searching = false;
                    self.endpoints.query = Input::default()
                }
                code => {
                    if self.endpoints.query.value.len() < 256 || !matches!(code, KeyCode::Char(_)) {
                        self.endpoints.query.key(code)
                    }
                }
            }
            self.endpoints.selected = 0;
            self.endpoints.scroll = 0;
            return true;
        }
        if self.endpoint_request_key(key) {
            return true;
        }
        match key.code {
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.endpoints_action(Command::TableMenu)
            }
            KeyCode::Char('e') => self.endpoints_action(Command::Edit),
            KeyCode::Char('n') => self.endpoints_action(Command::Add),
            KeyCode::Char('r' | 'R') => self.endpoints_action(Command::Scan),
            KeyCode::Char('c') => self.endpoints_action(Command::Cancel),
            KeyCode::Char('a') => self.endpoints_action(Command::Ai),
            KeyCode::Char('d') => self.endpoints_action(Command::Remove),
            KeyCode::Char('s') => self.endpoints_action(Command::Sort),
            KeyCode::Char('f') => self.endpoints_action(Command::Filter),
            KeyCode::Enter => self.endpoints_action(Command::Open),
            KeyCode::Char('/') => {
                self.endpoints.searching = true;
                self.endpoints.focus = 0;
            }
            KeyCode::Tab => self.endpoints.focus = (self.endpoints.focus + 1) % 4,
            KeyCode::BackTab => self.endpoints.focus = (self.endpoints.focus + 3) % 4,
            KeyCode::Down | KeyCode::Char('j') => {
                if self.endpoints.focus == 0 {
                    self.endpoints.selected = (self.endpoints.selected + 1)
                        .min(self.endpoints.visible().len().saturating_sub(1));
                    self.endpoints.scroll = 0
                } else {
                    self.endpoints.scroll = self.endpoints.scroll.saturating_add(1)
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.endpoints.focus == 0 {
                    self.endpoints.selected = self.endpoints.selected.saturating_sub(1);
                    self.endpoints.scroll = 0
                } else {
                    self.endpoints.scroll = self.endpoints.scroll.saturating_sub(1)
                }
            }
            KeyCode::PageDown => self.endpoints.scroll = self.endpoints.scroll.saturating_add(10),
            KeyCode::PageUp => self.endpoints.scroll = self.endpoints.scroll.saturating_sub(10),
            _ => {
                return !matches!(
                    key.code,
                    KeyCode::Char('q' | 'm' | 'p' | 'i' | '1'..='7') | KeyCode::Esc | KeyCode::F(_)
                );
            }
        }
        true
    }
    pub(crate) fn endpoints_paste(&mut self, text: &str) -> bool {
        if self.screen == Screen::Workspace
            && self.page == crate::app::API
            && (self.endpoints.form.is_some()
                || self.endpoints.searching
                || self.endpoints.menu.is_some()
                || self.endpoints.focus == 2
                    && (self.endpoints.repeater.editing || self.endpoints.repeater.target_edit))
        {
            self.endpoints.paste(text);
            true
        } else {
            false
        }
    }
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect()
}
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    app.sync_endpoint_request(false);
    let columns =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).split(area);
    let rows = Layout::vertical([Constraint::Percentage(57), Constraint::Min(4)]).split(columns[0]);
    let right =
        Layout::vertical([Constraint::Percentage(57), Constraint::Min(4)]).split(columns[1]);
    let state = &mut app.endpoints;
    let visible = state.visible();
    let title = if state.searching || !state.query.value.is_empty() {
        format!("API endpoints · /{}", clean(&state.query.value))
    } else {
        format!(
            "API endpoints ({}/{}){}",
            visible.len(),
            state.inventory.endpoints.len(),
            if state.view.filtered() {
                " · filtered"
            } else {
                ""
            }
        )
    };
    let block = panel(&title, state.focus == 0);
    let mut inner = block.inner(rows[0]);
    f.render_widget(block, rows[0]);
    if state.searching && inner.height > 0 {
        let available = inner.width.saturating_sub(2) as usize;
        let prefix = &state.query.value[..state.query.cursor];
        let offset = prefix
            .chars()
            .count()
            .saturating_sub(available.saturating_sub(1));
        let shown: String = state.query.value.chars().skip(offset).collect();
        f.render_widget(
            Paragraph::new(format!("/ {}", clean(&shown)))
                .style(Style::default().fg(TEXT).bg(SELECTED)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        let shown_prefix: String = prefix.chars().skip(offset).collect();
        let width = unicode_width::UnicodeWidthStr::width(shown_prefix.as_str()) as u16;
        if inner.width > 2 {
            f.set_cursor_position((inner.x + 2 + width.min(inner.width - 3), inner.y));
        }
        inner.y += 1;
        inner.height -= 1;
    }
    app.hits
        .push((rows[0], Action::Endpoints(Command::Focus(0))));
    let data = visible
        .iter()
        .map(|i| {
            let e = &state.inventory.endpoints[*i];
            let color = match e.method.as_str() {
                "GET" => Color::Green,
                "POST" => Color::Yellow,
                "PUT" | "PATCH" => Color::Blue,
                "DELETE" => Color::Red,
                _ => MUTED,
            };
            Row::new(vec![
                Cell::from(clean(&e.method)).style(Style::default().fg(color)),
                Cell::from(clean(&e.path)),
                Cell::from(clean(&e.base_urls.join(", "))),
            ])
        })
        .collect::<Vec<_>>();
    let mut table =
        TableState::default().with_selected((!visible.is_empty()).then_some(state.selected));
    f.render_stateful_widget(
        Table::new(
            data,
            [
                Constraint::Length(8),
                Constraint::Percentage(55),
                Constraint::Min(12),
            ],
        )
        .header(Row::new(state.view.headers()).style(Style::default().fg(MUTED)))
        .row_highlight_style(Style::default().bg(SELECTED)),
        inner,
        &mut table,
    );
    state.menu_anchor = (
        inner.x,
        inner.y.saturating_add(
            1 + state
                .selected
                .saturating_sub(table.offset())
                .min(inner.height.saturating_sub(2) as usize) as u16,
        ),
    );
    for (slot, index) in (table.offset()..visible.len())
        .take(inner.height.saturating_sub(1) as usize)
        .enumerate()
    {
        app.hits.push((
            Rect::new(inner.x, inner.y + 1 + slot as u16, inner.width, 1),
            Action::Endpoints(Command::Row(index)),
        ))
    }
    if visible.is_empty() && inner.height > 1 {
        f.render_widget(
            Paragraph::new(if state.busy() {
                "Discovering endpoints in background…"
            } else {
                "No matching endpoints. n adds one · r scans · a optional AI discovery"
            })
            .style(Style::default().fg(MUTED))
            .wrap(Wrap { trim: false }),
            Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1),
        );
    }
    let block = panel("Endpoint source / configuration", state.focus == 1);
    let inner = block.inner(rows[1]);
    f.render_widget(block, rows[1]);
    app.hits
        .push((rows[1], Action::Endpoints(Command::Focus(1))));
    let mut lines = vec![];
    if let Some(ev) = visible
        .get(state.selected)
        .and_then(|i| state.inventory.endpoints.get(*i))
        .and_then(|e| e.evidence.as_ref())
    {
        let code: Vec<_> = ev.quote.lines().take(40).map(clean).collect();
        for (i, line) in crate::highlight::lines(&ev.file, &code)
            .into_iter()
            .enumerate()
        {
            let mut spans = vec![Span::styled(
                format!("{:>5}  ", ev.line + i),
                Style::default().fg(MUTED),
            )];
            spans.extend(line.spans);
            lines.push(Line::from(spans));
        }
    }
    f.render_widget(
        Paragraph::new(lines)
            .scroll((state.scroll, 0))
            .wrap(Wrap { trim: false }),
        inner,
    );
    state.request_area = right[0];
    repeater::draw(f, app, [right[0], right[1]]);
    let state = &mut app.endpoints;
    if let Some(form) = &state.form {
        let width = area.width.min(86);
        let height = area.height.min(10);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        f.render_widget(Clear, popup);
        let block = panel(
            if form.editing.is_some() {
                "Edit API endpoint · Ctrl+S save · Esc cancel"
            } else {
                "Add API endpoint · Ctrl+S save · Esc cancel"
            },
            true,
        );
        let inner = block.inner(popup);
        f.render_widget(block, popup);
        for (i, label) in ["Method", "Path / URL", "Base URL (optional)", "Notes"]
            .iter()
            .enumerate()
            .take(inner.height as usize)
        {
            let row = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
            let style = if i == form.field {
                Style::default().fg(TEXT).bg(SELECTED)
            } else {
                Style::default().fg(MUTED)
            };
            let label_width = 20.min(row.width.saturating_sub(1)) as usize;
            let input = &form.fields[i];
            let available = row.width.saturating_sub(label_width as u16) as usize;
            let prefix = &input.value[..input.cursor];
            let offset = if i == form.field {
                prefix
                    .chars()
                    .count()
                    .saturating_sub(available.saturating_sub(1))
            } else {
                0
            };
            let shown: String = input.value.chars().skip(offset).collect();
            f.render_widget(
                Paragraph::new(format!("{:<label_width$}{}", label, clean(&shown))).style(style),
                row,
            );
            if i == form.field && row.width > label_width as u16 && !app.ai.focused {
                let prefix: String = prefix.chars().skip(offset).collect();
                let width = unicode_width::UnicodeWidthStr::width(prefix.as_str()) as u16;
                f.set_cursor_position((
                    row.x
                        + label_width as u16
                        + width.min(row.width.saturating_sub(label_width as u16 + 1)),
                    row.y,
                ));
            }
            app.hits.push((row, Action::Endpoints(Command::Field(i))));
        }
    }
    if state.remove.is_some() {
        let popup = Rect::new(
            area.x,
            area.y + area.height / 2,
            area.width,
            3.min(area.height),
        );
        f.render_widget(Clear, popup);
        f.render_widget(Paragraph::new("Remove selected endpoint? Enter confirms · Esc cancels. Removal is kept until its source changes.").block(panel("Remove endpoint",true)).wrap(Wrap{trim:false}),popup);
    }
    menu::draw(f, app, area);
}

impl State {
    pub(crate) fn shortcut_context(&self) -> Option<(crate::shortcuts::Context, bool)> {
        use crate::shortcuts::Context::*;
        if self.menu.is_some() || self.form.is_some() || self.remove.is_some() || self.searching {
            return None;
        }
        Some((
            match self.focus {
                0 => ApiTable,
                1 => ApiSource,
                2 => ApiRequest,
                _ => ApiResponse,
            },
            self.focus == 2 && (self.repeater.editing || self.repeater.target_edit),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Apk, Store};
    use ratatui::{Terminal, backend::TestBackend};
    fn key(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE))
    }
    fn settle(app: &mut App) {
        let start = std::time::Instant::now();
        loop {
            app.poll_job();
            if !app.endpoints.busy() {
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    #[test]
    fn inventory_navigation_live_filter_manual_form_source_and_restart() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Endpoints", &store.default_root, &[]).unwrap();
        let base = project.path.join("Android/com.test");
        std::fs::create_dir_all(base.join("Decompiler/sources")).unwrap();
        std::fs::write(base.join("Decompiler/sources/Service.java"),"import retrofit2.http.*;\ninterface Service {\n @GET(\"/first\") Call first();\n @POST(\"/second\") Call second();\n}\n").unwrap();
        project.apks.push(Apk {
            name: "test.apk".into(),
            file: "Android/com.test/file.apk".into(),
            package: "com.test".into(),
            size: 0,
        });
        std::fs::write(
            project.path.join("project.json"),
            serde_json::to_vec(&project).unwrap(),
        )
        .unwrap();
        let mut app = App::new(store.clone());
        key(&mut app, KeyCode::Char('5'));
        assert_eq!(app.page, crate::app::API);
        settle(&mut app);
        assert_eq!(app.endpoints.inventory.endpoints.len(), 2);
        for (w, h) in [(64, 23), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let buffer = terminal.backend().buffer();
            let shown = buffer
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(shown.contains("Endpoint source"));
            assert!(shown.contains("first"));
            if w >= 120 {
                let device = app
                    .hits
                    .iter()
                    .find(|(_, a)| matches!(a, Action::Page(3)))
                    .unwrap()
                    .0;
                let api = app
                    .hits
                    .iter()
                    .find(|(_, a)| matches!(a, Action::Page(crate::app::API)))
                    .unwrap()
                    .0;
                let poc = app
                    .hits
                    .iter()
                    .find(|(_, a)| matches!(a, Action::Page(crate::app::POC)))
                    .unwrap()
                    .0;
                assert!(device.x < api.x && api.x < poc.x)
            }
        }
        key(&mut app, KeyCode::Char('/'));
        app.paste("second");
        assert_eq!(app.endpoints.visible().len(), 1);
        assert!(app.search.is_none());
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.endpoints.visible().len(), 2);
        key(&mut app, KeyCode::Char('?'));
        assert!(app.search.is_none() && app.page == crate::app::API);
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.endpoints.focus, 1);
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.endpoints.focus, 0);
        key(&mut app, KeyCode::Char('n'));
        app.endpoints.form.as_mut().unwrap().fields[0] = Input::new("POST".into());
        key(&mut app, KeyCode::Tab);
        app.paste("/ManualEndpoint");
        key(&mut app, KeyCode::Tab);
        app.paste("https://manual.test/");
        key(&mut app, KeyCode::Tab);
        app.paste("User finding");
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        settle(&mut app);
        assert_eq!(app.endpoints.inventory.endpoints.len(), 3);
        assert_eq!(
            app.endpoints.inventory.endpoints[2].urls,
            ["https://manual.test/ManualEndpoint"]
        );
        key(&mut app, KeyCode::Char('r'));
        settle(&mut app);
        assert_eq!(app.endpoints.inventory.endpoints.len(), 3);
        app.save_editor().unwrap();
        let restored = App::new(store);
        assert_eq!(restored.page, crate::app::API);
        app.endpoints.selected = 0;
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.page, crate::app::API);
        assert!(app.endpoints.menu.is_some());
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.page, 1);
        assert!(app.content.opened.unwrap().ends_with("Service.java"));
    }
    fn table_app() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let project = store.create("Table", &store.default_root, &[]).unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = crate::app::API;
        app.endpoints.inventory.endpoints =
            [("POST", "/users"), ("GET", "/Users"), ("GET", "/status")]
                .into_iter()
                .map(|(method, path)| {
                    crate::endpoints::endpoint(
                        EndpointInput {
                            method: method.into(),
                            path: path.into(),
                            base_url: None,
                            notes: String::new(),
                        },
                        crate::endpoints::Origin::Manual,
                        None,
                    )
                    .unwrap()
                })
                .collect();
        (temp, app)
    }
    #[test]
    fn edited_http_request_adds_to_poc_without_navigation_or_network() {
        let (_temp, mut app) = table_app();
        let project = app.current.clone().unwrap();
        let ws = Workspace::with_store(app.store.clone());
        let book = ws.create_poc(&project, "HTTP checks", None).unwrap();
        app.sync_endpoint_request(false);
        app.endpoints.repeater.target = Input::new("https://example.test/".into());
        app.endpoints.repeater.raw = Input::new(
            "POST /check HTTP/1.1\nContent-Type: application/json\n\n{\"q\":\"baseline\"}".into(),
        );
        app.endpoints_action(Command::RequestPoc);
        assert!(app.poc.capturing());
        assert_eq!(app.page, crate::app::API);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!app.poc.capturing());
        assert_eq!(app.page, crate::app::API);
        let saved = ws.poc(&project, book.notebook.id).unwrap();
        assert_eq!(saved.notebook.cells[0].input.kind, crate::poc::Kind::Http);
        assert!(
            saved.notebook.cells[0]
                .input
                .source
                .contains("POST https://example.test/check HTTP/1.1")
        );
        assert!(ws.poc_runs(&project, book.notebook.id).unwrap().is_empty());
    }
    #[test]
    fn table_search_filter_and_sort_preserve_the_selected_endpoint_and_preview() {
        let (_temp, mut app) = table_app();
        let original = app
            .endpoints
            .inventory
            .endpoints
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>();
        key(&mut app, KeyCode::Char('/'));
        app.paste("USERS");
        assert_eq!(app.endpoints.visible(), [0, 1]);
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Down);
        let selected = app.endpoints.selected().unwrap().id.clone();
        key(&mut app, KeyCode::Char('s'));
        app.endpoints_action(Command::MenuChoice(4, false));
        assert_eq!(app.endpoints.selected().unwrap().id, selected);
        assert_eq!(app.endpoints.view.sort, 4);
        key(&mut app, KeyCode::Char('f'));
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Down); // All -> GET
        key(&mut app, KeyCode::Enter);
        assert!(app.endpoints.menu.is_none());
        assert_eq!(app.endpoints.visible(), [1]);
        assert_eq!(app.endpoints.selected().unwrap().id, selected);
        key(&mut app, KeyCode::Char('/'));
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.endpoints.visible().len(), 2); // only query is cleared
        key(&mut app, KeyCode::Char('f'));
        app.endpoints_action(Command::MenuChoice(3, false)); // clear metadata filters
        assert_eq!(app.endpoints.visible().len(), 3);
        assert_eq!(
            app.endpoints
                .inventory
                .endpoints
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>(),
            original
        );
        app.act(Action::Page(0));
        app.act(Action::Page(crate::app::API));
        assert_eq!(app.endpoints.view.sort, 4);
    }
    #[test]
    fn dropdowns_render_automatic_filter_submenus_and_endpoint_actions() {
        let (_temp, mut app) = table_app();
        for (w, h) in [(64, 23), (80, 24), (140, 40)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            key(&mut app, KeyCode::Char('f'));
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            assert!(
                app.hits
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Endpoints(Command::MenuChoice(_, true))))
            ); // visible without Enter or Right
            key(&mut app, KeyCode::Esc);
            key(&mut app, KeyCode::Enter);
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let choices = app
                .hits
                .iter()
                .filter(|(_, a)| matches!(a, Action::Endpoints(Command::MenuChoice(_, false))))
                .count();
            assert_eq!(choices, 5);
            assert_eq!(app.page, crate::app::API);
            assert!(app.action_job.is_none()); // opening the menu does not copy or navigate
            key(&mut app, KeyCode::Esc);
        }
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(!text.contains("Source"));
        assert!(!text.contains("Origin"));
    }
    #[test]
    fn menu_actions_are_bound_to_endpoint_identity_not_a_changed_row_index() {
        let (_temp, mut app) = table_app();
        key(&mut app, KeyCode::Enter);
        app.endpoints.inventory.endpoints.remove(0); // asynchronous inventory replacement
        app.endpoints_action(Command::MenuChoice(1, false));
        assert!(app.message.contains("Endpoint changed"));
        assert!(app.action_job.is_none());
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter);
        assert!(app.message.contains("no declaration location"));
        assert_eq!(app.page, crate::app::API);
    }
    #[test]
    fn shift_enter_opens_table_actions_and_four_panes_keep_separate_focus() {
        let (_temp, mut app) = table_app();
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
        assert!(app.endpoints.menu.is_some());
        let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Analyze and clean") && text.contains("Export endpoints for Burp"));
        assert!(!text.contains("Go to declaration"));
        assert!(app.ai.run.is_none());
        key(&mut app, KeyCode::Esc);
        for focus in [1, 2, 3, 0] {
            key(&mut app, KeyCode::Tab);
            assert_eq!(app.endpoints.focus, focus);
        }
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let focus_rect = |n| {
            app.hits
                .iter()
                .find(|(_, a)| matches!(a,Action::Endpoints(Command::Focus(i)) if *i==n))
                .unwrap()
                .0
        };
        assert!(focus_rect(0).x < focus_rect(2).x);
        assert!(focus_rect(1).x < focus_rect(3).x);
        assert!(focus_rect(2).y < focus_rect(3).y);
        key(&mut app, KeyCode::Char('e'));
        assert!(app.endpoints.form.as_ref().unwrap().editing.is_some());
        assert_eq!(
            app.endpoints.form.as_ref().unwrap().fields[1].value,
            "/users"
        );
        key(&mut app, KeyCode::Esc);
        app.endpoints.focus = 2;
        app.sync_endpoint_request(false);
        key(&mut app, KeyCode::Char('e'));
        app.paste("X-Custom: test\n");
        assert!(
            app.endpoints
                .repeater
                .raw
                .value
                .contains("X-Custom: test\n")
        );
        assert!(app.endpoints.form.is_none());
        key(&mut app, KeyCode::Esc);
        assert!(!app.endpoints.repeater.editing);
    }
    #[test]
    fn request_shortcut_offers_send_and_poc_and_right_panes_take_sixty_percent() {
        let (_temp, mut app) = table_app();
        app.endpoints.focus = 2;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
        assert!(app.endpoints.menu.is_some());
        assert!(!app.endpoints.repeater.editing);
        let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Send request"));
        assert!(!text.contains("configuration candidates"));
        let left = app
            .hits
            .iter()
            .find(|(_, a)| matches!(a, Action::Endpoints(Command::Focus(0))))
            .unwrap()
            .0;
        let right = app
            .hits
            .iter()
            .find(|(_, a)| matches!(a, Action::Endpoints(Command::Focus(2))))
            .unwrap()
            .0;
        assert!((right.width as i32 * 100 - (left.width + right.width) as i32 * 60).abs() <= 100);
        assert_eq!(
            app.hits
                .iter()
                .filter(|(_, a)| matches!(a, Action::Endpoints(Command::MenuChoice(_, false))))
                .count(),
            2
        );
        key(&mut app, KeyCode::Esc);
        app.endpoints.focus = 0;
        key(&mut app, KeyCode::Enter);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Dynamic analysis"));
    }
}
