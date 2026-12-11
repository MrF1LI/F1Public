//! Scrollable annotation descriptions, independent of the source viewport.
use ratatui::layout::Rect;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Note {
    file: PathBuf,
    id: u64,
    text: String,
    width: u16,
    pub lines: Vec<String>,
    pub scroll: usize,
    pub area: Rect,
}
impl Note {
    pub fn prepare(&mut self, file: &Path, id: u64, text: &str, width: u16) {
        if self.file == file && self.id == id && self.text == text && self.width == width {
            return;
        }
        self.file = file.into();
        self.id = id;
        self.text = text.into();
        self.width = width;
        self.scroll = 0;
        self.lines.clear();
        // Wrap by display cells, preserving explicit paragraph breaks and Unicode.
        for paragraph in text.split('\n') {
            let mut line = String::new();
            let mut used = 0;
            for character in paragraph.chars().filter(|c| !c.is_control()) {
                let cells = unicode_width::UnicodeWidthChar::width(character).unwrap_or(0);
                if used + cells > width.max(1) as usize && !line.is_empty() {
                    self.lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push(character);
                used += cells;
            }
            self.lines.push(line);
        }
    }
    pub fn height(&self, available: u16) -> u16 {
        // Leave room for code and the file navigation row, even in small terminals.
        (self.lines.len().saturating_add(2).min(u16::MAX as usize) as u16)
            .min((available / 2).max(3))
            .min(available.saturating_sub(4))
    }
    pub fn clamp(&mut self) {
        self.scroll = self.scroll.min(
            self.lines
                .len()
                .saturating_sub(self.area.height.saturating_sub(2) as usize),
        );
    }
    pub fn scroll_by(&mut self, delta: isize) {
        self.scroll = self.scroll.saturating_add_signed(delta);
        self.clamp();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn note_wrap_preserves_unicode_paragraphs_and_scrolls_to_the_end() {
        let mut note = Note::default();
        let text = "宽度 annotation with a combining e\u{301}.\n\nA long explanation. ".repeat(30)
            + "TAIL";
        note.prepare(Path::new("Main.java"), 1, &text, 20);
        assert!(note.lines.len() > 30);
        assert!(
            note.lines
                .iter()
                .all(|s| unicode_width::UnicodeWidthStr::width(s.as_str()) <= 20)
        );
        assert!(note.lines.iter().any(String::is_empty));
        note.area = Rect::new(0, 0, 22, note.height(30));
        assert_eq!(note.area.height, 15);
        note.scroll_by(isize::MAX);
        assert!(
            note.lines
                .iter()
                .skip(note.scroll)
                .any(|s| s.contains("TAIL"))
        );
        let scroll = note.scroll;
        note.prepare(Path::new("Main.java"), 1, &text, 20);
        assert_eq!(note.scroll, scroll, "A redraw must preserve scroll");
        note.prepare(Path::new("Other.java"), 1, &text, 20);
        assert_eq!(note.scroll, 0);
        note.prepare(Path::new("Other.java"), 1, &text, 40);
        assert_eq!(note.scroll, 0);
        assert_eq!(note.height(3), 0);
    }
}
