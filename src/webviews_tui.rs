//! Static WebView presentation; discovery runs through Workspace on an owned worker.
use crate::{
    api::Workspace,
    app::{Action, App, Screen},
    input::Input,
    ui::{ACCENT, MUTED, SELECTED, TEXT, panel},
    webviews::Report,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::Style,
    widgets::{Cell, Paragraph, Row, Table, TableState},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
struct Job {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Report, String>>,
    worker: Option<std::thread::JoinHandle<()>>,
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
pub(crate) struct State {
    pub searching: bool,
    query: Input,
    base: Option<PathBuf>,
    job: Option<Job>,
    status: String,
}
impl State {
    fn visible(&self, report: Option<&Report>) -> Vec<usize> {
        let query = self.query.value.to_lowercase();
        report
            .into_iter()
            .flat_map(|r| r.entries.iter().enumerate())
            .filter(|(_, e)| {
                query.is_empty()
                    || format!(
                        "{} {} {} {} {}",
                        e.owner,
                        e.view_type,
                        e.kind,
                        e.file.display(),
                        e.snippet
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(i, _)| i)
            .collect()
    }
}
impl App {
    fn webview_filter_changed(&mut self) {
        self.content.row[5] = self
            .webviews
            .visible(self.content.webviews.as_ref())
            .first()
            .copied()
            .unwrap_or(0);
    }
    pub(crate) fn poll_webviews(&mut self) {
        let base = self.content.root.parent().map(|p| p.to_owned());
        if self.webviews.base != base {
            self.webviews = State {
                base,
                ..Default::default()
            };
        }
        let outcome = self
            .webviews
            .job
            .as_ref()
            .and_then(|job| match job.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("WebView worker stopped".into())),
                _ => None,
            });
        if let Some(result) = outcome {
            self.webviews.job = None;
            match result {
                Ok(report) => {
                    self.webviews.status = format!(
                        "{} WebView references · {} files{}",
                        report.entries.len(),
                        report.scanned_files,
                        if report.complete {
                            ""
                        } else {
                            " · partial coverage"
                        }
                    );
                    self.content.webviews = Some(report);
                    self.content.webviews_error = None;
                    self.webview_filter_changed();
                }
                Err(e) => self.webviews.status = e,
            }
            self.message = self.webviews.status.clone();
        }
    }
    fn scan_webviews(&mut self) -> Result<()> {
        ensure!(
            self.webviews.job.is_none(),
            "A WebView scan is already running"
        );
        let ws = Workspace::with_store(self.store.clone());
        let project = self.current.as_ref().context("Open a project")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("Select an APK")?;
        let app = ws.application(project, Some(&apk.package))?;
        self.webviews.base = Some(app.base.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let scoped = ws.with_cancel(cancel.clone());
        let (tx, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = tx.send(scoped.scan_webviews(&app).map_err(|e| e.to_string()));
        });
        self.webviews.job = Some(Job {
            cancel,
            result,
            worker: Some(worker),
        });
        self.webviews.status = "Parsing source and layouts for WebViews…".into();
        self.message = self.webviews.status.clone();
        Ok(())
    }
    pub(crate) fn webviews_paste(&mut self, text: &str) -> bool {
        if self.screen != Screen::Workspace
            || self.page != 0
            || self.content.focus != 5
            || !self.webviews.searching
            || self.ai.focused
            || self.logcat.focused
        {
            return false;
        }
        if self.webviews.query.value.len() + text.len() <= 2048 {
            self.webviews.query.insert(text);
            self.webview_filter_changed();
        }
        true
    }
    pub(crate) fn webviews_key(&mut self, key: KeyEvent) -> bool {
        if self.screen != Screen::Workspace
            || self.page != 0
            || self.content.focus != 5
            || self.menu.is_some()
            || self.project_menu.is_some()
            || self.item_menu.is_some()
            || self.search.is_some()
            || self.browser.is_some()
            || self.permission_popup
        {
            return false;
        }
        if self.webviews.searching {
            if key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL)
                && key.code == KeyCode::Char('u')
            {
                self.webviews.query = Input::default();
                self.webview_filter_changed();
                return true;
            }
            if key.modifiers.intersects(
                crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT,
            ) {
                return true;
            }
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Tab => self.webviews.searching = false,
                code => {
                    self.webviews.query.key(code);
                    self.webview_filter_changed();
                }
            }
            return true;
        }
        match key.code {
            KeyCode::Char('/') => {
                self.webviews.searching = true;
                true
            }
            KeyCode::Char('r') => {
                if let Err(e) = self.scan_webviews() {
                    self.message = e.to_string();
                }
                true
            }
            KeyCode::Char('c') if self.webviews.job.is_some() => {
                self.webviews
                    .job
                    .as_ref()
                    .unwrap()
                    .cancel
                    .store(true, Ordering::Relaxed);
                true
            }
            KeyCode::Enter => {
                self.act(Action::WebviewOpen(self.content.row[5]));
                true
            }
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => {
                let visible = self.webviews.visible(self.content.webviews.as_ref());
                let at = visible
                    .iter()
                    .position(|&i| i == self.content.row[5])
                    .unwrap_or(0);
                let last = visible.len().saturating_sub(1);
                let next = match key.code {
                    KeyCode::Up => at.saturating_sub(1),
                    KeyCode::PageUp => at.saturating_sub(5),
                    KeyCode::Down => (at + 1).min(last),
                    KeyCode::PageDown => (at + 5).min(last),
                    KeyCode::Home => 0,
                    _ => last,
                };
                self.content.row[5] = visible.get(next).copied().unwrap_or(0);
                true
            }
            _ => false,
        }
    }
    pub(crate) fn open_webview(&mut self, index: usize) -> Result<()> {
        let item = self
            .content
            .webviews
            .as_ref()
            .and_then(|r| r.entries.get(index))
            .context("Select a detected WebView")?
            .clone();
        let ws = Workspace::with_store(self.store.clone());
        let project = self.current.as_ref().context("No project")?;
        let apk = project.apks.get(self.content.app).context("No APK")?;
        let app = ws.application(project, Some(&apk.package))?;
        let source = ws.source(&app, &item.file)?;
        ensure!(
            source.source_hash() == item.source_hash,
            "WebView source changed; press r in Detected WebViews to rescan"
        );
        self.content.open(source.path)?;
        self.activate_page(1);
        self.content.focus = 1;
        self.content.cursor = crate::annotations::Position {
            line: item.line.saturating_sub(1),
            column: item.column.saturating_sub(1),
        };
        self.content.scroll = item.line.saturating_sub(4);
        Ok(())
    }
}
pub(crate) fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let report = app.content.webviews.as_ref();
    let visible = app.webviews.visible(report);
    let title = if app.webviews.searching || !app.webviews.query.value.is_empty() {
        format!(
            "Detected WebViews · /{}{}",
            app.webviews.query.value,
            if app.webviews.searching { "▏" } else { "" }
        )
    } else {
        format!(
            "Detected WebViews ({}){}",
            report.map(|r| r.entries.len()).unwrap_or(0),
            if app.webviews.job.is_some() {
                " · scanning…"
            } else if report.is_some_and(|r| !r.complete) {
                " · partial"
            } else {
                ""
            }
        )
    };
    let block = panel(&title, app.content.focus == 5);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits.push((area, Action::ContentFocus(5)));
    if visible.is_empty() {
        let text = app
            .content
            .webviews_error
            .as_deref()
            .unwrap_or(if app.webviews.job.is_some() {
                "Parsing Java/Kotlin and XML layouts…"
            } else if report.is_none() {
                "Not scanned yet · r to detect WebViews"
            } else if !app.webviews.query.value.is_empty() {
                "No matching WebViews"
            } else if report.is_some_and(|r| !r.complete) {
                "No WebViews detected in available source · partial coverage; r to rescan"
            } else {
                "No WebViews detected in parsed source"
            });
        f.render_widget(
            Paragraph::new(text).style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    }
    let entries = &report.unwrap().entries;
    let rows = visible.iter().map(|&i| {
        let e = &entries[i];
        Row::new(vec![
            Cell::from(if e.owner.is_empty() {
                e.view_type.clone()
            } else {
                e.owner.clone()
            })
            .style(Style::default().fg(ACCENT)),
            Cell::from(e.kind.clone()),
            Cell::from(e.symbol.clone().unwrap_or_else(|| e.view_type.clone())),
            Cell::from(format!("{}:{}", e.file.display(), e.line)),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(33),
            Constraint::Length(18),
            Constraint::Percentage(22),
            Constraint::Min(10),
        ],
    )
    .header(
        Row::new(["Class / WebView", "Detection", "Symbol / Type", "Source"])
            .style(Style::default().fg(MUTED)),
    )
    .style(Style::default().fg(TEXT))
    .row_highlight_style(Style::default().bg(SELECTED));
    let mut state = TableState::default().with_selected(
        visible
            .iter()
            .position(|&i| i == app.content.row[5])
            .or(Some(0)),
    );
    f.render_stateful_widget(table, inner, &mut state);
    for (slot, index) in visible
        .iter()
        .skip(state.offset())
        .take(inner.height.saturating_sub(1) as usize)
        .enumerate()
    {
        app.hits.push((
            Rect::new(inner.x, inner.y + 1 + slot as u16, inner.width, 1),
            Action::StaticRow(5, *index),
        ));
    }
}
