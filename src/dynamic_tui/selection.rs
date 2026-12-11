//! Reuse Decompiler's cursor, visual selection, extraction and painting semantics.
use super::*;
use crate::annotations::Position;
impl State {
    fn position(&self) -> Position {
        let at = self.cursor.min(self.source().len());
        let text = &self.source()[..at];
        Position {
            line: text.bytes().filter(|b| *b == b'\n').count(),
            column: text.rsplit('\n').next().unwrap_or("").chars().count(),
        }
    }
    pub(crate) fn expanded_position(&self) -> Position {
        let p = self.position();
        Position {
            column: self
                .source()
                .split('\n')
                .nth(p.line)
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
        }
    }
    fn selection_cursor(&mut self) {
        if let Some(view) = &self.visual {
            let pos = view.cursor;
            self.cursor = view
                .code
                .iter()
                .take(pos.line)
                .map(|l| l.len() + 1)
                .sum::<usize>()
                + view
                    .code
                    .get(pos.line)
                    .map(|l| l.char_indices().nth(pos.column).map_or(l.len(), |(i, _)| i))
                    .unwrap_or(0);
        }
    }
    pub fn begin_selection(&mut self, lines: bool) {
        let mut view = crate::content::Content {
            code: self.source().split('\n').map(str::to_string).collect(),
            cursor: self.position(),
            ..Default::default()
        };
        view.visual(lines);
        self.visual = Some(view);
        self.completion = None;
    }
    pub fn selected_text(&self) -> Option<String> {
        let view = self.visual.as_ref()?;
        let (a, b) = view.selection()?;
        crate::annotations::quote(&view.code, a, b)
    }
    pub(super) fn selection_key(&mut self, key: KeyEvent) -> bool {
        use KeyCode::*;
        if self.focus != 2 || self.naming.is_some() {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('a') {
            self.begin_selection(true);
            let view = self.visual.as_mut().unwrap();
            view.anchor = Some(Position::default());
            view.viewer_key(End);
            self.selection_cursor();
            return true;
        }
        if !self.editing && matches!(key.code, Char('v' | 'V')) {
            if self.visual.is_some() {
                self.visual = None;
            } else {
                self.begin_selection(key.code == Char('V'));
            }
            return true;
        }
        let movement = matches!(
            key.code,
            Left | Right | Up | Down | Home | End | PageUp | PageDown
        ) || (!self.editing
            && matches!(
                key.code,
                Char('h' | 'j' | 'k' | 'l' | 'g' | 'G' | '0' | '$')
            ));
        if key.modifiers.contains(KeyModifiers::SHIFT) && movement && self.visual.is_none() {
            self.begin_selection(false);
            self.visual.as_mut().unwrap().selection_exclusive = true;
        }
        if self.visual.is_some() {
            if movement {
                self.visual.as_mut().unwrap().viewer_key(key.code);
                self.selection_cursor();
                return true;
            }
            match key.code {
                Esc => {
                    self.visual = None;
                    return true;
                }
                Enter | Char('a' | 'y') => {
                    self.selection_menu = true;
                    return true;
                }
                _ => (),
            }
        } else if !self.editing && movement {
            self.begin_selection(false);
            self.visual.as_mut().unwrap().anchor = None;
            self.visual.as_mut().unwrap().viewer_key(key.code);
            self.selection_cursor();
            self.visual = None;
            return true;
        }
        false
    }
    pub fn selection_mouse(&mut self, event: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton as Button, MouseEventKind as Kind};
        if event.kind == Kind::Up(Button::Left) {
            self.selection_drag = false;
            return false;
        }
        if !self.editor_area.contains((event.column, event.row).into()) {
            return false;
        }
        let line = self.scroll + (event.row - self.editor_area.y) as usize;
        let code = self.source().split('\n').collect::<Vec<_>>();
        let Some(text) = code.get(line) else {
            return false;
        };
        let cell = self.horizontal + (event.column - self.editor_area.x).saturating_sub(6) as usize;
        let pos = Position {
            line,
            column: crate::annotations::character_at_cell(&text.replace('\t', "    "), cell),
        };
        // Convert display columns with fixed-width tabs back to source characters.
        let mut width = 0;
        let mut column = 0;
        for ch in text.chars() {
            let next = if ch == '\t' {
                4
            } else {
                unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0)
            };
            if width + next > cell {
                break;
            }
            width += next;
            column += 1;
        }
        let pos = Position { column, ..pos };
        match event.kind {
            Kind::Down(Button::Left) => {
                self.focus = 2;
                self.editing = false;
                self.completion = None;
                let extend = event.modifiers.contains(KeyModifiers::SHIFT);
                if !extend || self.visual.is_none() {
                    self.begin_selection(false);
                }
                let view = self.visual.as_mut().unwrap();
                view.cursor = pos;
                if !extend {
                    view.anchor = Some(pos);
                }
                view.selection_exclusive = true;
                self.selection_drag = true;
            }
            Kind::Drag(Button::Left) if self.selection_drag => {
                if let Some(view) = &mut self.visual {
                    view.set_cursor(pos);
                }
            }
            Kind::Down(Button::Right) => {
                self.focus = 2;
                self.editing = false;
                self.completion = None;
                if !self
                    .visual
                    .as_ref()
                    .and_then(|v| v.selection())
                    .is_some_and(|(a, b)| a <= pos && pos < b)
                {
                    self.begin_selection(true);
                    self.visual.as_mut().unwrap().cursor = pos;
                    self.visual.as_mut().unwrap().anchor = Some(pos);
                }
                self.selection_menu = true;
            }
            _ => return false,
        }
        self.selection_cursor();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_selection_reuses_preview_rules_and_clears_on_edit() {
        let mut state = State {
            focus: 2,
            ..Default::default()
        };
        state.config.tabs[0].scripts[0].source = "αβ\nnext".into();
        state.cursor = 0;
        assert!(state.selection_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE)));
        state.selection_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(state.selected_text().unwrap(), "αβ");
        state.selection_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(state.visual.is_none());
        state.selection_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert_eq!(state.selected_text().unwrap(), "αβ\nnext");
        state.selection_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(state.selection_menu);
        state.editing = true;
        state.insert("x");
        assert!(state.visual.is_none());
    }
    #[test]
    fn mouse_selection_preserves_tabs_and_wide_characters() {
        use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
        let mut state = State {
            focus: 2,
            editor_area: Rect::new(10, 5, 40, 8),
            ..Default::default()
        };
        state.config.tabs[0].scripts[0].source = "\t中λ".into();
        let event = |kind, column| MouseEvent {
            kind,
            column,
            row: 5,
            modifiers: KeyModifiers::NONE,
        };
        state.selection_mouse(event(MouseEventKind::Down(MouseButton::Left), 16));
        state.selection_mouse(event(MouseEventKind::Drag(MouseButton::Left), 22));
        assert_eq!(state.selected_text().unwrap(), "\t中");
        state.selection_mouse(event(MouseEventKind::Down(MouseButton::Right), 21));
        assert_eq!(state.selected_text().unwrap(), "\t中");
        assert!(state.selection_menu);
        state.action(Command::Script(0), "", None).unwrap();
        assert!(state.visual.is_none());
    }
}
