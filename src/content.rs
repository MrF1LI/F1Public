use crate::{
    analysis::{AppInfo, FileInfo},
    store::Project,
};
use anyhow::{Context, Result};
use crossterm::event::KeyCode;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Content {
    pub app: usize,
    pub focus: usize,
    pub row: [usize; 6],
    pub info: AppInfo,
    pub components: Vec<crate::manifest::Component>,
    pub table_filters: crate::table_filter::Filters,
    pub table_orders: [crate::table_order::TableOrder; 2],
    pub preview_image: Option<image::DynamicImage>,
    pub preview_image_protocol: Option<ratatui_image::protocol::StatefulProtocol>,
    pub permissions: Vec<crate::manifest::Permission>,
    pub webviews: Option<crate::webviews::Report>,
    pub webviews_error: Option<String>,
    pub manifest_error: Option<String>,
    pub file: FileInfo,
    pub root: PathBuf,
    pub nodes: Vec<(PathBuf, usize)>,
    pub expanded: HashSet<PathBuf>,
    pub selected: usize,
    pub opened: Option<PathBuf>,
    pub last_active: Option<PathBuf>,
    pub buffers: Vec<crate::editor_session::Buffer>,
    pub session_error: Option<String>,
    pub session_fingerprint: Option<String>,
    pub code: Vec<String>,
    pub highlighted: Vec<ratatui::text::Line<'static>>,
    pub cursor: crate::annotations::Position,
    pub anchor: Option<crate::annotations::Position>,
    pub line_selection: bool,
    pub selection_exclusive: bool,
    pub annotation_popup: Option<crate::annotations::Popup>,
    pub annotations: crate::annotations::Annotations,
    pub(crate) note: crate::annotation_note::Note,
    pub viewport_height: usize,
    pub viewport_width: usize,
    pub scroll: usize,
    pub column: usize,
    pub status: String,
    pub icon: Option<image::RgbaImage>,
    pub nav_icon_protocol: Option<ratatui_image::protocol::StatefulProtocol>,
    pub icon_protocol: Option<ratatui_image::protocol::StatefulProtocol>,
}
impl Content {
    pub fn load(&mut self, project: &Project) -> Result<()> {
        let previous_error = self
            .save_session()
            .err()
            .map(|e| format!("Previous editor session was not saved: {e:#}"));
        let index = self.app.min(project.apks.len().saturating_sub(1));
        *self = Self {
            focus: self.focus,
            app: index,
            ..Self::default()
        };
        let Some(apk) = project.apks.get(index) else {
            return Ok(());
        };
        let base = project
            .path
            .join(&apk.file)
            .parent()
            .context("Invalid application path")?
            .to_path_buf();
        self.root = base.join("Decompiler");
        let data = crate::api::load_static(&base)?;
        self.info = data.app;
        self.file = data.file;
        self.components = data.components;
        self.permissions = data.permissions;
        self.webviews = data.webviews;
        self.webviews_error = data.webviews_error;
        self.manifest_error = data.manifest_error;
        self.icon = crate::icon::load(&base, self.info.app_icon.as_deref()).ok();
        self.status = fs::read_to_string(self.root.join("status.txt"))
            .unwrap_or_else(|_| "Not decompiled yet; press r to retry.".into());
        self.expanded.insert(self.root.clone());
        self.expanded.insert(self.root.join("sources"));
        self.expanded.insert(self.root.join("resources"));
        if let Some(error) = previous_error {
            self.status = error;
        }
        self.rebuild();
        let manifest = self.root.join("resources/AndroidManifest.xml");
        match crate::editor_session::load(&self.root) {
            Ok(state) => {
                self.session_fingerprint = state.fingerprint;
                self.buffers = state.buffers;
                let active = state
                    .active
                    .and_then(|p| self.buffers.iter().position(|b| b.file == p))
                    .or_else(|| (!self.buffers.is_empty()).then_some(0));
                if let Some(index) = active {
                    let path = self.root.join(&self.buffers[index].file);
                    if let Err(e) = self.preview(path) {
                        self.status = format!("Cannot restore open file: {e:#}");
                    }
                } else if manifest.is_file() {
                    self.preview(manifest)?;
                }
            }
            Err(e) => {
                self.session_error = Some(format!("Cannot read editor state: {e:#}"));
                if manifest.is_file() {
                    self.preview(manifest)?;
                }
            }
        }
        Ok(())
    }
    pub fn rebuild(&mut self) {
        self.nodes.clear();
        fn visit(
            root: &Path,
            path: &Path,
            depth: usize,
            expanded: &HashSet<PathBuf>,
            nodes: &mut Vec<(PathBuf, usize)>,
        ) {
            if depth > 64 || nodes.len() >= 50000 {
                return;
            }
            let Ok(entries) = crate::source::entries(root, path) else {
                return;
            };
            let entries = entries.into_iter().map(|entry| entry.path);
            for p in entries {
                if nodes.len() >= 50000 {
                    break;
                }
                if p.file_name().is_some_and(|s| {
                    s == "jadx.log"
                        || s == "status.txt"
                        || s == "editor-state.json"
                        || (s == "Annotations" && depth == 0)
                }) {
                    continue;
                }
                nodes.push((p.clone(), depth));
                if expanded.contains(&p) && p.is_dir() {
                    visit(root, &p, depth + 1, expanded, nodes);
                }
            }
        }
        visit(&self.root, &self.root, 0, &self.expanded, &mut self.nodes);
        self.selected = self.selected.min(self.nodes.len().saturating_sub(1));
    }
    pub fn open(&mut self, path: PathBuf) -> Result<()> {
        self.preview(path)?;
        self.pin_current()
    }
    pub fn preview(&mut self, path: PathBuf) -> Result<()> {
        if self.opened.as_ref() == Some(&path) {
            return Ok(());
        }
        self.remember_buffer();
        let saved = self
            .buffers
            .iter()
            .find(|b| self.root.join(&b.file) == path)
            .cloned();
        let is_image = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        });
        let (code, image) = if is_image {
            (vec![], Some(crate::source::read_image(&self.root, &path)?))
        } else {
            (crate::source::read(&self.root, &path)?.code, None)
        };
        self.code = code;
        self.preview_image = image;
        self.preview_image_protocol = None;
        self.annotations = crate::annotations::Annotations::load(&self.root, &path, &self.code);
        self.cursor = crate::annotations::Position::default();
        self.anchor = None;
        self.annotation_popup = None;
        self.highlighted = crate::highlight::lines(&path, &self.code);
        self.opened = Some(path);
        self.scroll = 0;
        self.column = 0;
        if let Some(saved) = saved {
            self.set_cursor(saved.cursor);
            self.scroll = saved.scroll.min(self.code.len().saturating_sub(1));
            self.column = saved.column;
        }
        Ok(())
    }
    pub fn reload(&mut self, path: PathBuf) -> Result<()> {
        self.remember_buffer();
        self.opened = None;
        self.preview(path)
    }
    pub fn is_preview(&self) -> bool {
        self.opened
            .as_ref()
            .is_some_and(|p| !self.buffers.iter().any(|b| self.root.join(&b.file) == *p))
    }
    fn remember_buffer(&mut self) {
        if let Some(path) = &self.opened
            && let Some(buffer) = self
                .buffers
                .iter_mut()
                .find(|b| self.root.join(&b.file) == *path)
        {
            self.last_active = Some(buffer.file.clone());
            buffer.cursor = self.cursor;
            buffer.scroll = self.scroll;
            buffer.column = self.column;
        }
    }
    pub fn pin_current(&mut self) -> Result<()> {
        if let Some(path) = self.opened.clone()
            && !self.buffers.iter().any(|b| self.root.join(&b.file) == path)
        {
            anyhow::ensure!(self.buffers.len() < 100, "Maximum 100 open files");
            let file = path.strip_prefix(&self.root)?.to_path_buf();
            self.buffers.push(crate::editor_session::Buffer {
                file,
                cursor: self.cursor,
                scroll: self.scroll,
                column: self.column,
            });
        }
        self.save_session()
    }
    pub fn save_session(&mut self) -> Result<()> {
        if self.session_error.is_some() {
            return Ok(());
        }
        self.remember_buffer();
        let active = self
            .opened
            .as_ref()
            .and_then(|p| {
                self.buffers
                    .iter()
                    .find(|b| self.root.join(&b.file) == *p)
                    .map(|b| b.file.clone())
            })
            .or_else(|| self.last_active.clone())
            .or_else(|| self.buffers.first().map(|b| b.file.clone()));
        self.session_fingerprint = crate::editor_session::save_checked(
            &self.root,
            &self.buffers,
            active,
            self.session_fingerprint.as_deref(),
        )?;
        Ok(())
    }
    pub fn switch_buffer(&mut self, index: usize) -> Result<()> {
        let path = self
            .buffers
            .get(index)
            .map(|b| self.root.join(&b.file))
            .context("No open file in that slot")?;
        self.preview(path)?;
        self.focus = 1;
        self.save_session()
    }
    pub fn close_buffer(&mut self) -> Result<()> {
        if self.is_preview() {
            self.opened = None;
            if let Some(next) = self.buffers.first() {
                self.preview(self.root.join(&next.file))?;
            } else {
                self.clear_preview();
            }
            return self.save_session();
        }
        if let Some(path) = &self.opened
            && let Some(index) = self
                .buffers
                .iter()
                .position(|b| self.root.join(&b.file) == *path)
        {
            self.buffers.remove(index);
            self.last_active = None;
            self.opened = None;
            if let Some(next) = self
                .buffers
                .get(index.min(self.buffers.len().saturating_sub(1)))
            {
                self.preview(self.root.join(&next.file))?;
            } else {
                self.clear_preview();
            }
        }
        self.save_session()
    }
    fn clear_preview(&mut self) {
        self.opened = None;
        self.last_active = None;
        self.code.clear();
        self.preview_image = None;
        self.preview_image_protocol = None;
        self.highlighted.clear();
        self.annotations = crate::annotations::Annotations::default();
        self.anchor = None;
        self.cursor = crate::annotations::Position::default();
        self.scroll = 0;
        self.column = 0;
        self.focus = 0;
    }
    pub fn preview_selected(&mut self) -> Result<()> {
        if let Some((path, _)) = self
            .nodes
            .get(self.selected)
            .filter(|(p, _)| p.is_file())
            .cloned()
        {
            self.preview(path)?;
        }
        Ok(())
    }
    pub fn visible_rows(&self, module: usize) -> Vec<usize> {
        if module == 2 {
            self.components
                .iter()
                .enumerate()
                .filter(|(_, c)| self.table_filters.component(c))
                .map(|(i, _)| i)
                .collect()
        } else {
            self.permissions
                .iter()
                .enumerate()
                .filter(|(_, p)| self.table_filters.permission(p))
                .map(|(i, _)| i)
                .collect()
        }
    }
    pub fn reconcile_table_selection(&mut self, module: usize) {
        let rows = self.visible_rows(module);
        if !rows.contains(&self.row[module]) {
            self.row[module] = rows.first().copied().unwrap_or(usize::MAX);
            if module == 2 {
                self.row[3] = 0;
            }
        }
    }
    pub fn key(&mut self, page: usize, key: KeyCode) -> Result<()> {
        match key {
            KeyCode::Tab | KeyCode::BackTab => {
                let count = if page == 0 { 6 } else { 2 };
                self.focus = if key == KeyCode::BackTab {
                    (self.focus + count - 1) % count
                } else {
                    (self.focus + 1) % count
                };
                return Ok(());
            }
            _ => {}
        }
        if page == 0 && matches!(self.focus, 2 | 4) {
            let rows = self.visible_rows(self.focus);
            let at = rows
                .iter()
                .position(|i| *i == self.row[self.focus])
                .unwrap_or(0);
            let last = rows.len().saturating_sub(1);
            let next = match key {
                KeyCode::Down => (at + 1).min(last),
                KeyCode::Up => at.saturating_sub(1),
                KeyCode::PageDown => at.saturating_add(5).min(last),
                KeyCode::PageUp => at.saturating_sub(5),
                KeyCode::Home => 0,
                KeyCode::End => last,
                _ => return Ok(()),
            };
            let before = self.row[self.focus];
            self.row[self.focus] = rows.get(next).copied().unwrap_or(usize::MAX);
            if self.focus == 2 && before != self.row[2] {
                self.row[3] = 0;
            }
            return Ok(());
        }
        if page == 0 {
            let max = match self.focus {
                0 | 1 => 5,
                2 => self.components.len().saturating_sub(1),
                3 => usize::MAX - 20,
                5 => self
                    .webviews
                    .as_ref()
                    .map(|r| r.entries.len())
                    .unwrap_or(0)
                    .saturating_sub(1),
                _ => self.permissions.len().saturating_sub(1),
            };
            let before = self.row[self.focus];
            match key {
                KeyCode::Down => {
                    self.row[self.focus] = self.row[self.focus].saturating_add(1).min(max)
                }
                KeyCode::Up => self.row[self.focus] = self.row[self.focus].saturating_sub(1),
                KeyCode::PageDown => {
                    self.row[self.focus] = self.row[self.focus].saturating_add(5).min(max)
                }
                KeyCode::PageUp => self.row[self.focus] = self.row[self.focus].saturating_sub(5),
                KeyCode::Home => self.row[self.focus] = 0,
                KeyCode::End if self.focus != 3 => self.row[self.focus] = max,
                _ => {}
            }
            if self.focus == 2 && self.row[2] != before {
                self.row[3] = 0;
            }
        } else if page == 1 && self.focus == 0 {
            match key {
                KeyCode::Down | KeyCode::Char('j') => {
                    self.selected = (self.selected + 1).min(self.nodes.len().saturating_sub(1));
                    self.preview_selected()?;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    self.preview_selected()?;
                }
                KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right | KeyCode::Char('l') => {
                    if let Some((path, _)) = self.nodes.get(self.selected).cloned() {
                        if path.is_dir() {
                            if matches!(key, KeyCode::Enter | KeyCode::Char(' '))
                                && self.expanded.contains(&path)
                            {
                                self.expanded.remove(&path);
                            } else {
                                self.expanded.insert(path);
                            }
                            self.rebuild();
                        } else if matches!(key, KeyCode::Enter | KeyCode::Char(' ')) {
                            self.open(path)?;
                            self.focus = 1;
                        } else {
                            self.preview(path)?;
                        }
                    }
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    if let Some((path, _)) = self.nodes.get(self.selected).cloned() {
                        if !self.expanded.remove(&path)
                            && let Some(parent) = path.parent()
                            && let Some(index) = self.nodes.iter().position(|(p, _)| p == parent)
                        {
                            self.selected = index;
                        }
                        self.rebuild();
                    }
                }
                _ => {}
            }
        } else if page == 1 {
            self.viewer_key(key);
        }
        Ok(())
    }
    pub fn set_cursor(&mut self, mut pos: crate::annotations::Position) {
        pos.line = pos.line.min(self.code.len().saturating_sub(1));
        pos.column = pos.column.min(
            self.code
                .get(pos.line)
                .map(|s| s.chars().count())
                .unwrap_or(0),
        );
        self.cursor = pos;
    }
    pub fn visual(&mut self, lines: bool) {
        if self.anchor.is_some() && self.line_selection == lines {
            self.anchor = None;
        } else {
            self.anchor = Some(self.cursor);
            self.line_selection = lines;
            self.selection_exclusive = false;
        }
    }
    pub fn selection(
        &self,
    ) -> Option<(crate::annotations::Position, crate::annotations::Position)> {
        use crate::annotations::Position;
        if self.code.is_empty() {
            return None;
        }
        let anchor = self.anchor.unwrap_or(self.cursor);
        let (a, b) = if anchor <= self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        };
        if self.anchor.is_none() || self.line_selection {
            Some((
                Position {
                    line: a.line,
                    column: 0,
                },
                if b.line + 1 < self.code.len() {
                    Position {
                        line: b.line + 1,
                        column: 0,
                    }
                } else {
                    Position {
                        line: b.line,
                        column: self.code[b.line].chars().count(),
                    }
                },
            ))
        } else {
            let end = if self.selection_exclusive {
                b
            } else if b.column < self.code[b.line].chars().count() {
                Position {
                    column: b.column + 1,
                    ..b
                }
            } else if b.line + 1 < self.code.len() {
                Position {
                    line: b.line + 1,
                    column: 0,
                }
            } else {
                b
            };
            Some((a, end))
        }
    }
    pub fn ensure_cursor_visible(&mut self) {
        self.set_cursor(self.cursor);
        if self.cursor.line < self.scroll {
            self.scroll = self.cursor.line;
        } else if self.cursor.line >= self.scroll + self.viewport_height.max(1) {
            self.scroll = self.cursor.line + 1 - self.viewport_height.max(1);
        }
        let width = unicode_width::UnicodeWidthStr::width(
            self.code
                .get(self.cursor.line)
                .map(|line| line.chars().take(self.cursor.column).collect::<String>())
                .unwrap_or_default()
                .as_str(),
        );
        if width < self.column {
            self.column = width;
        } else if width >= self.column + self.viewport_width.max(1) {
            self.column = width + 1 - self.viewport_width.max(1);
        }
    }
    pub fn viewer_key(&mut self, key: KeyCode) {
        use crate::annotations::Position;
        let mut pos = self.cursor;
        let last = self.code.len().saturating_sub(1);
        match key {
            KeyCode::Down | KeyCode::Char('j') => pos.line = (pos.line + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => pos.line = pos.line.saturating_sub(1),
            KeyCode::PageDown => pos.line = pos.line.saturating_add(20).min(last),
            KeyCode::PageUp => pos.line = pos.line.saturating_sub(20),
            KeyCode::Left | KeyCode::Char('h') => {
                if pos.column > 0 {
                    pos.column -= 1;
                } else if pos.line > 0 {
                    pos.line -= 1;
                    pos.column = self.code[pos.line].chars().count();
                }
            }
            KeyCode::Right | KeyCode::Char('l') => {
                if pos.column
                    < self
                        .code
                        .get(pos.line)
                        .map(|s| s.chars().count())
                        .unwrap_or(0)
                {
                    pos.column += 1;
                } else if pos.line < last {
                    pos.line += 1;
                    pos.column = 0;
                }
            }
            KeyCode::Home | KeyCode::Char('0') => pos.column = 0,
            KeyCode::Char('$') => {
                pos.column = self
                    .code
                    .get(pos.line)
                    .map(|s| s.chars().count())
                    .unwrap_or(0)
            }
            KeyCode::Char('g') => pos = Position::default(),
            KeyCode::End | KeyCode::Char('G') => {
                pos.line = last;
                pos.column = self.code.get(last).map(|s| s.chars().count()).unwrap_or(0);
            }
            _ => return,
        }
        self.set_cursor(pos);
        self.ensure_cursor_visible();
    }
}

