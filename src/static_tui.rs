//! Static table menus share keyboard/mouse handling and keep row identities intact.
use crate::{
    app::{App, Screen},
    content::Content,
    search::Scope,
    table_filter::Filters,
    ui::{ACCENT, BG, SELECTED, TEXT, panel},
};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    widgets::{Clear, Paragraph},
};
use std::collections::BTreeSet;
#[derive(Clone, Copy)]
enum Field {
    Type,
    Exported,
    Status,
}
impl Field {
    fn title(self) -> &'static str {
        match self {
            Self::Type => "Type",
            Self::Exported => "Exported",
            Self::Status => "Status",
        }
    }
    fn value(self, f: &Filters) -> Option<&str> {
        match self {
            Self::Type => f.component_type.as_deref(),
            Self::Exported => f.exported.as_deref(),
            Self::Status => f.permission_status.as_deref(),
        }
    }
    fn set(self, f: &mut Filters, value: Option<String>) {
        match self {
            Self::Type => f.component_type = value,
            Self::Exported => f.exported = value,
            Self::Status => f.permission_status = value,
        }
    }
}
#[derive(Clone, Copy)]
enum Mode {
    Sort,
    Filter,
    Values(Field),
}
#[derive(Clone)]
enum Choice {
    Sort(usize),
    Field(Field),
    Value(Field, Option<String>),
    Clear,
}
pub struct TableMenu {
    module: usize,
    selected: usize,
    parent: usize,
    mode: Mode,
    anchor: (u16, u16),
    hits: Vec<(Rect, Choice)>,
}
fn sort_labels(module: usize) -> Vec<String> {
    let columns: &[&str] = if module == 2 {
        &["Type", "Name", "Exported"]
    } else {
        &["Permission", "Status", "Info", "Description"]
    };
    std::iter::once("Manifest order".into())
        .chain(
            columns
                .iter()
                .flat_map(|c| [format!("{c} ↑"), format!("{c} ↓")]),
        )
        .collect()
}
impl TableMenu {
    fn entries(&self, c: &Content) -> Vec<(String, Choice)> {
        match self.mode {
            Mode::Sort => sort_labels(self.module)
                .into_iter()
                .enumerate()
                .map(|(i, s)| (s, Choice::Sort(i)))
                .collect(),
            Mode::Filter => {
                let fields: &[Field] = if self.module == 2 {
                    &[Field::Type, Field::Exported]
                } else {
                    &[Field::Status]
                };
                fields
                    .iter()
                    .map(|f| {
                        (
                            format!(
                                "{}: {} ›",
                                f.title(),
                                f.value(&c.table_filters).unwrap_or("All")
                            ),
                            Choice::Field(*f),
                        )
                    })
                    .chain(std::iter::once(("Clear filters".into(), Choice::Clear)))
                    .collect()
            }
            Mode::Values(field) => {
                let values: BTreeSet<String> = match field {
                    Field::Type => c.components.iter().map(|c| c.kind.clone()).collect(),
                    Field::Exported => c.components.iter().map(|c| c.exported.clone()).collect(),
                    Field::Status => c.permissions.iter().map(|p| p.status.clone()).collect(),
                };
                std::iter::once(None)
                    .chain(values.into_iter().map(Some))
                    .map(|v| {
                        let checked = field.value(&c.table_filters) == v.as_deref();
                        (
                            format!(
                                "{} {}",
                                if checked { "✓" } else { " " },
                                v.as_deref().unwrap_or("All")
                            ),
                            Choice::Value(field, v),
                        )
                    })
                    .collect()
            }
        }
    }
    fn title(&self) -> &str {
        match self.mode {
            Mode::Sort => "Sort",
            Mode::Filter => "Filter",
            Mode::Values(f) => f.title(),
        }
    }
    fn back(&mut self) -> bool {
        if matches!(self.mode, Mode::Values(_)) {
            self.mode = Mode::Filter;
            self.selected = self.parent;
            self.hits.clear();
            true
        } else {
            false
        }
    }
}
impl App {
    fn static_selected_label(&self) -> Option<String> {
        self.search
            .as_ref()
            .and_then(|s| s.batch.hits.get(s.selected))
            .map(|h| h.label.clone())
    }
    fn refresh_static_table(&mut self, module: usize, selected: Option<String>) {
        self.content.reconcile_table_selection(module);
        if self.search.is_some() {
            self.run_search(false);
            if let Some(s) = &mut self.search {
                s.selected = selected
                    .and_then(|name| s.batch.hits.iter().position(|h| h.label == name))
                    .unwrap_or(0);
            }
        }
        if matches!(
            self.last_scope,
            Some(Scope::Components | Scope::Permissions)
        ) {
            self.last_hits.clear();
            self.last_scope = None;
        }
    }
    fn choose_static_menu(&mut self, mut menu: TableMenu, choice: Choice) -> Option<TableMenu> {
        match choice {
            Choice::Field(field) => {
                menu.parent = menu.selected;
                menu.mode = Mode::Values(field);
                menu.selected=menu.entries(&self.content).iter().position(|(_,choice)|matches!(choice,Choice::Value(_,v) if v.as_deref()==field.value(&self.content.table_filters))).unwrap_or(0);
                menu.hits.clear();
                Some(menu)
            }
            Choice::Sort(choice) => {
                let selected = self.static_selected_label();
                let c = &mut self.content;
                if menu.module == 2 {
                    c.row[2] =
                        c.table_orders[0].apply(&mut c.components, choice, c.row[2], 1, |r, i| {
                            match i {
                                0 => &r.kind,
                                1 => &r.name,
                                _ => &r.exported,
                            }
                        });
                } else {
                    c.row[4] =
                        c.table_orders[1].apply(&mut c.permissions, choice, c.row[4], 0, |r, i| {
                            match i {
                                0 => &r.permission,
                                1 => &r.status,
                                2 => &r.info,
                                _ => &r.description,
                            }
                        });
                }
                self.refresh_static_table(menu.module, selected);
                self.message = format!("Sorted by {}", sort_labels(menu.module)[choice]);
                None
            }
            Choice::Value(field, value) => {
                let selected = self.static_selected_label();
                field.set(&mut self.content.table_filters, value);
                self.refresh_static_table(menu.module, selected);
                self.message = format!(
                    "{} filter: {}",
                    field.title(),
                    field.value(&self.content.table_filters).unwrap_or("All")
                );
                None
            }
            Choice::Clear => {
                let selected = self.static_selected_label();
                let filters = &mut self.content.table_filters;
                if menu.module == 2 {
                    filters.component_type = None;
                    filters.exported = None;
                } else {
                    filters.permission_status = None;
                }
                self.refresh_static_table(menu.module, selected);
                self.message = "Filters cleared".into();
                None
            }
        }
    }
    pub(crate) fn static_table_key(&mut self, key: KeyEvent) -> bool {
        if let Some(mut menu) = self.static_menu.take() {
            if key.kind == KeyEventKind::Release {
                self.static_menu = Some(menu);
                return true;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                self.quit = true;
                return true;
            }
            let entries = menu.entries(&self.content);
            menu.selected = menu.selected.min(entries.len() - 1);
            match key.code {
                KeyCode::Esc | KeyCode::Left => {
                    if !menu.back() {
                        return true;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    menu.selected = (menu.selected + 1) % entries.len()
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    menu.selected = (menu.selected + entries.len() - 1) % entries.len()
                }
                KeyCode::Enter => {
                    let choice = entries[menu.selected].1.clone();
                    self.static_menu = self.choose_static_menu(menu, choice);
                    return true;
                }
                KeyCode::Right if matches!(entries[menu.selected].1, Choice::Field(_)) => {
                    let choice = entries[menu.selected].1.clone();
                    self.static_menu = self.choose_static_menu(menu, choice);
                    return true;
                }
                _ => (),
            }
            self.static_menu = Some(menu);
            return true;
        }
        if key.kind == KeyEventKind::Release
            || key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || self.rename.dialog.is_some()
            || self.deobfuscation.dialog.is_some()
            || self.workflow.active()
            || self.poc.capturing()
            || self.annotation_draft.is_some()
            || self.job.is_some()
            || self.screen != Screen::Workspace
            || self.page != 0
            || !matches!(self.content.focus, 2 | 4)
            || self.browser.is_some()
            || self.item_menu.is_some()
            || self.menu.is_some()
            || self.project_menu.is_some()
            || self.permission_popup
            || (self.ai.visible && self.ai.focused)
            || (self.logcat.visible && self.logcat.focused)
            || self.search.as_ref().is_some_and(|s| {
                s.editing || !matches!(s.scope, Scope::Components | Scope::Permissions)
            })
        {
            return false;
        }
        let mode = match key.code {
            KeyCode::Char('s') => Mode::Sort,
            KeyCode::Char('f') => Mode::Filter,
            _ => return false,
        };
        let module = self.content.focus;
        let scope = if module == 2 {
            Scope::Components
        } else {
            Scope::Permissions
        };
        let anchor = self
            .search_regions
            .iter()
            .find(|(s, _)| *s == scope)
            .map(|(_, r)| (r.x + 2, r.y + 1))
            .unwrap_or((4, 4));
        self.static_menu = Some(TableMenu {
            module,
            selected: if matches!(mode, Mode::Sort) {
                self.content.table_orders[usize::from(module == 4)].choice
            } else {
                0
            },
            parent: 0,
            mode,
            anchor,
            hits: vec![],
        });
        true
    }
    pub(crate) fn static_table_mouse(&mut self, event: MouseEvent) -> bool {
        let Some(mut menu) = self.static_menu.take() else {
            return false;
        };
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some((_, choice)) = menu
                .hits
                .iter()
                .find(|(r, _)| r.contains((event.column, event.row).into()))
            {
                let choice = choice.clone();
                if let Choice::Field(field) = choice {
                    menu.selected = match field {
                        Field::Type | Field::Status => 0,
                        Field::Exported => 1,
                    };
                }
                self.static_menu = self.choose_static_menu(menu, choice);
            }
        } else {
            self.static_menu = Some(menu);
        }
        true
    }
}
pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    let Some(menu) = &mut app.static_menu else {
        return;
    };
    let entries = menu.entries(&app.content);
    let bounds = f.area();
    let w = 30.min(bounds.width);
    let h = (entries.len() as u16 + 2).min(bounds.height);
    let rect = Rect::new(
        menu.anchor.0.min(bounds.right().saturating_sub(w)),
        menu.anchor.1.min(bounds.bottom().saturating_sub(h)),
        w,
        h,
    );
    f.render_widget(Clear, rect);
    let block = panel(menu.title(), true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    menu.hits.clear();
    let offset = menu
        .selected
        .saturating_sub(inner.height.saturating_sub(1) as usize);
    for (i, (label, choice)) in entries
        .into_iter()
        .enumerate()
        .skip(offset)
        .take(inner.height as usize)
    {
        let row = Rect::new(inner.x, inner.y + (i - offset) as u16, inner.width, 1);
        f.render_widget(
            Paragraph::new(format!(" {label}")).style(
                Style::default()
                    .fg(if i == menu.selected { ACCENT } else { TEXT })
                    .bg(if i == menu.selected { SELECTED } else { BG }),
            ),
            row,
        );
        menu.hits.push((row, choice));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, App) {
        let tmp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: tmp.path().join("index"),
            default_root: tmp.path().join("projects"),
        };
        let mut project = store.create("Tables", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "test.apk".into(),
            file: "Android/com.test/file.apk".into(),
            package: "com.test".into(),
            size: 0,
        });
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 0;
        app.content.focus = 2;
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><service android:name=".Zulu" android:exported="false"/><activity android:name=".Alpha" android:exported="true"/><receiver android:name=".Beta" android:exported="true"/></application></manifest>"#;
        app.content.components = crate::manifest::parse(xml, &Default::default()).unwrap().0;
        for (name, status) in [
            ("z.permission", "normal"),
            ("a.permission", "dangerous"),
            ("b.permission", "signature"),
        ] {
            app.content.permissions.push(crate::manifest::Permission {
                permission: name.into(),
                status: status.into(),
                info: name.into(),
                description: name.into(),
                protection_level: status.into(),
            });
        }
        (tmp, app)
    }
    fn key(app: &mut App, key: KeyCode) {
        app.key(KeyEvent::new(key, KeyModifiers::NONE));
    }
    #[test]
    fn sort_filter_and_actions_preserve_component_identity_and_manifest_order() {
        let (_tmp, mut app) = fixture();
        app.content.row[2] = 0;
        key(&mut app, KeyCode::Char('s'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.components[0].name, "com.test.Alpha");
        assert_eq!(
            app.content.components[app.content.row[2]].name,
            "com.test.Zulu"
        );
        key(&mut app, KeyCode::Char('/'));
        app.paste("Yes");
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.search.as_ref().unwrap().batch.hits.len(), 2);
        key(&mut app, KeyCode::Char('s'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        let s = app.search.as_ref().unwrap();
        assert_eq!(s.input.value, "Yes");
        assert_eq!(s.batch.hits[0].label, "com.test.Beta");
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Enter);
        assert!(app.item_menu.is_some());
        assert_eq!(
            app.content.components[app.content.row[2]].name,
            "com.test.Alpha"
        );
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('s'));
        app.static_menu.as_mut().unwrap().selected = 0;
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.components[0].name, "com.test.Zulu");
        assert_eq!(
            app.content.components[app.content.row[2]].name,
            "com.test.Alpha"
        );
    }
    #[test]
    fn permissions_sort_independently_and_sort_menu_is_modal() {
        let (_tmp, mut app) = fixture();
        app.content.focus = 4;
        key(&mut app, KeyCode::Char('s'));
        app.static_menu.as_mut().unwrap().selected = 3;
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.permissions[0].status, "dangerous");
        key(&mut app, KeyCode::Char('/'));
        app.paste("signature");
        key(&mut app, KeyCode::Tab);
        assert_eq!(
            app.search.as_ref().unwrap().batch.hits[0].label,
            "b.permission"
        );
        key(&mut app, KeyCode::Char('s'));
        let before = app.search.as_ref().unwrap().input.value.clone();
        app.paste("ignored");
        assert_eq!(app.search.as_ref().unwrap().input.value, before);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(64, 23)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .contains("Manifest order")
        );
        key(&mut app, KeyCode::Esc);
        assert!(app.static_menu.is_none());
        assert!(app.search.is_some());
    }
    fn choose_value(app: &mut App, field: Field, value: Option<&str>) {
        key(app, KeyCode::Char('f'));
        app.static_menu.as_mut().unwrap().selected = match field {
            Field::Type | Field::Status => 0,
            Field::Exported => 1,
        };
        key(app, KeyCode::Enter);
        let menu = app.static_menu.as_ref().unwrap();
        let index = menu
            .entries(&app.content)
            .iter()
            .position(|(_, c)| matches!(c,Choice::Value(_,v) if v.as_deref()==value))
            .unwrap();
        app.static_menu.as_mut().unwrap().selected = index;
        key(app, KeyCode::Enter);
    }
    #[test]
    fn categorical_component_filters_combine_with_search_and_handle_no_matches() {
        let (_tmp, mut app) = fixture();
        choose_value(&mut app, Field::Type, Some("service"));
        assert!(app.search.is_none());
        assert_eq!(app.content.visible_rows(2), [0]);
        key(&mut app, KeyCode::Down);
        assert_eq!(app.content.row[2], 0);
        key(&mut app, KeyCode::Char('/'));
        app.paste("Alpha");
        assert!(app.search.as_ref().unwrap().batch.hits.is_empty());
        key(&mut app, KeyCode::Esc);
        choose_value(&mut app, Field::Exported, Some("Yes"));
        assert!(app.content.visible_rows(2).is_empty());
        assert_eq!(app.content.row[2], usize::MAX);
        key(&mut app, KeyCode::Enter);
        assert!(app.item_menu.is_none());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .contains("No matching components")
        );
        key(&mut app, KeyCode::Char('f'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.visible_rows(2), [0, 1, 2]);
        assert!(app.content.table_filters.component_type.is_none());
        choose_value(&mut app, Field::Type, Some("activity"));
        key(&mut app, KeyCode::Char('s'));
        app.static_menu.as_mut().unwrap().selected = 4;
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.visible_rows(2), [2]);
        assert_eq!(app.content.row[2], 2);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(
            app.hits
                .iter()
                .any(|(_, a)| matches!(a, crate::app::Action::StaticRow(2, 2)))
        );
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.item_menu.as_ref().unwrap().row, 2);
    }
    #[test]
    fn status_menu_filters_exactly_and_escape_restores_parent_without_changes() {
        let (_tmp, mut app) = fixture();
        app.content.focus = 4;
        choose_value(&mut app, Field::Status, Some("signature"));
        assert_eq!(app.content.visible_rows(4), [2]);
        assert_eq!(app.content.row[4], 2);
        assert!(app.content.table_filters.component_type.is_none());
        key(&mut app, KeyCode::Char('f'));
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Esc);
        assert!(matches!(
            app.static_menu.as_ref().unwrap().mode,
            Mode::Filter
        ));
        key(&mut app, KeyCode::Esc);
        assert!(app.static_menu.is_none());
        assert_eq!(
            app.content.table_filters.permission_status.as_deref(),
            Some("signature")
        );
        key(&mut app, KeyCode::Char('/'));
        app.paste("normal");
        assert!(app.search.as_ref().unwrap().batch.hits.is_empty());
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('f'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.content.visible_rows(4), [0, 1, 2]);
    }
}
