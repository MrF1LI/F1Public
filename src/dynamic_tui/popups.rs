use super::*;
impl State {
    pub(super) fn refresh_completion(&mut self, manual: bool) {
        let names = self
            .methods
            .iter()
            .map(|m| m.name.clone())
            .collect::<Vec<_>>();
        let class = self.config.tabs[self.config.active]
            .target
            .as_ref()
            .map(|t| t.class_name());
        self.completion = crate::completion::suggest(
            self.source(),
            self.cursor,
            &names,
            class.as_deref(),
            manual,
        );
    }
    pub fn output_text(&self) -> String {
        self.logs
            .iter()
            .map(|event| {
                format!(
                    "{}{} {}",
                    if event.script.is_empty() {
                        String::new()
                    } else {
                        format!("[{}] ", event.script)
                    },
                    event.kind,
                    event.message
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
pub(super) fn action(state: &mut State, command: Command) -> Result<bool> {
    match command {
        Command::OutputMenu => {
            state.focus = 3;
            state.editing = false;
            state.completion = None;
            state.output_menu = Some(0);
        }
        Command::OutputDismiss => state.output_menu = None,
        Command::CopyLogs => {
            ensure!(
                state.clipboard_job.is_none(),
                "Clipboard operation already running"
            );
            let text = state.output_text();
            ensure!(!text.is_empty(), "Output is empty");
            let (tx, rx) = mpsc::channel();
            state.clipboard_job = Some(rx);
            state.output_menu = None;
            std::thread::spawn(move || {
                let _ =
                    tx.send(crate::item_actions::copy(&text).map_err(|error| format!("{error:#}")));
            });
        }
        Command::Complete(index) => {
            if let Some(completion) = state.completion.take()
                && let Some(candidate) = completion.items.get(index)
            {
                let range = completion.range;
                ensure!(
                    state.source().len() - range.len() + candidate.label.len() <= 256 * 1024,
                    "Script size limit exceeded"
                );
                state.checkpoint();
                state.visual = None;
                state
                    .script_mut()
                    .source
                    .replace_range(range.clone(), &candidate.label);
                state.cursor = range.start + candidate.label.len();
                state.dirty = true;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
pub(super) fn key(state: &mut State, key: KeyEvent) -> Result<bool> {
    use KeyCode::*;
    if let Some(selected) = state.output_menu {
        match key.code {
            Up | Down => state.output_menu = Some(1 - selected),
            Enter => {
                if selected == 0 {
                    action(state, Command::CopyLogs)?;
                } else {
                    state.logs.clear();
                    state.log_scroll = 0;
                    state.log_column = 0;
                    state.output_menu = None;
                }
            }
            Esc => state.output_menu = None,
            _ => (),
        }
        return Ok(true);
    }
    if !(state.focus == 2 && state.editing && state.naming.is_none()) {
        state.completion = None;
        return Ok(false);
    }
    if key.code == Null || (key.code == Char(' ') && key.modifiers.contains(KeyModifiers::CONTROL))
    {
        state.refresh_completion(true);
        return Ok(true);
    }
    if let Some(completion) = &mut state.completion {
        match key.code {
            Up => {
                completion.selected = completion.selected.saturating_sub(1);
                return Ok(true);
            }
            Down => {
                completion.selected = (completion.selected + 1).min(completion.items.len() - 1);
                return Ok(true);
            }
            Enter => {
                let index = completion.selected;
                action(state, Command::Complete(index))?;
                return Ok(true);
            }
            Esc => {
                state.completion = None;
                return Ok(true);
            }
            _ => state.completion = None,
        }
    }
    Ok(false)
}
pub(super) fn draw(f: &mut Frame, app: &mut App, editor: Rect, output: Rect) {
    if let Some(completion) = &app.dynamic.completion
        && app.dynamic.focus == 2
        && app.dynamic.editing
        && !app.logcat.focused
        && app.dynamic.naming.is_none()
        && editor.width > 10
        && editor.height >= 3
    {
        let source = app.dynamic.source();
        let prefix = &source[..app.dynamic.cursor];
        let line = prefix.bytes().filter(|b| *b == b'\n').count();
        let start = prefix.rfind('\n').map_or(0, |i| i + 1);
        let column = UnicodeWidthStr::width(prefix[start..].replace('\t', "    ").as_str());
        let x = editor.x + 6 + column.saturating_sub(app.dynamic.horizontal) as u16;
        let y = editor.y + line.saturating_sub(app.dynamic.scroll) as u16;
        for (area, index) in crate::completion_tui::draw(f, completion, editor, (x, y)) {
            app.hits
                .push((area, Action::Dynamic(Command::Complete(index))));
        }
    }
    if let Some(selected) = app.dynamic.output_menu {
        let width = 16.min(f.area().width);
        let height = 4.min(f.area().height);
        let area = Rect::new(
            output.x.min(f.area().right() - width),
            output.y.min(f.area().bottom() - height),
            width,
            height,
        );
        f.render_widget(ratatui::widgets::Clear, area);
        f.render_widget(panel("Output", true), area);
        app.hits
            .push((f.area(), Action::Dynamic(Command::OutputDismiss)));
        let inside = area.inner(ratatui::layout::Margin::new(1, 1));
        for (index, label, command) in [
            (0, "Copy", Command::CopyLogs),
            (1, "Clear", Command::ClearLogs),
        ] {
            hit(
                f,
                app,
                row(inside, index),
                label.into(),
                selected == index as usize,
                command,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_accept_undo_navigation_and_output_menu() {
        let mut state = State {
            focus: 2,
            editing: true,
            ..Default::default()
        };
        state.script_mut().source = String::new();
        state.insert("Java.pe");
        state.refresh_completion(false);
        assert_eq!(state.completion.as_ref().unwrap().items[0].label, "perform");
        assert!(
            key(
                &mut state,
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
            )
            .unwrap()
        );
        assert_eq!(state.source(), "Java.perform");
        state.history(false);
        assert_eq!(state.source(), "Java.pe");
        state.refresh_completion(false);
        assert!(key(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap());
        assert!(state.editing);
        state.refresh_completion(false);
        assert!(!key(&mut state, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap());
        assert!(state.completion.is_none());
        state.log(Event::new("info", "hello"));
        assert_eq!(state.output_text(), "info hello");
        action(&mut state, Command::OutputMenu).unwrap();
        key(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).unwrap();
        key(
            &mut state,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        )
        .unwrap();
        assert!(state.logs.is_empty());
        assert!(state.output_menu.is_none());
    }
    #[test]
    fn typed_pairs_undo_as_one_edit_skip_closing_and_leave_paste_literal() {
        let mut state = State {
            focus: 2,
            editing: true,
            ..Default::default()
        };
        state.script_mut().source = String::new();
        state.edit_key(KeyCode::Char('{'));
        assert_eq!(state.source(), "{}");
        assert_eq!(state.cursor, 1);
        state.history(false);
        assert_eq!(state.source(), "");
        state.history(true);
        assert_eq!(state.source(), "{}");
        assert_eq!(state.cursor, 1);
        state.edit_key(KeyCode::Char('}'));
        assert_eq!(state.source(), "{}");
        assert_eq!(state.cursor, 2);
        state.edit_key(KeyCode::Char('('));
        state.edit_key(KeyCode::Backspace);
        assert_eq!(state.source(), "{}");
        state.insert("console.log('λ');");
        assert_eq!(state.source(), "{}console.log('λ');");
    }
    #[test]
    fn popup_rendering_stays_inside_small_and_large_editors() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.dynamic.focus = 2;
        app.dynamic.editing = true;
        app.dynamic.script_mut().source = "Java.".into();
        app.dynamic.cursor = 5;
        app.dynamic.refresh_completion(false);
        for (w, h) in [(64, 23), (120, 35)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            terminal
                .draw(|f| {
                    let editor = Rect::new(10, 3, w - 12, 8);
                    draw(f, &mut app, editor, Rect::new(10, h - 3, w - 12, 1));
                })
                .unwrap();
        }
        action(&mut app.dynamic, Command::OutputMenu).unwrap();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(64, 23)).unwrap();
        terminal
            .draw(|f| {
                draw(
                    f,
                    &mut app,
                    Rect::new(10, 3, 20, 3),
                    Rect::new(60, 22, 1, 1),
                )
            })
            .unwrap();
    }
}