#[cfg(test)]
mod folder_keys_tests {
    use super::*;
    #[test]
    fn space_and_enter_share_directory_expansion() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("sources");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Main.java"), "class Main {}\n").unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        let mut content = Content {
            root: std::fs::canonicalize(temp.path()).unwrap(),
            ..Default::default()
        };
        content.rebuild();
        content.selected = content.nodes.iter().position(|(p, _)| p == &dir).unwrap();
        content.key(1, KeyCode::Enter).unwrap();
        assert!(content.expanded.contains(&dir));
        assert!(content.nodes.iter().any(|(p, _)| p.ends_with("Main.java")));
        content.key(1, KeyCode::Char(' ')).unwrap();
        assert!(!content.expanded.contains(&dir));
        content.key(1, KeyCode::Char(' ')).unwrap();
        assert!(content.expanded.contains(&dir));
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;
    #[test]
    fn image_preview_switches_pins_and_reopens_without_text_state() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Decompiler");
        fs::create_dir_all(&root).unwrap();
        let png = root.join("picture.PNG");
        image::RgbaImage::from_pixel(32, 16, image::Rgba([20, 120, 240, 255]))
            .save_with_format(&png, image::ImageFormat::Png)
            .unwrap();
        let text = root.join("Main.java");
        fs::write(&text, "class Main {}\n").unwrap();
        let mut c = Content {
            root: root.clone(),
            ..Default::default()
        };
        c.open(text.clone()).unwrap();
        c.open(png.clone()).unwrap();
        assert_eq!(c.preview_image.as_ref().unwrap().width(), 32);
        assert!(c.code.is_empty());
        assert!(c.annotations.items.is_empty());
        c.switch_buffer(0).unwrap();
        assert!(c.preview_image.is_none());
        assert_eq!(c.code[0], "class Main {}");
        c.switch_buffer(1).unwrap();
        let state = crate::editor_session::load(&root).unwrap();
        assert_eq!(state.active, Some(PathBuf::from("picture.PNG")));
        let mut app = crate::app::App::new(crate::store::Store {
            index: tmp.path().join("index"),
            default_root: tmp.path().join("projects"),
        });
        let mut project = app
            .store
            .create("Images", &app.store.default_root, &[])
            .unwrap();
        project.apks.push(crate::store::Apk {
            name: "file.apk".into(),
            file: "Android/com.test/file.apk".into(),
            package: "com.test".into(),
            size: 0,
        });
        app.current = Some(project);
        app.content = c;
        app.screen = crate::app::Screen::Workspace;
        app.page = 1;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let output = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(output.contains("32 × 16 pixels"), "{output}");
        assert!(output.contains("Image preview requires"), "{output}");
        let mut picker = ratatui_image::picker::Picker::halfblocks();
        picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
        app.image_picker = Some(picker);
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|c| c.symbol().contains("1337;File="))
        );
        assert!(app.content.preview_image_protocol.is_some());
    }
}
