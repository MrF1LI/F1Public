//! Four-pane API workspace's editable request and asynchronous response state.
use super::*;
use crate::endpoints::{self, Endpoint, RequestFormat, http};
// Normalize the editable header separator while preserving signed/multipart body bytes.
fn editable(raw: &str) -> String {
    if let Some((head, body)) = raw.split_once("\r\n\r\n") {
        format!("{}\n\n{}", head.replace("\r\n", "\n"), body)
    } else {
        raw.to_owned()
    }
}
struct Flight {
    rx: mpsc::Receiver<Result<http::Response, String>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Repeater {
    pub target: Input,
    pub raw: Input,
    pub editing: bool,
    pub target_edit: bool,
    bound: Option<(String, String)>,
    dirty: bool,
    pub response: Option<http::Response>,
    pub status: String,
    response_scroll: u16,
    request_scroll: usize,
    flight: Option<Flight>,
}
impl Repeater {
    pub fn needs_sync(&self, endpoint: &Endpoint, force: bool) -> bool {
        force
            || self.bound.as_ref().is_none_or(|key| {
                key.0 != endpoint.id || key.1 != endpoint.revision() && !self.dirty
            })
    }
    pub fn sync(
        &mut self,
        endpoint: Option<&Endpoint>,
        capture: Option<&endpoints::capture::Observation>,
        force: bool,
    ) {
        let Some(endpoint) = endpoint else {
            return;
        };
        let key = (endpoint.id.clone(), endpoint.revision());
        if !force && self.bound.as_ref() == Some(&key) {
            return;
        }
        if !force && self.dirty && self.bound.as_ref().is_some_and(|k| k.0 == key.0) {
            return;
        }
        self.flight = None;
        self.bound = Some(key);
        self.target = Input::new(capture.map(|c| c.url.clone()).unwrap_or_else(|| {
            endpoint
                .urls
                .first()
                .cloned()
                .unwrap_or_else(|| "https://REPLACE_WITH_HOST/".into())
        }));
        let raw = capture
            .map(|flow| flow.request(RequestFormat::Burp))
            .unwrap_or_else(|| endpoints::request(endpoint, RequestFormat::Burp))
            .unwrap_or_default();
        self.raw = Input::new(editable(&raw));
        self.raw.cursor = 0;
        self.response = None;
        self.status = "Ready · F5 sends the edited request".into();
        self.dirty = false;
        self.editing = false;
        self.target_edit = false;
        self.response_scroll = 0;
        self.request_scroll = 0;
    }
    pub fn cancel(&mut self) {
        if self.flight.take().is_some() {
            self.status = "Request cancelled".into();
        }
    }
    pub fn poll(&mut self) {
        let Some(flight) = &self.flight else {
            return;
        };
        match flight.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => (),
            result => {
                self.flight = None;
                match result {
                    Ok(Ok(response)) => {
                        self.status = format!(
                            "HTTP {} · {} ms{}",
                            response.status,
                            response.elapsed_ms,
                            if response.truncated {
                                " · truncated"
                            } else {
                                ""
                            }
                        );
                        self.response = Some(response);
                        self.response_scroll = 0;
                    }
                    Ok(Err(e)) => self.status = e,
                    Err(_) => self.status = "Request worker stopped".into(),
                }
            }
        }
    }
    fn send(&mut self, workspace: Workspace) -> Result<()> {
        ensure!(self.flight.is_none(), "A request is running; c cancels it");
        ensure!(!self.raw.value.is_empty(), "Select an endpoint first");
        let input = http::Request {
            target: self.target.value.clone(),
            raw: self.raw.value.clone(),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.flight = Some(Flight { rx, cancel });
        self.response = None;
        self.status = format!("Sending to {}…", self.target.value);
        std::thread::spawn(move || {
            let result = (|| -> Result<_> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(workspace.with_cancel(worker).send_api_request(input))
            })()
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
        });
        Ok(())
    }
    pub fn paste(&mut self, text: &str) {
        if self.target_edit {
            if self.target.value.len() + text.len() <= 4096 {
                self.target.insert(text);
                self.dirty = true;
            }
        } else if self.editing && self.raw.value.len() + text.len() <= http::MAX_REQUEST {
            let text = editable(text);
            let text: String = text
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
                .collect();
            self.raw.value.insert_str(self.raw.cursor, &text);
            self.raw.cursor += text.len();
            self.dirty = true;
        }
    }
}
impl App {
    pub(super) fn sync_endpoint_request(&mut self, force: bool) {
        let entry = self.endpoints.selected().cloned();
        let Some(endpoint) = entry.as_ref() else {
            return;
        };
        if !self.endpoints.repeater.needs_sync(endpoint, force) {
            return;
        }
        let capture = if endpoint.captured.is_some() {
            match self.endpoints_context().and_then(|(ws, app)| {
                ws.captured_api_request(&app, &endpoint.id)?
                    .context("Saved request is unavailable")
            }) {
                Ok(flow) => Some(flow),
                Err(e) => {
                    self.endpoints.status = format!("Saved request unavailable: {e:#}");
                    None
                }
            }
        } else {
            None
        };
        self.endpoints
            .repeater
            .sync(entry.as_ref(), capture.as_ref(), force);
        if endpoint.captured.is_some() && capture.is_none() {
            self.endpoints
                .repeater
                .raw
                .value
                .push_str("REPLACE_WITH_CAPTURED_REQUEST");
            self.endpoints.repeater.status="Captured request unavailable; restore it or edit a complete request before sending".into();
        }
    }
    pub(super) fn send_endpoint_request(&mut self) -> Result<()> {
        self.sync_endpoint_request(false);
        self.endpoints
            .repeater
            .send(Workspace::with_store(self.store.clone()))
    }
    pub(super) fn endpoint_request_key(&mut self, key: KeyEvent) -> bool {
        if self.endpoints.focus == 2
            && key.code == KeyCode::Enter
            && key.modifiers == KeyModifiers::SHIFT
        {
            self.endpoints_action(Command::RequestMenu);
            return true;
        }
        if key.code == KeyCode::F(5)
            || key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            self.endpoints_action(Command::SendRequest);
            return true;
        }
        if self.endpoints.focus < 2 {
            return false;
        }
        let state = &mut self.endpoints.repeater;
        if self.endpoints.focus == 3 {
            match key.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    state.response_scroll = state.response_scroll.saturating_add(1)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    state.response_scroll = state.response_scroll.saturating_sub(1)
                }
                KeyCode::PageDown => {
                    state.response_scroll = state.response_scroll.saturating_add(10)
                }
                KeyCode::PageUp => state.response_scroll = state.response_scroll.saturating_sub(10),
                _ => return false,
            }
            return true;
        }
        if state.target_edit {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => state.target_edit = false,
                code => {
                    if state.target.value.len() < 4096 || !matches!(code, KeyCode::Char(_)) {
                        state.target.key(code);
                        state.dirty = true;
                    }
                }
            }
            return true;
        }
        if state.editing {
            match key.code {
                KeyCode::Esc => state.editing = false,
                KeyCode::Tab | KeyCode::BackTab => {
                    state.editing = false;
                    return false;
                }
                code => {
                    if state.raw.value.len() < http::MAX_REQUEST
                        || !matches!(code, KeyCode::Char(_) | KeyCode::Enter)
                    {
                        state.raw.key_multiline(code);
                        state.dirty = true;
                    }
                }
            }
            return true;
        }
        match key.code {
            KeyCode::Char('e') | KeyCode::Enter => state.editing = true,
            KeyCode::Char('t') => state.target_edit = true,
            KeyCode::Char('r') => self.sync_endpoint_request(true),
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End => state.raw.key_multiline(key.code),
            _ => return false,
        }
        true
    }
}
pub(super) fn draw(f: &mut Frame, app: &mut App, areas: [Rect; 2]) {
    let state = &mut app.endpoints.repeater;
    for (i, area) in areas.into_iter().enumerate() {
        let active = app.endpoints.focus == i + 2;
        let block = if i == 0 {
            panel(
                if state.editing {
                    "Request · EDIT"
                } else if state.target_edit {
                    "Request · target"
                } else {
                    "Request"
                },
                active,
            )
            .title(Line::from(" F5 Send ").right_aligned())
        } else {
            panel("Response", active)
        };
        let mut inner = block.inner(area);
        f.render_widget(block, area);
        app.hits
            .push((area, Action::Endpoints(Command::Focus(i + 2))));
        if i == 0 {
            let send = Rect::new(
                area.right().saturating_sub(10).max(area.x),
                area.y,
                10.min(area.width),
                1.min(area.height),
            );
            app.hits
                .push((send, Action::Endpoints(Command::SendRequest)));
            if inner.height == 0 {
                continue;
            }
            let target = Rect::new(inner.x, inner.y, inner.width, 1);
            let prefix = &state.target.value[..state.target.cursor];
            let start = if active && state.target_edit {
                prefix
                    .chars()
                    .count()
                    .saturating_sub(inner.width.saturating_sub(2) as usize)
            } else {
                0
            };
            let shown: String = state.target.value.chars().skip(start).collect();
            f.render_widget(
                Paragraph::new(clean(&shown)).style(Style::default().fg(ACCENT).bg(SELECTED)),
                target,
            );
            app.hits
                .push((target, Action::Endpoints(Command::RequestTarget)));
            if active && state.target_edit && inner.width > 0 {
                let before: String = prefix.chars().skip(start).collect();
                f.set_cursor_position((
                    inner.x
                        + (unicode_width::UnicodeWidthStr::width(before.as_str()) as u16)
                            .min(inner.width - 1),
                    inner.y,
                ));
            }
            inner.y += 1;
            inner.height -= 1;
            let line = state.raw.value[..state.raw.cursor]
                .bytes()
                .filter(|b| *b == b'\n')
                .count();
            if line < state.request_scroll {
                state.request_scroll = line;
            }
            if line >= state.request_scroll + inner.height as usize {
                state.request_scroll = line.saturating_sub(inner.height.saturating_sub(1) as usize);
            }
            let before = &state.raw.value[..state.raw.cursor];
            let col = before.rsplit('\n').next().unwrap_or_default();
            let column = unicode_width::UnicodeWidthStr::width(col);
            let horizontal = column.saturating_sub(inner.width.saturating_sub(1) as usize);
            let lines: Vec<_> = state
                .raw
                .value
                .split('\n')
                .map(clean)
                .map(Line::from)
                .collect();
            f.render_widget(
                Paragraph::new(lines).scroll((
                    state.request_scroll.min(u16::MAX as usize) as u16,
                    horizontal.min(u16::MAX as usize) as u16,
                )),
                inner,
            );
            if active && !state.target_edit && inner.width > 0 && inner.height > 0 {
                f.set_cursor_position((
                    inner.x + (column - horizontal).min(inner.width as usize - 1) as u16,
                    inner.y + (line - state.request_scroll).min(inner.height as usize - 1) as u16,
                ));
            }
        } else {
            let text = state
                .response
                .as_ref()
                .map(|r| r.display())
                .unwrap_or_else(|| state.status.clone());
            let lines: Vec<_> = text.lines().map(clean).map(Line::from).collect();
            f.render_widget(
                Paragraph::new(lines)
                    .scroll((state.response_scroll, 0))
                    .wrap(Wrap { trim: false }),
                inner,
            );
        }
    }
}
