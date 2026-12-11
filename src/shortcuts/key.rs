//! Portable single-key chords. Normalize shifted printable keys across terminal protocols.
use anyhow::{Result, bail, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::fmt;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}
impl Key {
    pub fn from_event(event: KeyEvent) -> Self {
        let mut code = event.code;
        let mut modifiers =
            event.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        if code == KeyCode::BackTab {
            code = KeyCode::Tab;
            modifiers.insert(KeyModifiers::SHIFT);
        }
        if let KeyCode::Char(mut c) = code {
            if modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
                c = c.to_ascii_lowercase();
            } else {
                if modifiers.contains(KeyModifiers::SHIFT) {
                    c = match c {
                        '/' => '?',
                        '1'..='9' => "!@#$%^&*(".chars().nth(c as usize - '1' as usize).unwrap(),
                        '0' => ')',
                        '-' => '_',
                        '=' => '+',
                        '[' => '{',
                        ']' => '}',
                        '\\' => '|',
                        ';' => ':',
                        '\'' => '"',
                        ',' => '<',
                        '.' => '>',
                        '`' => '~',
                        _ => c.to_ascii_uppercase(),
                    };
                }
                // Uppercase characters and symbols already carry their shift information.
                modifiers.remove(KeyModifiers::SHIFT);
            }
            code = KeyCode::Char(c);
        }
        Self { code, modifiers }
    }
    pub fn parse(text: &str) -> Result<Self> {
        let mut modifiers = KeyModifiers::NONE;
        let mut rest = text.trim();
        loop {
            let Some((prefix, tail)) = rest.split_once('+') else {
                break;
            };
            let modifier = match prefix.to_ascii_lowercase().as_str() {
                "ctrl" => KeyModifiers::CONTROL,
                "alt" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => break,
            };
            ensure!(!modifiers.contains(modifier), "Duplicate key modifier");
            modifiers.insert(modifier);
            rest = tail;
        }
        let code = match rest.to_ascii_lowercase().as_str() {
            "enter" => KeyCode::Enter,
            "esc" => KeyCode::Esc,
            "tab" => KeyCode::Tab,
            "space" => KeyCode::Char(' '),
            "delete" => KeyCode::Delete,
            "backspace" => KeyCode::Backspace,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" => KeyCode::PageUp,
            "pagedown" => KeyCode::PageDown,
            value
                if value.starts_with('f')
                    && value.len() > 1
                    && value[1..].bytes().all(|b| b.is_ascii_digit()) =>
            {
                let n: u8 = value[1..].parse()?;
                ensure!((1..=24).contains(&n), "Use F1 through F24");
                KeyCode::F(n)
            }
            _ => {
                let mut chars = rest.chars();
                let Some(c) = chars.next() else {
                    bail!("Press a single key combination")
                };
                ensure!(
                    chars.next().is_none() && !c.is_control(),
                    "Use one key, optionally with Ctrl, Alt or Shift"
                );
                KeyCode::Char(c)
            }
        };
        Ok(Self::from_event(KeyEvent::new(code, modifiers)))
    }
    pub fn event(self) -> KeyEvent {
        KeyEvent::new(self.code, self.modifiers)
    }
    pub fn text_key(self) -> bool {
        matches!(self.code, KeyCode::Char(_))
            && !self
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    }
    pub fn assignable(self) -> bool {
        if matches!(
            self.code,
            KeyCode::Esc
                | KeyCode::Enter
                | KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::Backspace
                | KeyCode::Delete
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Char(' ')
        ) {
            return false;
        }
        // These control bytes are indistinguishable from terminal editing/navigation keys.
        !self.modifiers.contains(KeyModifiers::CONTROL)
            || !matches!(
                self.code,
                KeyCode::Char('i' | 'j' | 'm' | 'h' | '[' | '?' | '@')
            )
    }
}
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, name) in [
            (KeyModifiers::CONTROL, "Ctrl+"),
            (KeyModifiers::ALT, "Alt+"),
            (KeyModifiers::SHIFT, "Shift+"),
        ] {
            if self.modifiers.contains(modifier) {
                write!(f, "{name}")?;
            }
        }
        match self.code {
            KeyCode::Char(' ') => write!(f, "Space"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::F(n) => write!(f, "F{n}"),
            KeyCode::Enter => write!(f, "Enter"),
            KeyCode::Esc => write!(f, "Esc"),
            KeyCode::Tab => write!(f, "Tab"),
            KeyCode::Delete => write!(f, "Delete"),
            other => write!(f, "{other:?}"),
        }
    }
}
