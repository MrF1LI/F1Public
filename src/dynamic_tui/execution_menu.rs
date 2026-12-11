//! Module-local execution menus. Copying and PoC creation never start a device operation.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Intent,
    Frida,
}
#[derive(Clone, Copy)]
pub struct Menu {
    pub kind: Kind,
    pub tab_id: u64,
    pub selected: usize,
}
impl Kind {
    fn labels(self) -> [&'static str; 3] {
        [
            if self == Self::Intent {
                "Send intent"
            } else {
                "Run scripts (F5)"
            },
            "Copy command",
            "Add to PoC",
        ]
    }
}
pub(super) fn action(state: &mut State, command: Command) -> bool {
    match command {
        Command::ExecutionDismiss => state.execution_menu = None,
        Command::ExecutionChoice(index) => {
            if index < 3
                && let Some(menu) = state.execution_menu.take()
            {
                state.execution_request = Some((menu.kind, index, menu.tab_id));
            }
        }
        _ => return false,
    }
    true
}
pub(super) fn key(state: &mut State, key: KeyEvent) -> bool {
    if let Some(menu) = &mut state.execution_menu {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => menu.selected = (menu.selected + 2) % 3,
            KeyCode::Down | KeyCode::Char('j') => menu.selected = (menu.selected + 1) % 3,
            KeyCode::Enter => {
                let choice = menu.selected;
                action(state, Command::ExecutionChoice(choice));
            }
            KeyCode::Esc => state.execution_menu = None,
            _ => (),
        }
        return true;
    }
    if key.code != KeyCode::Enter
        || !key.modifiers.contains(KeyModifiers::SHIFT)
        || state.naming.is_some()
        || state.output_menu.is_some()
        || state.choices.is_some()
        || state.hook_menu
    {
        return false;
    }
    let kind = if state.focus == 2 {
        Kind::Frida
    } else if state.focus == 1
        && state.row == 5
        && !state.editing
        && state.config.tabs[state.config.active].target.is_some()
    {
        Kind::Intent
    } else {
        return false;
    };
    state.completion = None;
    state.execution_menu = Some(Menu {
        kind,
        tab_id: state.config.tabs[state.config.active].id,
        selected: 0,
    });
    true
}
pub(super) fn draw(f: &mut Frame, app: &mut App) {
    let Some(menu) = app.dynamic.execution_menu else {
        return;
    };
    let module = if menu.kind == Kind::Intent {
        app.dynamic.intent_area
    } else {
        app.dynamic.editor_area
    };
    let width = 26.min(module.width).min(f.area().width);
    let height = 5.min(f.area().height);
    let x = module.x.min(f.area().right().saturating_sub(width));
    let anchor = if menu.kind == Kind::Intent {
        module.bottom().saturating_sub(1)
    } else {
        module.y
            + app.dynamic.source()[..app.dynamic.cursor.min(app.dynamic.source().len())]
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
                .saturating_sub(app.dynamic.scroll)
                .min(module.height.saturating_sub(1) as usize) as u16
            + 1
    };
    let area = Rect::new(
        x,
        anchor.min(f.area().bottom().saturating_sub(height)),
        width,
        height,
    );
    f.render_widget(ratatui::widgets::Clear, area);
    let block = panel(
        if menu.kind == Kind::Intent {
            "Intent actions"
        } else {
            "Frida actions"
        },
        true,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.hits
        .push((f.area(), Action::Dynamic(Command::ExecutionDismiss)));
    for (index, label) in menu.kind.labels().iter().enumerate() {
        if index >= inner.height as usize {
            break;
        }
        hit(
            f,
            app,
            row(inner, index as u16),
            (*label).into(),
            menu.selected == index,
            Command::ExecutionChoice(index),
        );
    }
}
impl App {
    pub(crate) fn dynamic_execution_action(&mut self, kind: Kind, choice: usize, tab_id: u64) {
        let result = (|| -> Result<()> {
            ensure!(
                self.dynamic.config.tabs[self.dynamic.config.active].id == tab_id,
                "Dynamic tab changed; reopen the command menu"
            );
            if choice == 0 {
                return self.dynamic.action(
                    if kind == Kind::Intent {
                        Command::LaunchIntent
                    } else {
                        Command::Run
                    },
                    &self.content.info.package,
                    self.device_override.clone(),
                );
            }
            self.dynamic.save()?;
            let ws = crate::api::Workspace::with_store(self.store.clone());
            let project = self.current.as_ref().context("No project selected")?;
            let apk = project
                .apks
                .get(self.content.app)
                .context("No APK selected")?;
            let app = ws.application(project, Some(&apk.package))?;
            let id = self.dynamic.config.tabs[self.dynamic.config.active].id;
            if choice == 1 {
                ensure!(self.action_job.is_none(), "An item action is still running");
                let command = if kind == Kind::Intent {
                    ws.dynamic_intent_command(&app, id, self.device_override.as_deref())?
                } else {
                    ws.dynamic_frida_command(&app, id, self.device_override.as_deref())?
                };
                let (tx, result) = mpsc::channel();
                self.action_job = Some(result);
                self.message = "Copying command…".into();
                std::thread::spawn(move || {
                    let _ = tx.send(
                        crate::item_actions::copy(&command).unwrap_or_else(|e| format!("{e:#}")),
                    );
                });
            } else if choice == 2 {
                let cell = if kind == Kind::Intent {
                    ws.poc_dynamic_intent(&app, id)?
                } else {
                    ws.poc_dynamic_run(&app, id)?
                };
                self.send_to_poc(cell);
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.message = format!("{e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn component_state() -> State {
        let mut state = State::default();
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="true"/></application></manifest>"#;
        let component = crate::manifest::parse(xml, &Default::default())
            .unwrap()
            .0
            .remove(0);
        state.config.send_component("com.test", &component).unwrap();
        state.focus = 1;
        state.row = 5;
        state
    }
    #[test]
    fn intent_menu_never_sends_until_the_user_chooses_an_action() {
        let mut state = component_state();
        let id = state.config.tabs[state.config.active].id;
        assert!(
            state
                .key(
                    KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
                    "com.test",
                    None
                )
                .unwrap()
        );
        assert_eq!(state.execution_menu.unwrap().kind, Kind::Intent);
        assert!(!state.proxy_busy);
        assert!(state.run.is_none());
        state
            .key(
                KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                "com.test",
                None,
            )
            .unwrap();
        state
            .key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                "com.test",
                None,
            )
            .unwrap();
        assert_eq!(state.execution_request, Some((Kind::Intent, 1, id)));
        assert!(!state.proxy_busy);
        state.execution_request = None;
        state.row = 0;
        assert!(!key(
            &mut state,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT)
        ));
    }
    #[test]
    fn editor_menu_takes_priority_over_suggestions_and_preserves_source_and_edit_mode() {
        let mut state = State {
            focus: 2,
            editing: true,
            ..Default::default()
        };
        state.script_mut().source = "Java.pe".into();
        state.cursor = 7;
        state.refresh_completion(true);
        assert!(state.completion.is_some());
        state
            .key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
                "com.test",
                None,
            )
            .unwrap();
        assert_eq!(state.execution_menu.unwrap().kind, Kind::Frida);
        state.insert("ignored while the menu is open");
        assert_eq!(state.source(), "Java.pe");
        assert_eq!(state.cursor, 7);
        assert!(state.editing);
        assert!(state.run.is_none());
        state
            .key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                "com.test",
                None,
            )
            .unwrap();
        assert!(state.execution_menu.is_none());
        assert!(state.editing);
        state.refresh_completion(true);
        state
            .key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                "com.test",
                None,
            )
            .unwrap();
        assert_eq!(state.source(), "Java.perform");
        state.begin_selection(true);
        let selected = state.selected_text();
        state
            .key(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
                "com.test",
                None,
            )
            .unwrap();
        assert!(!state.selection_menu);
        state
            .key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                "com.test",
                None,
            )
            .unwrap();
        assert_eq!(state.selected_text(), selected);
    }
    #[test]
    fn menus_render_in_small_and_large_workspaces_with_clickable_actions() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut p = store.create("Menu", &store.default_root, &[]).unwrap();
        p.apks.push(crate::store::Apk {
            name: "file.apk".into(),
            package: "com.test".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
        });
        let mut app = App::new(store);
        app.current = Some(p);
        app.screen = crate::app::Screen::Workspace;
        app.page = 2;
        app.dynamic = component_state();
        for (width, height) in [(64, 23), (140, 40)] {
            for kind in [Kind::Intent, Kind::Frida] {
                app.dynamic.focus = if kind == Kind::Intent { 1 } else { 2 };
                app.dynamic.execution_menu = Some(Menu {
                    kind,
                    tab_id: 1,
                    selected: 0,
                });
                let mut terminal =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                        .unwrap();
                terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
                let text: String = terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(text.contains("Copy command") && text.contains("Add to PoC"));
                assert_eq!(
                    app.hits
                        .iter()
                        .filter(|(_, a)| matches!(a, Action::Dynamic(Command::ExecutionChoice(_))))
                        .count(),
                    3
                );
            }
        }
    }
}
