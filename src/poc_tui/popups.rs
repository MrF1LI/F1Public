use super::*;
impl App {
    pub(super) fn poc_popup_key(&mut self, key: KeyEvent) -> Result<()> {
        let Some(mut popup) = self.poc.popup.take() else {
            return Ok(());
        };
        if key.code == KeyCode::Esc {
            return Ok(());
        }
        let mut keep = true;
        let result = (|| -> Result<()> {
            match &mut popup {
                Popup::Output { value, .. } => {
                    if key.code == KeyCode::Enter {
                        ensure!(!value.is_empty(), "No output to copy");
                        self.copy_text(value.clone());
                        keep = false;
                    }
                }
                Popup::Name { rename, input } => {
                    if key.code == KeyCode::Enter {
                        if *rename {
                            self.edit_poc(Edit::Rename {
                                name: input.value.clone(),
                            })?;
                        } else {
                            self.save_poc()?;
                            let p = self.current.as_ref().context("No project")?;
                            let package = p.apks.get(self.content.app).map(|a| a.package.clone());
                            let b = self.poc_ws().create_poc(p, &input.value, package)?;
                            self.poc.accept(b);
                            self.poc.select_cell(0);
                            self.poc.catalog = self.poc_ws().pocs(p)?;
                        }
                        keep = false;
                    } else if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('u')
                    {
                        *input = Input::default();
                    } else if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    {
                        input.key(key.code);
                    }
                }
                Popup::Types(index) => match key.code {
                    KeyCode::Down => *index = (*index + 1) % Kind::ALL.len(),
                    KeyCode::Up => *index = (*index + Kind::ALL.len() - 1) % Kind::ALL.len(),
                    KeyCode::Enter => {
                        let kind = Kind::ALL[*index];
                        self.edit_poc(Edit::PutCell {
                            id: None,
                            cell: CellInput::new(format!("{} step", kind.label()), kind, if kind==Kind::Http {"GET https://example.test/ HTTP/1.1\nAccept: application/json\n\n"}else{""}),
                            after: self.poc.current_cell().map(|c| c.id),
                        })?;
                        let selected = self.poc.selected
                            + usize::from(
                                self.poc
                                    .book
                                    .as_ref()
                                    .is_some_and(|b| b.notebook.cells.len() > 1),
                            );
                        self.poc.select_cell(selected);
                        self.poc.editing = true;
                        keep = false;
                    }
                    _ => (),
                },
                Popup::Package(index) => {
                    let p = self.current.as_ref().context("No project")?;
                    let count = p.apks.len() + 1;
                    match key.code {
                        KeyCode::Down => *index = (*index + 1) % count,
                        KeyCode::Up => *index = (*index + count - 1) % count,
                        KeyCode::Enter => {
                            let package = if *index == 0 {
                                None
                            } else {
                                Some(p.apks[*index - 1].package.clone())
                            };
                            self.edit_poc(Edit::SetPackage { package })?;
                            keep = false;
                        }
                        _ => (),
                    }
                }
                Popup::Settings {
                    fields,
                    kind,
                    spawn,
                    focus,
                } => {
                    if key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::CONTROL) {
                        let cell = self.poc.current_cell().context("No cell")?.clone();
                        let input = CellInput {
                            title: fields[0].value.clone(),
                            kind: *kind,
                            language: fields[1].value.clone(),
                            timeout_seconds: fields[2].value.parse().context("Invalid timeout")?,
                            wait_seconds: fields[3].value.parse().context("Invalid wait")?,
                            spawn: *spawn,
                            source: self.poc.editor.value.clone(),
                        };
                        self.edit_poc(Edit::PutCell {
                            id: Some(cell.id),
                            cell: input,
                            after: None,
                        })?;
                        keep = false;
                    } else {
                        match key.code {
                            KeyCode::Tab => *focus = (*focus + 1) % 6,
                            KeyCode::BackTab => *focus = (*focus + 5) % 6,
                            KeyCode::Left | KeyCode::Right | KeyCode::Enter if *focus == 4 => {
                                let at = Kind::ALL.iter().position(|k| k == kind).unwrap();
                                let default_language = fields[1].value == kind.language();
                                *kind = Kind::ALL[(at + 1) % Kind::ALL.len()];
                                if default_language {
                                    fields[1] = Input::new(kind.language().into());
                                }
                            }
                            KeyCode::Left
                            | KeyCode::Right
                            | KeyCode::Enter
                            | KeyCode::Char(' ')
                                if *focus == 5 =>
                            {
                                *spawn = !*spawn
                            }
                            code if *focus < 4 => {
                                if key.modifiers.contains(KeyModifiers::CONTROL)
                                    && code == KeyCode::Char('u')
                                {
                                    fields[*focus] = Input::default();
                                } else if !key
                                    .modifiers
                                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                                {
                                    fields[*focus].key(code);
                                }
                            }
                            _ => (),
                        }
                    }
                }
                Popup::Confirm { book, yes } => match key.code {
                    KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                        *yes = !*yes
                    }
                    KeyCode::Enter => {
                        if *yes {
                            if *book {
                                let p = self.current.as_ref().context("No project")?;
                                let b = self.poc.book.as_ref().context("No PoC")?;
                                ensure!(
                                    !self.poc.jobs.iter().any(|j| j.book == b.notebook.id),
                                    "Stop this PoC's running cells first"
                                );
                                self.poc_ws().remove_poc(p, b.notebook.id, &b.revision)?;
                                self.poc.book = None;
                                self.load_poc()?;
                            } else {
                                let cell = self.poc.current_cell().context("No cell")?;
                                ensure!(
                                    !self.poc.jobs.iter().any(|j| Some(j.book)
                                        == self.poc.book.as_ref().map(|b| b.notebook.id)
                                        && j.cell == cell.id),
                                    "Stop this cell first"
                                );
                                self.edit_poc(Edit::RemoveCell { id: cell.id })?;
                                self.poc.select_cell(self.poc.selected);
                            }
                        }
                        keep = false;
                    }
                    _ => (),
                },
            }
            Ok(())
        })();
        if keep || result.is_err() {
            self.poc.popup = Some(popup);
        }
        result
    }
}
