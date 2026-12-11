use super::*;
impl State {
    pub(super) fn syntax(&self) -> Option<crate::code_edit::Syntax> {
        use crate::code_edit::Syntax;
        match self.current_cell()?.input.kind {
            Kind::Markdown | Kind::Http => None,
            Kind::Python => Some(Syntax::Python),
            Kind::Adb | Kind::Bash => Some(Syntax::Shell),
            Kind::Frida | Kind::Snippet => Some(Syntax::JavaScript),
        }
    }
    fn completion_language(&self) -> Option<crate::completion::Language> {
        use crate::completion::Language;
        match self.current_cell()?.input.kind {
            Kind::Python => Some(Language::Python),
            Kind::Frida => Some(Language::Frida),
            Kind::Adb => Some(Language::Adb),
            Kind::Bash
                if self.editor.value[..self.editor.cursor]
                    .rsplit('\n')
                    .next()?
                    .trim_start()
                    .starts_with("adb ") =>
            {
                Some(Language::Adb)
            }
            _ => None,
        }
    }
    pub(super) fn refresh_completion(&mut self, manual: bool) {
        self.completion = self.completion_language().and_then(|language| {
            crate::completion::suggest_for(language, &self.editor.value, self.editor.cursor, manual)
        });
    }
    pub(super) fn accept_completion(&mut self, index: usize) -> Result<()> {
        if let Some(completion) = self.completion.take()
            && let Some(candidate) = completion.items.get(index)
        {
            ensure!(
                self.editor.value.len() - completion.range.len() + candidate.label.len()
                    <= 256 * 1024,
                "Cell exceeds 256 KiB"
            );
            self.undo.push_back(self.editor.clone());
            while self.undo.len() > 40 {
                self.undo.pop_front();
            }
            self.redo.clear();
            self.editor
                .value
                .replace_range(completion.range.clone(), &candidate.label);
            self.editor.cursor = completion.range.start + candidate.label.len();
            self.dirty = true;
            self.changed = Some(Instant::now());
        }
        Ok(())
    }
    pub(super) fn completion_key(&mut self, key: KeyEvent) -> Result<bool> {
        if key.code == KeyCode::Null
            || (key.code == KeyCode::Char(' ') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            self.refresh_completion(true);
            return Ok(true);
        }
        if let Some(completion) = &mut self.completion {
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                match key.code {
                    KeyCode::Up => {
                        completion.selected = completion.selected.saturating_sub(1);
                        return Ok(true);
                    }
                    KeyCode::Down => {
                        completion.selected =
                            (completion.selected + 1).min(completion.items.len() - 1);
                        return Ok(true);
                    }
                    KeyCode::Enter | KeyCode::Tab => {
                        let index = completion.selected;
                        self.accept_completion(index)?;
                        return Ok(true);
                    }
                    KeyCode::Esc => {
                        self.completion = None;
                        return Ok(true);
                    }
                    _ => (),
                }
            }
            self.completion = None;
        }
        Ok(false)
    }
}
pub(super) fn draw(f: &mut Frame, app: &mut App) {
    if app.poc.editing
        && app.poc.popup.is_none()
        && !app.logcat.focused
        && let Some(completion) = &app.poc.completion
    {
        let code = app.poc.code_area;
        let prefix = &app.poc.editor.value[..app.poc.editor.cursor];
        let line = prefix.bytes().filter(|b| *b == b'\n').count();
        let column = UnicodeWidthStr::width(
            prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .replace('\t', "    ")
                .as_str(),
        );
        let cursor = (
            code.x.saturating_add(6).saturating_add(
                column
                    .saturating_sub(app.poc.horizontal)
                    .min(u16::MAX as usize) as u16,
            ),
            code.y
                .saturating_add(line.saturating_sub(app.poc.scroll).min(u16::MAX as usize) as u16),
        );
        for (area, index) in crate::completion_tui::draw(f, completion, code, cursor) {
            app.hits.push((area, Action::Poc(Command::Complete(index))));
        }
    }
}
