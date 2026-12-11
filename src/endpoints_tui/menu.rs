//! Compact table-local action, sort and metadata-filter menus.
use super::*;
use crate::endpoints::{
    RequestFormat,
    view::{COLUMNS, FilterField},
};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Actions,
    Request,
    Table,
    Sort,
    Filter,
}
pub(super) struct Menu {
    kind: Kind,
    selected: usize,
    child: usize,
    in_child: bool,
    target: Option<String>,
}
enum Choice {
    Open,
    Send,
    Poc,
    Ai,
    Review,
    Export,
    Capture,
    CaptureStart(bool),
    CaptureStop,
    Copy(RequestFormat),
    Sort(usize),
    Field,
    Filter(FilterField, Option<String>),
    Clear,
}
struct Entry {
    label: String,
    choice: Choice,
}
fn checked(label: &str, yes: bool) -> String {
    format!("{} {label}", if yes { "✓" } else { " " })
}
fn sort_labels() -> Vec<String> {
    std::iter::once("Inventory order".into())
        .chain(
            COLUMNS
                .iter()
                .flat_map(|c| [format!("{c} ↑"), format!("{c} ↓")]),
        )
        .collect()
}
impl Menu {
    fn entries(&self, state: &State) -> Vec<Entry> {
        match self.kind {
            Kind::Actions => vec![
                Entry {
                    label: "Go to declaration".into(),
                    choice: Choice::Open,
                },
                Entry {
                    label: "Copy as Burp request".into(),
                    choice: Choice::Copy(RequestFormat::Burp),
                },
                Entry {
                    label: "Copy as curl".into(),
                    choice: Choice::Copy(RequestFormat::Curl),
                },
                Entry {
                    label: "Dynamic analysis ›".into(),
                    choice: Choice::Capture,
                },
                Entry {
                    label: "Add to PoC".into(),
                    choice: Choice::Poc,
                },
            ],
            Kind::Request => vec![
                Entry {
                    label: "Send request".into(),
                    choice: Choice::Send,
                },
                Entry {
                    label: "Add to PoC".into(),
                    choice: Choice::Poc,
                },
            ],
            Kind::Table => vec![
                Entry {
                    label: "AI ›".into(),
                    choice: Choice::Ai,
                },
                Entry {
                    label: "Export endpoints for Burp".into(),
                    choice: Choice::Export,
                },
                Entry {
                    label: format!(
                        "Dynamic analysis{} ›",
                        if state.capture.running() {
                            " · recording"
                        } else {
                            ""
                        }
                    ),
                    choice: Choice::Capture,
                },
            ],
            Kind::Sort => sort_labels()
                .into_iter()
                .enumerate()
                .map(|(i, label)| Entry {
                    label: checked(&label, state.view.sort == i),
                    choice: Choice::Sort(i),
                })
                .collect(),
            Kind::Filter => FilterField::ALL
                .into_iter()
                .map(|field| Entry {
                    label: format!(
                        "{}: {} ›",
                        field.label(),
                        state.view.filter(field).unwrap_or("All")
                    ),
                    choice: Choice::Field,
                })
                .chain(std::iter::once(Entry {
                    label: "Clear filters".into(),
                    choice: Choice::Clear,
                }))
                .collect(),
        }
    }
    fn children(&self, state: &State) -> Vec<Entry> {
        if self.kind == Kind::Table && self.selected == 0 {
            return vec![Entry {
                label: "Analyze and clean".into(),
                choice: Choice::Review,
            }];
        }
        if self.kind == Kind::Table && self.selected == 2
            || self.kind == Kind::Actions && self.selected == 3
        {
            return if state.capture.running() {
                vec![Entry {
                    label: "Stop capture".into(),
                    choice: Choice::CaptureStop,
                }]
            } else {
                vec![
                    Entry {
                        label: "Capture running application".into(),
                        choice: Choice::CaptureStart(false),
                    },
                    Entry {
                        label: "Spawn and capture".into(),
                        choice: Choice::CaptureStart(true),
                    },
                ]
            };
        }
        if self.kind != Kind::Filter {
            return vec![];
        }
        let Some(field) = FilterField::ALL.get(self.selected).copied() else {
            return vec![];
        };
        let values: BTreeSet<_> = state
            .inventory
            .endpoints
            .iter()
            .map(|e| field.value(e).to_owned())
            .collect();
        std::iter::once(None)
            .chain(values.into_iter().map(Some))
            .map(|v| Entry {
                label: checked(
                    v.as_deref().unwrap_or("All"),
                    state.view.filter(field) == v.as_deref(),
                ),
                choice: Choice::Filter(field, v),
            })
            .collect()
    }
    fn select_parent(&mut self, state: &State, selected: usize) {
        self.selected = selected;
        self.in_child = false;
        self.child = self.children(state).iter().position(|e| matches!(&e.choice, Choice::Filter(field, v) if state.view.filter(*field) == v.as_deref())).unwrap_or(0);
    }
}
impl State {
    pub(super) fn open_menu(&mut self, kind: Kind) {
        let target = self.selected().map(|e| e.id.clone());
        if kind == Kind::Actions && target.is_none() {
            return;
        }
        let mut menu = Menu {
            kind,
            selected: if kind == Kind::Sort {
                self.view.sort
            } else {
                0
            },
            child: 0,
            in_child: false,
            target,
        };
        let selected = menu.selected;
        menu.select_parent(self, selected);
        self.menu = Some(menu);
    }
    pub(super) fn reconcile_selection(&mut self, id: Option<&str>) {
        self.selected = id
            .and_then(|id| {
                self.visible()
                    .iter()
                    .position(|i| self.inventory.endpoints[*i].id == id)
            })
            .unwrap_or(0);
        self.scroll = 0;
    }
}
impl App {
    pub(super) fn endpoints_menu_choice(&mut self, index: usize, child: bool) -> Result<()> {
        let Some(mut menu) = self.endpoints.menu.take() else {
            return Ok(());
        };
        let entries = if child {
            menu.children(&self.endpoints)
        } else {
            menu.entries(&self.endpoints)
        };
        let Some(entry) = entries.into_iter().nth(index) else {
            self.endpoints.menu = Some(menu);
            return Ok(());
        };
        let selected = self.endpoints.selected().map(|e| e.id.clone());
        match entry.choice {
            Choice::Ai | Choice::Capture | Choice::Field => {
                menu.select_parent(&self.endpoints, index);
                menu.in_child = true;
                self.endpoints.menu = Some(menu);
            }
            Choice::CaptureStart(spawn) => self.endpoints_action(Command::CaptureStart(spawn)),
            Choice::CaptureStop => self.endpoints_action(Command::CaptureStop),
            Choice::Send => self.endpoints_action(Command::SendRequest),
            Choice::Poc => self.endpoints_action(if menu.kind == Kind::Request {
                Command::RequestPoc
            } else {
                Command::EndpointPoc
            }),
            Choice::Review => self.endpoints_action(Command::ReviewAi),
            Choice::Export => self.endpoints_action(Command::Export),
            Choice::Sort(choice) => {
                self.endpoints.view.sort = choice;
                self.endpoints.reconcile_selection(selected.as_deref());
            }
            Choice::Filter(field, value) => {
                self.endpoints.view.set_filter(field, value);
                self.endpoints.reconcile_selection(selected.as_deref());
            }
            Choice::Clear => {
                self.endpoints.view.clear_filters();
                self.endpoints.reconcile_selection(selected.as_deref());
            }
            Choice::Open | Choice::Copy(_) => {
                let id = menu.target.as_deref().context("No endpoint selected")?;
                let endpoint = self
                    .endpoints
                    .inventory
                    .endpoints
                    .iter()
                    .find(|e| e.id == id)
                    .context("Endpoint changed; reopen its actions menu")?;
                match entry.choice {
                    Choice::Open => {
                        let evidence = endpoint
                            .evidence
                            .clone()
                            .context("This endpoint has no declaration location")?;
                        self.open_endpoint_declaration(evidence)?;
                    }
                    Choice::Copy(format) => {
                        let id = endpoint.id.clone();
                        let (ws, app) = self.endpoints_context()?;
                        let text = ws.api_endpoint_request(&app, &id, format)?;
                        self.copy_text(text);
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok(())
    }
    pub(super) fn endpoints_menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(mut menu) = self.endpoints.menu.take() else {
            return false;
        };
        let entries = menu.entries(&self.endpoints);
        let children = menu.children(&self.endpoints);
        let len = if menu.in_child {
            children.len()
        } else {
            entries.len()
        }
        .max(1);
        let selected = if menu.in_child {
            menu.child
        } else {
            menu.selected
        };
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Left | KeyCode::BackTab if menu.in_child => {
                menu.in_child = false;
                self.endpoints.menu = Some(menu);
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Up | KeyCode::Char('k') => {
                let next = if matches!(key.code, KeyCode::Down | KeyCode::Char('j')) {
                    (selected + 1) % len
                } else {
                    (selected + len - 1) % len
                };
                if menu.in_child {
                    menu.child = next;
                } else {
                    menu.select_parent(&self.endpoints, next);
                }
                self.endpoints.menu = Some(menu);
            }
            KeyCode::Right | KeyCode::Tab if !children.is_empty() => {
                menu.in_child = !menu.in_child;
                self.endpoints.menu = Some(menu);
            }
            KeyCode::Enter => {
                let child = menu.in_child;
                self.endpoints.menu = Some(menu);
                self.endpoints_action(Command::MenuChoice(selected, child));
            }
            _ => self.endpoints.menu = Some(menu),
        }
        true
    }
    /// While a dropdown is open, mouse input cannot activate the table underneath it.
    pub(crate) fn endpoints_mouse(&mut self, event: MouseEvent) -> bool {
        if self.screen != Screen::Workspace
            || self.page != crate::app::API
            || self.endpoints.menu.is_none()
        {
            return false;
        }
        if self.ai.visible && self.ai.area.contains((event.column, event.row).into())
            || self.logcat.visible && self.logcat_area.contains((event.column, event.row).into())
        {
            return false;
        }
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains((event.column, event.row).into()))
            .map(|(_, a)| *a);
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(Action::Endpoints(
                    command @ (Command::MenuChoice(..) | Command::MenuDismiss),
                )) = hit
                {
                    self.endpoints_action(command);
                } else {
                    self.endpoints.menu = None;
                }
            }
            MouseEventKind::Moved => {
                if let Some(Action::Endpoints(Command::MenuChoice(index, child))) = hit
                    && let Some(mut menu) = self.endpoints.menu.take()
                {
                    if child {
                        menu.child = index;
                        menu.in_child = true;
                    } else {
                        menu.select_parent(&self.endpoints, index);
                    }
                    self.endpoints.menu = Some(menu);
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                self.endpoints_menu_key(KeyEvent::new(
                    if event.kind == MouseEventKind::ScrollDown {
                        KeyCode::Down
                    } else {
                        KeyCode::Up
                    },
                    KeyModifiers::NONE,
                ));
            }
            _ => {}
        }
        true
    }
}

fn popup(bounds: Rect, x: u16, y: u16, entries: &[Entry]) -> Rect {
    let width = entries
        .iter()
        .map(|e| unicode_width::UnicodeWidthStr::width(e.label.as_str()) as u16)
        .max()
        .unwrap_or(20)
        .saturating_add(4)
        .min(bounds.width);
    let height = (entries.len() as u16).saturating_add(2).min(bounds.height);
    Rect::new(
        x.min(bounds.right().saturating_sub(width)).max(bounds.x),
        y.min(bounds.bottom().saturating_sub(height)).max(bounds.y),
        width,
        height,
    )
}
fn draw_entries(
    f: &mut Frame,
    hits: &mut Vec<(Rect, Action)>,
    rect: Rect,
    title: &str,
    entries: &[Entry],
    selected: usize,
    child: bool,
) {
    f.render_widget(Clear, rect);
    let block = panel(title, true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let offset = selected.saturating_sub(inner.height.saturating_sub(1) as usize);
    for (index, entry) in entries
        .iter()
        .enumerate()
        .skip(offset)
        .take(inner.height as usize)
    {
        let row = Rect::new(inner.x, inner.y + (index - offset) as u16, inner.width, 1);
        f.render_widget(
            Paragraph::new(clean(&entry.label)).style(if index == selected {
                Style::default().fg(ACCENT).bg(SELECTED)
            } else {
                Style::default().fg(TEXT)
            }),
            row,
        );
        hits.push((row, Action::Endpoints(Command::MenuChoice(index, child))));
    }
}
pub(super) fn draw(f: &mut Frame, app: &mut App, bounds: Rect) {
    let state = &app.endpoints;
    let Some(menu) = &state.menu else {
        return;
    };
    let entries = menu.entries(state);
    let children = menu.children(state);
    let anchor = if menu.kind == Kind::Request {
        (state.request_area.x + 1, state.request_area.y + 1)
    } else {
        state.menu_anchor
    };
    let rect = popup(bounds, anchor.0, anchor.1, &entries);
    app.hits
        .push((bounds, Action::Endpoints(Command::MenuDismiss)));
    draw_entries(
        f,
        &mut app.hits,
        rect,
        match menu.kind {
            Kind::Actions => "Endpoint actions",
            Kind::Request => "Request actions",
            Kind::Table => "Table actions",
            Kind::Sort => "Sort",
            Kind::Filter => "Filter",
        },
        &entries,
        menu.selected,
        false,
    );
    if !children.is_empty() {
        let child = popup(
            bounds,
            rect.right(),
            rect.y.saturating_add(1 + menu.selected as u16),
            &children,
        );
        // On narrow terminals prefer a stacked submenu over one that hides its parent.
        let child = if child.x < rect.right() {
            popup(bounds, rect.x, rect.bottom(), &children)
        } else {
            child
        };
        draw_entries(
            f,
            &mut app.hits,
            child,
            if menu.kind == Kind::Table || menu.kind == Kind::Actions {
                if menu.kind == Kind::Table && menu.selected == 0 {
                    "AI"
                } else {
                    "Dynamic analysis"
                }
            } else {
                FilterField::ALL[menu.selected].label()
            },
            &children,
            menu.child,
            true,
        );
    }
}
