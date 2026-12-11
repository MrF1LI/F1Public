use crossterm::event::KeyCode;
#[derive(Clone, Default)]
pub struct Input {
    pub value: String,
    pub cursor: usize,
}
impl Input {
    pub fn new(value: String) -> Self {
        Self {
            cursor: value.len(),
            value,
        }
    }
    pub fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        self.value.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }
    pub fn key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char(c) => self.insert(&c.to_string()),
            KeyCode::Left => {
                if self.cursor > 0 {
                    self.cursor = self.value[..self.cursor].char_indices().last().unwrap().0;
                }
            }
            KeyCode::Right => {
                if self.cursor < self.value.len() {
                    self.cursor += self.value[self.cursor..].chars().next().unwrap().len_utf8();
                }
            }
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.value.len(),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    let start = self.value[..self.cursor].char_indices().last().unwrap().0;
                    self.value.drain(start..self.cursor);
                    self.cursor = start;
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.value.len() {
                    let end =
                        self.cursor + self.value[self.cursor..].chars().next().unwrap().len_utf8();
                    self.value.drain(self.cursor..end);
                }
            }
            _ => {}
        }
    }
}

impl Input {
    pub fn insert_multiline(&mut self, text: &str) {
        let text: String = text
            .chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .collect();
        self.value.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }
    pub fn key_multiline(&mut self, code: KeyCode) {
        let at = self.cursor;
        let start = self.value[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.value[at..]
            .find('\n')
            .map_or(self.value.len(), |i| at + i);
        match code {
            KeyCode::Enter => self.insert_multiline("\n"),
            KeyCode::Tab => self.insert_multiline("    "),
            KeyCode::Home => self.cursor = start,
            KeyCode::End => self.cursor = end,
            KeyCode::Up | KeyCode::Down => {
                let column = self.value[start..at].chars().count();
                let target = if code == KeyCode::Up {
                    start
                        .checked_sub(1)
                        .map(|e| (self.value[..e].rfind('\n').map_or(0, |i| i + 1), e))
                } else if end < self.value.len() {
                    let s = end + 1;
                    Some((
                        s,
                        self.value[s..]
                            .find('\n')
                            .map_or(self.value.len(), |i| s + i),
                    ))
                } else {
                    None
                };
                if let Some((s, e)) = target {
                    self.cursor = s + self.value[s..e]
                        .char_indices()
                        .nth(column)
                        .map_or(e - s, |(i, _)| i);
                }
            }
            _ => self.key(code),
        }
    }
}
