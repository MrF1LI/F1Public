use super::*;
fn target(state: &State) -> Option<&dynamic::component::Target> {
    state.config.tabs[state.config.active].target.as_ref()
}
fn value(target: &dynamic::component::Target, row: usize) -> &str {
    match row {
        0 => &target.intent.action,
        1 => &target.intent.uri,
        2 => &target.intent.category,
        3 => &target.intent.flags,
        _ => &target.intent.extras,
    }
}
pub(super) fn commit(state: &mut State) {
    let row = state.row;
    let value = state.intent_input.value.clone();
    if let Some(target) = &mut state.config.tabs[state.config.active].target {
        match row {
            0 => target.intent.action = value,
            1 => target.intent.uri = value,
            2 => target.intent.category = value,
            3 => target.intent.flags = value,
            _ => target.intent.extras = value,
        };
        state.dirty = true;
        state.autosave_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(500));
    }
}
pub(super) fn action(state: &mut State, command: Command, serial: Option<String>) -> Result<bool> {
    match command {
        Command::IntentDropdown(index) => {
            action(state, Command::IntentField(index), serial.clone())?;
            action(state, Command::IntentChoices, serial)?;
        }
        Command::IntentField(row) => {
            let text = value(target(state).context("No component selected")?, row).to_string();
            state.intent_input = Input::new(text);
            state.focus = 1;
            state.row = row;
            state.editing = true;
        }
        Command::IntentChoices => {
            let target = target(state).context("No component selected")?;
            let mut items = target
                .component
                .filters
                .iter()
                .flat_map(|f| {
                    if state.row == 0 {
                        f.actions.clone()
                    } else {
                        f.categories.clone()
                    }
                })
                .collect::<Vec<_>>();
            items.sort();
            items.dedup();
            state.choices = Some((items, 0));
        }
        Command::IntentChoice(index) => {
            if let Some((items, _)) = state.choices.take()
                && let Some(value) = items.get(index)
            {
                state.intent_input = Input::new(value.clone());
                commit(state);
                state.editing = false;
            }
        }
        Command::LaunchIntent => {
            let target = target(state).context("No component selected")?.clone();
            ensure!(!state.proxy_busy, "Wait for the pending device operation");
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            state.proxy_cancel = Some(cancel.clone());
            state.proxy_job = Some(rx);
            state.proxy_busy = true;
            state.refresh_after_launch = true;
            state.proxy_worker = Some(std::thread::spawn(move || {
                let _ = tx.send(
                    dynamic::component::launch(&target, serial.as_deref(), &cancel)
                        .map_err(|e| format!("{e:#}")),
                );
            }));
        }
        Command::Enumerate => {
            let target = target(state).context("No component selected")?;
            let run = dynamic::component::Enumeration::start(
                &target.package,
                &target.class_name(),
                serial,
            )?;
            state.enumeration = Some(run);
            state.methods.clear();
        }
        Command::Method(index) => {
            state.method_row = index;
            state.focus = 4;
            state.hook_menu = true;
        }
        Command::InsertHook => {
            let target = target(state).context("No component selected")?;
            let method = state
                .methods
                .get(state.method_row)
                .context("No method selected")?;
            let hook = dynamic::component::hook(&target.class_name(), method);
            ensure!(
                state.source().len() + hook.len() <= 256 * 1024,
                "Hook would exceed the script size limit"
            );
            state.focus = 2;
            state.editing = true;
            state.cursor = state.source().len();
            state.insert(&hook);
            state.script_mut().enabled = true;
            state.hook_menu = false;
            state.save()?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
pub(super) fn key(state: &mut State, key: KeyEvent, serial: Option<String>) -> Result<bool> {
    use KeyCode::*;
    if target(state).is_none() || state.naming.is_some() {
        return Ok(false);
    }
    if state.hook_menu {
        match key.code {
            Enter => {
                action(state, Command::InsertHook, serial)?;
            }
            Esc => state.hook_menu = false,
            _ => (),
        }
        return Ok(true);
    }
    if let Some((items, selected)) = &mut state.choices {
        match key.code {
            Down => *selected = (*selected + 1).min(items.len().saturating_sub(1)),
            Up => *selected = selected.saturating_sub(1),
            Enter => {
                let index = *selected;
                action(state, Command::IntentChoice(index), serial)?;
            }
            Esc => state.choices = None,
            _ => (),
        }
        return Ok(true);
    }
    if key.code == Tab || key.code == BackTab {
        let order = [0, 1, 4, 2, 3];
        let index = order.iter().position(|&f| f == state.focus).unwrap_or(0);
        state.focus = order[(index + if key.code == Tab { 1 } else { 4 }) % 5];
        state.row = 0;
        state.editing = false;
        return Ok(true);
    }
    if state.focus == 1 && state.editing {
        match key.code {
            Esc | Enter => state.editing = false,
            F(4) if state.row == 0 || state.row == 2 => {
                action(state, Command::IntentChoices, serial)?;
            }
            _ if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if key.code == Char('s') {
                    state.save()?;
                    return Ok(true);
                }
                if key.code == Char('u') {
                    state.intent_input = Input::default();
                    commit(state);
                }
            }
            code => {
                state.intent_input.key(code);
                commit(state);
            }
        }
        return Ok(true);
    }
    if key.code == Char('E') && !state.editing {
        action(state, Command::Enumerate, serial)?;
        return Ok(true);
    }
    if !matches!(state.focus, 0 | 1 | 4) {
        return Ok(false);
    }
    match key.code {
        Down => {
            if state.focus == 4 {
                state.method_row =
                    (state.method_row + 1).min(state.methods.len().saturating_sub(1));
            } else {
                state.row = (state.row + 1).min(5);
            }
        }
        Up => {
            if state.focus == 4 {
                state.method_row = state.method_row.saturating_sub(1);
            } else {
                state.row = state.row.saturating_sub(1);
            }
        }
        Enter if state.focus == 0 => (),
        Enter if state.focus == 4 => {
            if !state.methods.is_empty() {
                state.hook_menu = true;
            }
        }
        Enter if state.focus == 1 => {
            action(
                state,
                if state.row < 5 {
                    Command::IntentField(state.row)
                } else {
                    Command::LaunchIntent
                },
                serial,
            )?;
        }
        F(4) if state.focus == 1 && matches!(state.row, 0 | 2) => {
            action(state, Command::IntentChoices, serial)?;
        }
        Char('s' | 'd' | 'e' | ' ') => (),
        _ => return Ok(false),
    }
    Ok(true)
}
pub(super) fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let panes = Layout::vertical([
        Constraint::Length(6),
        Constraint::Length(9),
        Constraint::Min(3),
    ])
    .split(area);
    app.dynamic.intent_area = panes[1];
    for (index, title, focus) in [
        (0, "Component details", 0),
        (1, "Intent configuration", 1),
        (2, "Enumerated functions", 4),
    ] {
        f.render_widget(panel(title, app.dynamic.focus == focus), panes[index]);
        app.hits
            .push((panes[index], Action::Dynamic(Command::Focus(focus))));
    }
    let target = target(&app.dynamic).unwrap().clone();
    let component = target
        .component
        .name
        .rsplit('.')
        .next()
        .unwrap_or(&target.component.name);
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::raw("Type: "),
                Span::styled(
                    target.component.kind.clone(),
                    Style::default().fg(crate::ui::component_type_color(&target.component.kind)),
                ),
            ]),
            Line::from(format!("Package: {}", target.package)),
            Line::from(format!("Component: {component}")),
            Line::from(vec![
                Span::raw("Exported: "),
                Span::styled(
                    target.component.exported.clone(),
                    Style::default().fg(crate::ui::component_exported_color(
                        &target.component.exported,
                    )),
                ),
            ]),
        ]),
        panes[0].inner(ratatui::layout::Margin::new(1, 1)),
    );
    let intent = panes[1].inner(ratatui::layout::Margin::new(1, 1));
    for (index, label) in ["Action", "Data URI", "Category", "Flags", "Extras"]
        .iter()
        .enumerate()
    {
        let val = if app.dynamic.editing && app.dynamic.focus == 1 && app.dynamic.row == index {
            app.dynamic.intent_input.value.clone()
        } else {
            value(&target, index).to_string()
        };
        let text = format!(
            "{label}: {val}{}",
            if index == 0 || index == 2 { " ▾" } else { "" }
        );
        hit(
            f,
            app,
            row(intent, index as u16),
            text,
            app.dynamic.focus == 1 && app.dynamic.row == index,
            Command::IntentField(index),
        );
        if (index == 0 || index == 2) && intent.width > 2 {
            app.hits.push((
                Rect::new(intent.right() - 2, intent.y + index as u16, 2, 1),
                Action::Dynamic(Command::IntentDropdown(index)),
            ));
        }
    }
    hit(
        f,
        app,
        row(intent, 5),
        "[ Send intent ]".into(),
        app.dynamic.focus == 1 && app.dynamic.row == 5,
        Command::LaunchIntent,
    );
    if app.dynamic.focus == 1
        && app.dynamic.editing
        && app.dynamic.row < 5
        && app.dynamic.choices.is_none()
        && intent.height > app.dynamic.row as u16
        && intent.width > 2
    {
        let labels = [
            "Action: ",
            "Data URI: ",
            "Category: ",
            "Flags: ",
            "Extras: ",
        ];
        let position = UnicodeWidthStr::width(labels[app.dynamic.row])
            + UnicodeWidthStr::width(
                &app.dynamic.intent_input.value[..app.dynamic.intent_input.cursor],
            );
        f.set_cursor_position((
            intent.x + (position as u16).min(intent.width - 1),
            intent.y + app.dynamic.row as u16,
        ));
    }
    let methods = panes[2].inner(ratatui::layout::Margin::new(1, 1));
    let controls = if app.dynamic.enumeration.is_some() {
        "Enumerating…"
    } else {
        "[ Enumerate · E ]"
    };
    hit(
        f,
        app,
        row(methods, 0),
        controls.into(),
        false,
        Command::Enumerate,
    );
    let start = app
        .dynamic
        .method_row
        .saturating_sub(methods.height.saturating_sub(2) as usize);
    let methods_to_draw = app
        .dynamic
        .methods
        .iter()
        .enumerate()
        .skip(start)
        .take(methods.height.saturating_sub(1) as usize)
        .map(|(i, m)| (i, m.clone()))
        .collect::<Vec<_>>();
    for (offset, (index, method)) in methods_to_draw.into_iter().enumerate() {
        let area = row(methods, offset as u16 + 1);
        let mut spans = vec![];
        if method.is_native {
            spans.push(Span::styled(
                "[native] ",
                Style::default().fg(Color::Rgb(255, 197, 110)),
            ));
        }
        spans.push(Span::styled(
            method.name.clone(),
            Style::default().fg(if method.lifecycle() {
                Color::Rgb(110, 184, 255)
            } else {
                Color::Rgb(191, 148, 255)
            }),
        ));
        spans.push(Span::styled(
            format!("({}) : {}", method.arguments.join(", "), method.returns),
            Style::default().fg(MUTED),
        ));
        f.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(
                if app.dynamic.method_row == index {
                    crate::ui::SELECTED
                } else {
                    BG
                },
            )),
            area,
        );
        app.hits
            .push((area, Action::Dynamic(Command::Method(index))));
    }

    if app.dynamic.hook_menu {
        let area = Rect::new(methods.x, methods.y, methods.width, 3.min(methods.height));
        f.render_widget(ratatui::widgets::Clear, area);
        f.render_widget(panel("Function", true), area);
        hit(
            f,
            app,
            area.inner(ratatui::layout::Margin::new(1, 1)),
            "Write Frida hook → Enter".into(),
            true,
            Command::InsertHook,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn autosave_writes_js_and_component_layout_survives_resize() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index.json"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("Test", &store.default_root, &[]).unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
            package: "com.test".into(),
        });
        let base = project.path.join("Android/com.test");
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = crate::app::Screen::Workspace;
        app.page = 2;
        app.dynamic.load(base.clone()).unwrap();
        app.dynamic.focus = 2;
        app.dynamic.editing = true;
        app.dynamic.insert("// autosaved E\\n");
        app.dynamic.poll();
        std::thread::sleep(std::time::Duration::from_millis(550));
        app.dynamic.poll();
        assert!(
            std::fs::read_to_string(dynamic::script_path(&base, 0, "custom").unwrap())
                .unwrap()
                .starts_with("// autosaved")
        );
        let component:crate::manifest::Component=serde_json::from_value(serde_json::json!({"type":"activity","name":"com.test.MainActivity","isExported":"Yes","exportedSource":"explicit","intentFilters":[],"attributes":{},"notes":[]})).unwrap();
        app.dynamic
            .config
            .send_component("com.test", &component)
            .unwrap();
        app.dynamic.fields();
        app.dynamic.focus = 2;
        app.dynamic.editing = true;
        assert!(
            !key(
                &mut app.dynamic,
                KeyEvent::new(KeyCode::Char('E'), KeyModifiers::SHIFT),
                None
            )
            .unwrap()
        );
        for (w, h) in [(64, 23), (120, 35), (180, 50)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        }
        app.dynamic.hook_menu = true;
        app.dynamic.methods.push(dynamic::component::Method {
            is_native: false,
            name: "test".into(),
            arguments: vec!["int".into()],
            returns: "int".into(),
        });
        action(&mut app.dynamic, Command::InsertHook, None).unwrap();
        assert!(app.dynamic.source().contains(".overload(\"int\")"));
        app.logcat.visible = true;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(64, 23)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
    }
}
