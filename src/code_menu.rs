//! One contextual selection menu for Decompiler and Dynamic, sharing the annotation store.
use crate::{
    annotations::{self, Annotations, Category, Position},
    app::{AnnotationDraft, App},
    input::Input,
    ui::{ACCENT, BG, SELECTED, TEXT, panel},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
use std::path::PathBuf;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Decompiler,
    Dynamic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    Highlight,
    Ai,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Highlight,
    Remove,
    Copy,
    Report,
    AddPoc,
    Builtin,
    Ai,
}
impl Entry {
    fn label(self) -> &'static str {
        match self {
            Self::Highlight => "Highlight              ›",
            Self::Remove => "Remove highlight",
            Self::Copy => "Copy",
            Self::Report => "Save as report data",
            Self::AddPoc => "Add to PoC",
            Self::Builtin => "Save in Built-in Scripts",
            Self::Ai => "AI                     ›",
        }
    }
    fn branch(self) -> Option<Branch> {
        match self {
            Self::Highlight => Some(Branch::Highlight),
            Self::Ai => Some(Branch::Ai),
            _ => None,
        }
    }
}
#[derive(Clone, Copy)]
enum Hit {
    Root(Entry),
    Child(usize),
    Dismiss,
}
pub struct Menu {
    target: Target,
    selected: usize,
    entries: Vec<Entry>,
    child: Option<(Branch, usize)>,
    child_focus: bool,
    file: PathBuf,
    hash: String,
    anchor: (u16, u16),
    hits: Vec<(Rect, Hit)>,
}
impl Menu {
    fn select_root(&mut self, index: usize) {
        self.selected = index;
        let branch = self.entries.get(index).and_then(|entry| entry.branch());
        self.child = branch.map(|branch| {
            self.child
                .filter(|(current, _)| *current == branch)
                .unwrap_or((branch, 0))
        });
        self.child_focus = false;
    }
    fn sync_entries(&mut self, entries: Vec<Entry>) {
        let selected = self.entries.get(self.selected).copied();
        self.selected = selected
            .and_then(|entry| entries.iter().position(|e| *e == entry))
            .unwrap_or(0);
        self.entries = entries;
    }
}
pub struct SourcePin {
    target: Target,
    file: PathBuf,
    hash: String,
    store: Annotations,
}
struct Source {
    root: PathBuf,
    file: PathBuf,
    code: Vec<String>,
    cursor: Position,
}
impl App {
    fn code_source(&self, target: Target) -> Result<Source> {
        match target {
            Target::Decompiler => Ok(Source {
                root: self.content.root.clone(),
                file: self
                    .content
                    .opened
                    .clone()
                    .context("Open a source file first")?,
                code: self.content.code.clone(),
                cursor: self.content.cursor,
            }),
            Target::Dynamic => {
                let tab = &self.dynamic.config.tabs[self.dynamic.config.active];
                let script = &tab.scripts[tab.selected_script];
                Ok(Source {
                    root: self.dynamic.base.join("Dynamic"),
                    file: crate::dynamic::script_path(&self.dynamic.base, tab.id, &script.name)?,
                    code: annotations::normalize(self.dynamic.source()),
                    cursor: self.dynamic.expanded_position(),
                })
            }
        }
    }
    fn code_range(&self, target: Target, code: &[String]) -> Result<(Position, Position)> {
        let (start, mut end) = match target {
            Target::Decompiler => self.content.selection().context("Select code first")?,
            Target::Dynamic => {
                let view = self
                    .dynamic
                    .visual
                    .as_ref()
                    .context("Select script code first")?;
                let (a, b) = view.selection().context("Select script code first")?;
                let expand = |p: Position| Position {
                    column: view
                        .code
                        .get(p.line)
                        .map(|line| {
                            line.chars()
                                .take(p.column)
                                .map(|c| {
                                    if c == '\t' {
                                        4
                                    } else if c.is_control() {
                                        0
                                    } else {
                                        1
                                    }
                                })
                                .sum()
                        })
                        .unwrap_or(0),
                    ..p
                };
                (expand(a), expand(b))
            }
        };
        if end.line == code.len() && end.column == 0 && !code.is_empty() {
            end = Position {
                line: code.len() - 1,
                column: code.last().unwrap().chars().count(),
            };
        }
        ensure!(
            start < end && annotations::quote(code, start, end).is_some(),
            "Select some code first"
        );
        Ok((start, end))
    }
    fn marks_at_cursor(&self, target: Target) -> bool {
        let (marks, p) = match target {
            Target::Decompiler => (&self.content.annotations, self.content.cursor),
            Target::Dynamic => (&self.dynamic.annotations, self.dynamic.expanded_position()),
        };
        marks.category_at(p.line, p.column).is_some()
    }
    pub(crate) fn open_code_menu(&mut self, target: Target, anchor: Option<(u16, u16)>) {
        if target == Target::Dynamic {
            self.dynamic.reload_annotations();
        }
        match self.code_source(target) {
            Ok(source) => {
                self.content.annotation_popup = None;
                self.item_menu = None;
                self.code_menu = Some(Menu {
                    target,
                    selected: 0,
                    entries: self.menu_entries(target),
                    child: self
                        .menu_entries(target)
                        .first()
                        .and_then(|entry| entry.branch())
                        .map(|branch| (branch, 0)),
                    child_focus: false,
                    file: source.file,
                    hash: annotations::source_hash(&source.code),
                    anchor: anchor.unwrap_or(if target == Target::Dynamic {
                        (
                            self.dynamic.editor_area.x + 2,
                            self.dynamic.editor_area.y + 1,
                        )
                    } else {
                        (self.code_area.x + 2, self.code_area.y + 1)
                    }),
                    hits: vec![],
                });
            }
            Err(e) => self.message = format!("{e:#}"),
        }
    }
    fn menu_entries(&self, target: Target) -> Vec<Entry> {
        let mut entries = vec![Entry::Highlight];
        if self.marks_at_cursor(target) {
            entries.push(Entry::Remove);
        }
        entries.extend([Entry::Copy, Entry::Report, Entry::AddPoc]);
        if target == Target::Dynamic {
            entries.push(Entry::Builtin);
        }
        entries.push(Entry::Ai);
        entries
    }
    fn begin_code_highlight(&mut self, target: Target, category: Category) -> Result<()> {
        if target == Target::Dynamic {
            self.dynamic.save()?;
        }
        let source = self.code_source(target)?;
        let (start, end) = self.code_range(target, &source.code)?;
        let store = Annotations::load(&source.root, &source.file, &source.code);
        let description = store
            .items
            .iter()
            .find(|a| a.active && a.start == start && a.end == end)
            .map(|a| a.description.clone())
            .unwrap_or_default();
        self.annotation_draft = Some(AnnotationDraft {
            category,
            start,
            end,
            input: Input::new(description),
            source: Some(SourcePin {
                target,
                file: source.file,
                hash: annotations::source_hash(&source.code),
                store,
            }),
        });
        Ok(())
    }
    pub(crate) fn save_code_highlight(&mut self, draft: &mut AnnotationDraft) -> Result<()> {
        let pin = draft.source.as_mut().context("No annotation source")?;
        let source = self.code_source(pin.target)?;
        ensure!(
            source.file == pin.file && annotations::source_hash(&source.code) == pin.hash,
            "Source changed; cancel and select the code again"
        );
        pin.store.apply_description(
            draft.category,
            draft.start,
            draft.end,
            draft.input.value.clone(),
            &source.code,
        )?;
        match pin.target {
            Target::Decompiler => {
                self.content.annotations = std::mem::take(&mut pin.store);
                self.content.anchor = None;
                self.content.pin_current()?;
            }
            Target::Dynamic => {
                self.dynamic.annotations = std::mem::take(&mut pin.store);
                self.dynamic.visual = None;
            }
        }
        Ok(())
    }
    pub(crate) fn remove_cursor_highlight(&mut self, target: Target) -> Result<()> {
        if target == Target::Dynamic {
            self.dynamic.save()?;
        }
        let source = self.code_source(target)?;
        let mut store = Annotations::load(&source.root, &source.file, &source.code);
        let index = store
            .items
            .iter()
            .rposition(|a| a.active && a.start <= source.cursor && source.cursor < a.end)
            .context("Cursor is not in highlighted code")?;
        store.remove(index, &source.code)?;
        match target {
            Target::Decompiler => {
                self.content.annotations = store;
                self.content.anchor = None;
            }
            Target::Dynamic => {
                self.dynamic.annotations = store;
                self.dynamic.visual = None;
            }
        }
        self.message = "Removed highlight".into();
        Ok(())
    }
    fn execute_code_entry(&mut self, target: Target, entry: Entry) -> Result<()> {
        match entry {
            Entry::Remove => self.remove_cursor_highlight(target)?,
            Entry::Copy => {
                if target == Target::Decompiler {
                    self.copy_code_selection();
                } else {
                    let code = self
                        .dynamic
                        .selected_text()
                        .context("Select script code first")?;
                    self.copy_text(code);
                }
            }
            Entry::Report => self.save_code_report(target == Target::Dynamic),
            Entry::AddPoc => {
                if target == Target::Decompiler {
                    self.add_selected_decompiler_to_poc();
                } else {
                    let code = self
                        .dynamic
                        .selected_text()
                        .context("Select script code first")?;
                    self.send_to_poc(crate::poc::CellInput::new(
                        "Frida step",
                        crate::poc::Kind::Frida,
                        code,
                    ));
                }
            }
            Entry::Builtin => {
                let code = self
                    .dynamic
                    .selected_text()
                    .context("Select script code first")?;
                self.ask_workflow(crate::workflow_tui::Kind::SaveBuiltin(code));
            }
            Entry::Highlight | Entry::Ai => (),
        }
        Ok(())
    }
    fn choose_code_menu(&mut self, mut menu: Menu, child: Option<usize>) -> Result<Option<Menu>> {
        let source = self.code_source(menu.target)?;
        ensure!(
            source.file == menu.file && annotations::source_hash(&source.code) == menu.hash,
            "Source changed; reopen the code menu"
        );
        if let Some(index) = child {
            match menu.child.context("Open a submenu first")?.0 {
                Branch::Highlight => self.begin_code_highlight(
                    menu.target,
                    *annotations::CATEGORIES.get(index).context("No category")?,
                )?,
                Branch::Ai => match (menu.target, index) {
                    (Target::Decompiler, 0) => self.ai_selected_code(),
                    (Target::Decompiler, 1) => {
                        let (start, end) = self.content.selection().context("Select code first")?;
                        self.ai_write_poc(crate::api::AiPocScope::Selection { start, end });
                    }
                    (Target::Dynamic, 0) => self.ai_dynamic_selection(),
                    (Target::Dynamic, 1) => self.ai_dynamic_poc(),
                    _ => (),
                },
            }
            return Ok(None);
        }
        let entry = *self
            .menu_entries(menu.target)
            .get(menu.selected)
            .context("No menu item")?;
        if let Some(branch) = entry.branch() {
            menu.child = Some((branch, 0));
            menu.child_focus = true;
            return Ok(Some(menu));
        }
        self.execute_code_entry(menu.target, entry)?;
        Ok(None)
    }
    pub(crate) fn code_menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(mut menu) = self.code_menu.take() else {
            return false;
        };
        if key.kind == KeyEventKind::Release {
            self.code_menu = Some(menu);
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return true;
        }
        if !matches!(key.code, KeyCode::Esc | KeyCode::Left | KeyCode::Char('h'))
            && self.code_source(menu.target).is_ok_and(|s| {
                s.file != menu.file || annotations::source_hash(&s.code) != menu.hash
            })
        {
            self.message = "Source changed; reopen the code menu".into();
            return true;
        }
        menu.sync_entries(self.menu_entries(menu.target));
        let entries = menu.entries.clone();
        let result = (|| -> Result<Option<Menu>> {
            match key.code {
                KeyCode::Esc if !menu.child_focus => return Ok(None),
                KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => {
                    if menu.child.take().is_none() {
                        return Ok(None);
                    }
                    menu.child_focus = false;
                }
                KeyCode::Char('a') => return Ok(None),
                KeyCode::Up | KeyCode::Char('k') => {
                    if let Some((branch, index)) = menu.child.as_mut().filter(|_| menu.child_focus)
                    {
                        let n = if *branch == Branch::Highlight { 6 } else { 2 };
                        *index = (*index + n - 1) % n;
                    } else {
                        menu.select_root((menu.selected + entries.len() - 1) % entries.len());
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if let Some((branch, index)) = menu.child.as_mut().filter(|_| menu.child_focus)
                    {
                        let n = if *branch == Branch::Highlight { 6 } else { 2 };
                        *index = (*index + 1) % n;
                    } else {
                        menu.select_root((menu.selected + 1) % entries.len());
                    }
                }
                KeyCode::Enter => {
                    let child = menu.child.filter(|_| menu.child_focus).map(|(_, i)| i);
                    return self.choose_code_menu(menu, child);
                }
                KeyCode::Right | KeyCode::Char('l') if !menu.child_focus => {
                    if entries[menu.selected].branch().is_some() {
                        return self.choose_code_menu(menu, None);
                    }
                }
                KeyCode::Char(c @ '1'..='6') => {
                    menu.child = Some((Branch::Highlight, 0));
                    return self.choose_code_menu(menu, Some(c as usize - '1' as usize));
                }
                KeyCode::Char('y') => {
                    self.execute_code_entry(menu.target, Entry::Copy)?;
                    return Ok(None);
                }
                KeyCode::Char('d') if self.marks_at_cursor(menu.target) => {
                    self.execute_code_entry(menu.target, Entry::Remove)?;
                    return Ok(None);
                }
                _ => (),
            }
            Ok(Some(menu))
        })();
        match result {
            Ok(menu) => self.code_menu = menu,
            Err(e) => self.message = format!("{e:#}"),
        }
        true
    }
    pub(crate) fn code_menu_mouse(&mut self, event: MouseEvent) -> bool {
        let Some(mut menu) = self.code_menu.take() else {
            return false;
        };
        let hit = menu
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains((event.column, event.row).into()))
            .map(|(_, h)| *h);
        if event.kind == MouseEventKind::Moved {
            match hit {
                Some(Hit::Root(entry)) => {
                    menu.sync_entries(self.menu_entries(menu.target));
                    if let Some(index) = menu.entries.iter().position(|e| *e == entry) {
                        menu.select_root(index);
                    }
                }
                Some(Hit::Child(i)) => {
                    if let Some((_, selected)) = &mut menu.child {
                        menu.child_focus = true;
                        *selected = i;
                    }
                }
                _ => (),
            }
            self.code_menu = Some(menu);
            return true;
        }
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            self.code_menu = Some(menu);
            return true;
        }
        let result = match hit {
            Some(Hit::Root(entry)) => {
                menu.sync_entries(self.menu_entries(menu.target));
                if let Some(index) = menu.entries.iter().position(|e| *e == entry) {
                    menu.selected = index;
                    self.choose_code_menu(menu, None)
                } else {
                    Ok(Some(menu))
                }
            }
            Some(Hit::Child(index)) => self.choose_code_menu(menu, Some(index)),
            _ => Ok(None),
        };
        match result {
            Ok(menu) => self.code_menu = menu,
            Err(e) => self.message = format!("{e:#}"),
        }
        true
    }
}
pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    let Some(mut menu) = app.code_menu.take() else {
        return;
    };
    menu.sync_entries(app.menu_entries(menu.target));
    let entries = menu.entries.clone();
    let bounds = f.area();
    let width = 29.min(bounds.width);
    let height = (entries.len() as u16 + 2).min(bounds.height);
    let area = Rect::new(
        menu.anchor.0.min(bounds.right().saturating_sub(width)),
        menu.anchor.1.min(bounds.bottom().saturating_sub(height)),
        width,
        height,
    );
    f.render_widget(Clear, area);
    let block = panel("Code selection", true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    menu.hits = vec![(bounds, Hit::Dismiss), (area, Hit::Dismiss)];
    for (index, entry) in entries.iter().enumerate().take(inner.height as usize) {
        let row = Rect::new(inner.x, inner.y + index as u16, inner.width, 1);
        f.render_widget(
            Paragraph::new(format!(" {}", entry.label())).style(
                Style::default()
                    .fg(if index == menu.selected { ACCENT } else { TEXT })
                    .bg(if index == menu.selected { SELECTED } else { BG }),
            ),
            row,
        );
        menu.hits.push((row, Hit::Root(*entry)));
    }
    if let Some((branch, selected)) = menu.child {
        let labels: Vec<(String, ratatui::style::Color)> = match branch {
            Branch::Highlight => annotations::CATEGORIES
                .iter()
                .map(|c| (format!("● {}", c.label()), c.color()))
                .collect(),
            Branch::Ai => vec![("Analyze".into(), ACCENT), ("Write PoC".into(), ACCENT)],
        };
        let w = 25.min(bounds.width);
        let h = (labels.len() as u16 + 2).min(bounds.height);
        let x = if w <= bounds.right().saturating_sub(area.right()) {
            area.right()
        } else {
            area.x.saturating_sub(w)
        };
        let y = (inner.y + menu.selected as u16).min(bounds.bottom().saturating_sub(h));
        let rect = Rect::new(x, y, w, h);
        f.render_widget(Clear, rect);
        let block = panel(
            if branch == Branch::Highlight {
                "Highlight"
            } else {
                "AI"
            },
            true,
        );
        let inside = block.inner(rect);
        f.render_widget(block, rect);
        menu.hits.push((rect, Hit::Dismiss));
        for (index, (label, color)) in labels.into_iter().enumerate().take(inside.height as usize) {
            let row = Rect::new(inside.x, inside.y + index as u16, inside.width, 1);
            f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!(" {label}"),
                    Style::default().fg(color),
                )))
                .style(Style::default().bg(if index == selected {
                    SELECTED
                } else {
                    BG
                })),
                row,
            );
            menu.hits.push((row, Hit::Child(index)));
        }
    }
    app.code_menu = Some(menu);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::Screen,
        store::{Apk, Store},
    };
    fn fixture() -> (tempfile::TempDir, App, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Menus", &store.default_root, &[]).unwrap();
        project.apks.push(Apk {
            name: "file.apk".into(),
            file: "Android/com.test/file.apk".into(),
            package: "com.test".into(),
            size: 0,
        });
        let base = project.path.join("Android/com.test");
        let root = base.join("Decompiler");
        std::fs::create_dir_all(root.join("sources")).unwrap();
        let file = root.join("sources/Main.java");
        std::fs::write(&file, "class Main {\n void test() {}\n}\n").unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = root;
        app.content.open(file.clone()).unwrap();
        app.content.focus = 1;
        app.dynamic.load(base).unwrap();
        app.dynamic.config.tabs[0].scripts[0].source =
            "const café = 1;\nconsole.log(café);\n".into();
        app.dynamic.dirty = true;
        app.dynamic.save().unwrap();
        (temp, app, file)
    }
    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    fn draw(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect()
    }
    #[test]
    fn root_has_requested_order_and_submenus_navigate_without_acting() {
        let (_temp, mut app, _) = fixture();
        app.open_code_menu(Target::Decompiler, None);
        assert_eq!(
            app.menu_entries(Target::Decompiler),
            [
                Entry::Highlight,
                Entry::Copy,
                Entry::Report,
                Entry::AddPoc,
                Entry::Ai
            ]
        );
        let root = draw(&mut app, 120, 35);
        assert!(root.contains("Highlight") && root.contains("AI") && root.contains("Needs Review"));
        press(&mut app, KeyCode::Right);
        let child = draw(&mut app, 120, 35);
        assert!(child.contains("Needs Review") && child.contains("Vulnerability"));
        press(&mut app, KeyCode::Right);
        assert!(app.annotation_draft.is_none());
        press(&mut app, KeyCode::Esc);
        assert!(app.code_menu.as_ref().unwrap().child.is_none());
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Enter);
        let child = draw(&mut app, 64, 23);
        assert!(child.contains("Analyze") && child.contains("Write PoC"));
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Esc);
        assert!(app.code_menu.is_none());
        assert!(app.ai.run.is_none());
    }
    #[test]
    fn keyboard_selection_previews_branches_for_both_editors_without_executing() {
        for target in [Target::Decompiler, Target::Dynamic] {
            let (_temp, mut app, _) = fixture();
            app.open_code_menu(target, None);
            assert_eq!(
                app.code_menu.as_ref().unwrap().child,
                Some((Branch::Highlight, 0))
            );
            assert!(!app.code_menu.as_ref().unwrap().child_focus);
            press(&mut app, KeyCode::Up);
            let menu = app.code_menu.as_ref().unwrap();
            assert_eq!(menu.entries[menu.selected], Entry::Ai);
            assert_eq!(menu.child, Some((Branch::Ai, 0)));
            assert!(draw(&mut app, 120, 35).contains("Write PoC"));
            assert!(app.annotation_draft.is_none() && app.ai.run.is_none());
            press(&mut app, KeyCode::Up);
            assert!(app.code_menu.as_ref().unwrap().child.is_none());
            press(&mut app, KeyCode::Esc);
            assert!(app.code_menu.is_none());
        }
    }
    #[test]
    fn decompiler_remove_visibility_tracks_cursor() {
        let (_temp, mut app, file) = fixture();
        app.content.set_cursor(Position { line: 1, column: 1 });
        app.content.visual(true);
        app.open_code_menu(Target::Decompiler, None);
        press(&mut app, KeyCode::Char('4'));
        app.paste("Review method");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.content.annotations.items.len(), 1);
        app.content.set_cursor(Position { line: 0, column: 0 });
        app.open_code_menu(Target::Decompiler, None);
        assert!(
            !app.menu_entries(Target::Decompiler)
                .contains(&Entry::Remove)
        );
        press(&mut app, KeyCode::Char('d'));
        assert_eq!(app.content.annotations.items.len(), 1);
        press(&mut app, KeyCode::Esc);
        app.content.set_cursor(Position { line: 1, column: 2 });
        app.open_code_menu(Target::Decompiler, None);
        assert_eq!(app.menu_entries(Target::Decompiler)[1], Entry::Remove);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(app.content.annotations.items.is_empty());
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            "class Main {\n void test() {}\n}\n"
        );
    }
    #[test]
    fn dynamic_highlights_descriptions_and_removal_survive_reload_without_editing_source() {
        let (_temp, mut app, _) = fixture();
        app.page = 2;
        app.dynamic.focus = 2;
        app.dynamic.cursor = 0;
        app.dynamic.begin_selection(true);
        let original = app.dynamic.source().to_owned();
        app.open_code_menu(Target::Dynamic, None);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert!(app.annotation_draft.is_some());
        app.paste("Frida review");
        press(&mut app, KeyCode::Enter);
        assert!(app.annotation_draft.is_none(), "{}", app.message);
        app.dynamic.reload_annotations();
        assert_eq!(app.dynamic.annotations.items.len(), 1);
        assert_eq!(app.dynamic.annotations.items[0].description, "Frida review");
        assert_eq!(app.dynamic.source(), original);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.bg == Category::NeedsReview.background())
        );
        app.dynamic.cursor = 0;
        app.open_code_menu(Target::Dynamic, None);
        assert!(app.menu_entries(Target::Dynamic).contains(&Entry::Remove));
        for (size_w, size_h) in [(64, 23), (140, 40)] {
            let text = draw(&mut app, size_w, size_h);
            assert!(text.contains("Remove highlight"));
        }
        let hit = app
            .code_menu
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::Root(Entry::Remove)))
            .unwrap()
            .0;
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        app.dynamic.reload_annotations();
        assert!(app.dynamic.annotations.items.is_empty());
        assert_eq!(app.dynamic.source(), original);
    }
    #[test]
    fn source_change_rejects_annotation_draft_in_both_editors() {
        for target in [Target::Decompiler, Target::Dynamic] {
            let (_temp, mut app, _) = fixture();
            if target == Target::Dynamic {
                app.page = 2;
                app.dynamic.focus = 2;
                app.dynamic.begin_selection(true);
            }
            app.open_code_menu(target, None);
            press(&mut app, KeyCode::Char('4'));
            let source = app.code_source(target).unwrap();
            std::fs::write(&source.file, "changed on disk\n").unwrap();
            press(&mut app, KeyCode::Enter);
            assert!(app.annotation_draft.is_some());
            assert!(app.content.annotations.items.is_empty());
            assert!(app.dynamic.annotations.items.is_empty());
            assert_eq!(
                std::fs::read_to_string(&source.file).unwrap(),
                "changed on disk\n"
            );
            press(&mut app, KeyCode::Esc);
        }
    }
    #[test]
    fn contextual_entry_changes_preserve_selected_action() {
        let (_temp, mut app, _) = fixture();
        app.open_code_menu(Target::Decompiler, None);
        press(&mut app, KeyCode::Down); // Copy
        app.content
            .annotations
            .apply_description(
                Category::Todo,
                Position { line: 0, column: 0 },
                Position { line: 0, column: 5 },
                "Concurrent mark".into(),
                &app.content.code,
            )
            .unwrap();
        draw(&mut app, 120, 35);
        let menu = app.code_menu.as_ref().unwrap();
        assert_eq!(menu.entries[menu.selected], Entry::Copy);
        assert!(menu.entries.contains(&Entry::Remove));
    }
    #[test]
    fn submenu_mouse_hover_and_click_choose_the_category_and_keep_parent_context() {
        let (_temp, mut app, _) = fixture();
        app.open_code_menu(Target::Decompiler, Some((110, 30)));
        draw(&mut app, 120, 35);
        let parent = app
            .code_menu
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::Root(Entry::Highlight)))
            .unwrap()
            .0;
        app.mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: parent.x,
            row: parent.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(
            app.code_menu.as_ref().unwrap().child,
            Some((Branch::Highlight, 0))
        );
        draw(&mut app, 120, 35);
        let child = app
            .code_menu
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::Child(3)))
            .unwrap()
            .0;
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: child.x,
            row: child.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.code_menu.is_none());
        assert_eq!(
            app.annotation_draft.as_ref().unwrap().category,
            Category::Vulnerability
        );
    }
}
