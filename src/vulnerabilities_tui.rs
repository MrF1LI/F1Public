//! Findings presentation. Persistence and source verification belong to Workspace.
use crate::{
    api::Workspace,
    app::{Action, App, Screen},
    input::Input,
    ui::{MUTED, SELECTED, TEXT, panel},
    vulnerabilities::{Inventory, ScanReport, Severity},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};
use std::{path::PathBuf, sync::mpsc, time::SystemTime};
type Loaded = Result<(Inventory, Option<ScanReport>), String>;
#[derive(Default)]
pub(crate) struct State {
    pub focus: usize,
    pub selected: usize,
    pub scroll: usize,
    pub query: Input,
    pub searching: bool,
    pub inventory: Inventory,
    pub report: Option<ScanReport>,
    pub status: String,
    base: Option<PathBuf>,
    stamp: Option<SystemTime>,
    report_stamp: Option<SystemTime>,
    pending: Option<mpsc::Receiver<Loaded>>,
    markdown: crate::markdown::Cache,
}
impl State {
    fn visible(&self) -> Vec<usize> {
        let q = self.query.value.to_lowercase();
        self.inventory
            .ordered_indices()
            .into_iter()
            .filter(|&i| {
                let f = &self.inventory.findings[i];
                format!(
                    "{} {} {}",
                    f.data.name,
                    f.data.severity.label(),
                    f.data.description
                )
                .to_lowercase()
                .contains(&q)
            })
            .collect()
    }
    fn current(&self) -> Option<&crate::vulnerabilities::Finding> {
        self.visible()
            .get(self.selected)
            .map(|&i| &self.inventory.findings[i])
    }
}
fn stamp(path: PathBuf) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}
impl App {
    pub(crate) fn poll_vulnerabilities(&mut self) {
        if self.screen != Screen::Workspace || self.page != crate::app::VULNERABILITIES {
            return;
        }
        let context = (|| {
            let ws = Workspace::with_store(self.store.clone());
            let project = self.current.as_ref().context("Open a project")?;
            let apk = project
                .apks
                .get(self.content.app)
                .context("Select an APK")?;
            let app = ws.application(project, Some(&apk.package))?;
            Ok::<_, anyhow::Error>((ws, app))
        })();
        let Ok((ws, app)) = context else { return };
        if self.vulnerabilities.base.as_ref() != Some(&app.base) {
            self.vulnerabilities = State::default();
            self.vulnerabilities.base = Some(app.base.clone());
            self.restore_page_focus();
        }
        let state = &mut self.vulnerabilities;
        if let Some(rx) = &state.pending {
            match rx.try_recv() {
                Ok(result) => {
                    state.pending = None;
                    match result {
                        Ok((inventory, report)) => {
                            state.inventory = inventory;
                            state.report = report;
                            state.selected =
                                state.selected.min(state.visible().len().saturating_sub(1));
                            state.status = state
                                .report
                                .as_ref()
                                .map(|r| r.status.clone())
                                .unwrap_or_else(|| "Severity: highest first".into());
                        }
                        Err(e) => state.status = e,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    state.pending = None;
                    state.status = "Findings worker stopped".into();
                }
                _ => {}
            }
            return;
        }
        let current = stamp(app.base.join("Vulnerabilities/findings.json"));
        let report_stamp = stamp(app.base.join("Vulnerabilities/scan-report.json"));
        if state.status.is_empty() || current != state.stamp || report_stamp != state.report_stamp {
            state.stamp = current;
            state.report_stamp = report_stamp;
            state.status = "Loading findings…".into();
            let (tx, rx) = mpsc::channel();
            state.pending = Some(rx);
            std::thread::spawn(move || {
                let result = (|| Ok((ws.vulnerabilities(&app)?, ws.vulnerability_report(&app)?)))();
                let _ = tx.send(result.map_err(|e: anyhow::Error| e.to_string()));
            });
        }
    }
    pub(crate) fn vulnerabilities_key(&mut self, key: KeyEvent) -> bool {
        if self.screen != Screen::Workspace
            || self.page != crate::app::VULNERABILITIES
            || self.menu.is_some()
            || self.project_menu.is_some()
            || self.item_menu.is_some()
            || self.browser.is_some()
        {
            return false;
        }
        let state = &mut self.vulnerabilities;
        if state.searching {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => state.searching = false,
                code => {
                    state.query.key(code);
                    state.selected = 0;
                    state.scroll = 0;
                }
            }
            return true;
        }
        match key.code {
            KeyCode::Char('/') => {
                state.searching = true;
                true
            }
            KeyCode::Tab | KeyCode::BackTab => {
                state.focus = 1 - state.focus;
                true
            }
            KeyCode::Char('r') => {
                state.status.clear();
                true
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if state.focus == 0 {
                    state.selected =
                        (state.selected + 1).min(state.visible().len().saturating_sub(1));
                    state.scroll = 0;
                } else {
                    state.scroll = state
                        .scroll
                        .saturating_add(1)
                        .min(state.markdown.lines.len().saturating_sub(1));
                }
                true
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if state.focus == 0 {
                    state.selected = state.selected.saturating_sub(1);
                    state.scroll = 0;
                } else {
                    state.scroll = state.scroll.saturating_sub(1);
                }
                true
            }
            KeyCode::PageDown if state.focus == 1 => {
                state.scroll =
                    (state.scroll + 15).min(state.markdown.lines.len().saturating_sub(1));
                true
            }
            KeyCode::PageUp if state.focus == 1 => {
                state.scroll = state.scroll.saturating_sub(15);
                true
            }
            KeyCode::Enter => {
                if let Err(e) = self.open_vulnerability() {
                    self.message = e.to_string();
                }
                true
            }
            _ => false,
        }
    }
    fn open_vulnerability(&mut self) -> Result<()> {
        let finding = self
            .vulnerabilities
            .current()
            .context("Select a finding")?
            .clone();
        let ws = Workspace::with_store(self.store.clone());
        let project = self.current.as_ref().context("No project")?;
        let apk = project.apks.get(self.content.app).context("No APK")?;
        let app = ws.application(project, Some(&apk.package))?;
        let source = ws.source(&app, std::path::Path::new(&finding.evidence.file))?;
        ensure!(
            source.source_hash() == finding.evidence.source_hash,
            "Evidence source changed; review this finding against the new code"
        );
        self.content.preview(source.path)?;
        self.content.pin_current()?;
        self.activate_page(1);
        self.content.focus = 1;
        self.content.cursor = crate::annotations::Position {
            line: finding.evidence.start_line.saturating_sub(1),
            column: 0,
        };
        self.content.scroll = self.content.cursor.line.saturating_sub(3);
        Ok(())
    }
}
fn color(severity: Severity) -> Color {
    match severity {
        Severity::Critical => Color::LightRed,
        Severity::High => Color::Red,
        Severity::Medium => Color::Yellow,
        Severity::Low => Color::Cyan,
        Severity::Info => MUTED,
    }
}
pub(crate) fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let columns =
        Layout::horizontal([Constraint::Percentage(52), Constraint::Percentage(48)]).split(area);
    app.hits.push((columns[0], Action::VulnerabilityFocus(0)));
    app.hits.push((columns[1], Action::VulnerabilityFocus(1)));
    let state = &mut app.vulnerabilities;
    let title = if state.searching || !state.query.value.is_empty() {
        format!(
            "Vulnerabilities · /{}{}",
            state.query.value,
            if state.searching { "▏" } else { "" }
        )
    } else {
        format!(
            "Vulnerabilities ({}) · severity ↓",
            state.inventory.findings.len()
        )
    };
    let visible = state.visible();
    let rows = visible
        .iter()
        .map(|&i| {
            let item = &state.inventory.findings[i];
            Row::new(vec![
                Cell::from(item.data.severity.label())
                    .style(Style::default().fg(color(item.data.severity))),
                Cell::from(format!("{:.1}", item.data.cvss_score)),
                Cell::from(item.data.name.clone()),
            ])
        })
        .collect::<Vec<_>>();
    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Length(5),
            Constraint::Min(8),
        ],
    )
    .header(Row::new(["Severity", "CVSS", "Name"]).style(Style::default().fg(MUTED)))
    .row_highlight_style(Style::default().bg(SELECTED))
    .block(panel(&title, state.focus == 0));
    let mut selection =
        TableState::default().with_selected((!visible.is_empty()).then_some(state.selected));
    f.render_stateful_widget(table, columns[0], &mut selection);
    let inner = panel("", false).inner(columns[0]);
    for (slot, index) in (selection.offset()..visible.len())
        .take(inner.height.saturating_sub(1) as usize)
        .enumerate()
    {
        app.hits.push((
            Rect::new(inner.x, inner.y + 1 + slot as u16, inner.width, 1),
            Action::VulnerabilityRow(index),
        ));
    }

    let body = if let Some(item) = state.current() {
        format!(
            "## {}

**{} · CVSS {:.1}**{}

{}

Evidence: `{}` · lines {}–{}",
            item.data.name,
            item.data.severity.label(),
            item.data.cvss_score,
            item.data
                .cvss_vector
                .as_ref()
                .map(|v| format!(" · `{v}`"))
                .unwrap_or_default(),
            item.data.description,
            item.evidence.file,
            item.evidence.start_line,
            item.evidence.end_line
        )
    } else {
        let mut text="## Application findings

Select Static → Application Info → Name → Scan for vulnerabilities.

Saved findings appear here, highest severity first. An empty list does not establish that an application is secure.".to_string();
        if let Some(report) = &state.report {
            text.push_str(&report.markdown());
        }
        text
    };
    let block = panel("Vulnerability details", state.focus == 1);
    let inner = block.inner(columns[1]);
    f.render_widget(block, columns[1]);
    state.markdown.update(&body, inner.width);
    f.render_widget(
        Paragraph::new(state.markdown.lines.clone())
            .style(Style::default().fg(TEXT))
            .scroll((state.scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::Action,
        vulnerabilities::{Evidence, Finding, Input as FindingInput},
    };
    use crossterm::event::KeyModifiers;
    fn finding(id: u64, severity: Severity, score: f64) -> Finding {
        Finding {
            id,
            data: FindingInput {
                name: format!("{} finding", severity.label()),
                severity,
                cvss_score: score,
                cvss_vector: None,
                description: "## Description\n\n**Readable evidence**".into(),
            },
            evidence: Evidence {
                file: "sources/Main.java".into(),
                source_hash: "a".repeat(64),
                quote: "class Main {}".into(),
                start_line: 1,
                end_line: 1,
            },
            origin: "user".into(),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }
    #[test]
    fn findings_filter_paste_focus_and_quit_use_page_local_state() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.screen = Screen::Workspace;
        app.page = crate::app::VULNERABILITIES;
        app.vulnerabilities.inventory.findings = vec![
            finding(1, Severity::Low, 2.),
            finding(2, Severity::Critical, 9.8),
        ];
        assert_eq!(app.vulnerabilities.visible(), vec![1, 0]);
        let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut app, KeyCode::Char('/'));
        app.paste("Low");
        assert_eq!(app.vulnerabilities.visible(), vec![0]);
        press(&mut app, KeyCode::Enter);
        assert!(!app.vulnerabilities.searching);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.vulnerabilities.focus, 1);
        app.act(Action::Page(0));
        app.act(Action::Page(crate::app::VULNERABILITIES));
        assert_eq!(app.vulnerabilities.focus, 1);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 32)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("Readable evidence"));
        assert!(!text.contains("**Readable evidence**"));
        press(&mut app, KeyCode::Char('q'));
        assert!(app.quit);
    }
}
