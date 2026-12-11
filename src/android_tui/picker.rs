use super::*;
pub struct Picker {
    pub path: Input,
    pub typing: bool,
    pub directory: PathBuf,
    pub entries: Vec<(PathBuf, bool)>,
    pub selected: usize,
}
impl Picker {
    pub fn new() -> Result<Self> {
        let directory = dirs::download_dir()
            .filter(|p| p.is_dir())
            .or_else(dirs::home_dir)
            .unwrap_or(std::env::current_dir()?);
        let mut picker = Self {
            path: Input::default(),
            typing: false,
            directory,
            entries: vec![],
            selected: 0,
        };
        picker.load()?;
        Ok(picker)
    }
    fn load(&mut self) -> Result<()> {
        self.entries = std::fs::read_dir(&self.directory)?
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let path = e.path();
                let dir = path.is_dir();
                (dir || path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                    ["pem", "der", "cer"].contains(&s.to_ascii_lowercase().as_str())
                }))
                .then_some((path, dir))
            })
            .take(10000)
            .collect();
        self.entries
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if let Some(parent) = self.directory.parent() {
            self.entries.insert(0, (parent.into(), true));
        }
        self.selected = 0;
        self.path = Input::new(self.directory.display().to_string());
        Ok(())
    }
    pub fn key(&mut self, key: KeyEvent) -> Result<Option<PathBuf>> {
        if self.typing {
            match key.code {
                KeyCode::Enter => {
                    let path = crate::store::expand_path(self.path.value.trim());
                    if path.is_dir() {
                        self.directory = std::fs::canonicalize(path)?;
                        self.load()?;
                        self.typing = false;
                    } else {
                        return Ok(Some(path));
                    }
                }
                KeyCode::Char('u')
                    if key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
                {
                    self.path = Input::default()
                }
                code => self.path.key(code),
            }
        } else {
            match key.code {
                KeyCode::Char('g') => self.typing = true,
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down => {
                    self.selected = (self.selected + 1).min(self.entries.len().saturating_sub(1))
                }
                KeyCode::Backspace => {
                    if let Some(parent) = self.directory.parent() {
                        self.directory = parent.into();
                        self.load()?;
                    }
                }
                KeyCode::Enter => {
                    if let Some((path, dir)) = self.entries.get(self.selected).cloned() {
                        if dir {
                            self.directory = path;
                            self.load()?;
                        } else {
                            return Ok(Some(path));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(None)
    }
}
