//! Context selection and key routing: a single adapter in front of the existing operation handlers.
use crate::{
    app::{API, App, POC, SETTINGS, Screen},
    shortcuts::Context,
};
impl App {
    pub(crate) fn shortcut_context(&self) -> Option<(Context, bool)> {
        use Context::*;
        if self.code_menu.is_some()
            || self.item_menu.is_some()
            || self.menu.is_some()
            || self.project_menu.is_some()
            || self.browser.is_some()
            || self.permission_popup
            || self.annotation_draft.is_some()
            || self.content.annotation_popup.is_some()
            || self.static_menu.is_some()
            || self.workflow.active()
            || self.rename.dialog.is_some()
            || self.deobfuscation.dialog.is_some()
            || self.poc.capturing()
            || self.search.is_some()
            || self.job.is_some()
        {
            return None;
        }
        if self.ai.visible && self.ai.focused {
            if self.ai.pending_question.is_some() {
                return Some((AiPrompt, true));
            }
            return Some((
                if self.ai.history_focus {
                    AiHistory
                } else {
                    AiPrompt
                },
                !self.ai.history_focus,
            ));
        }
        if self.logcat.visible && self.logcat.focused {
            return if self.logcat.level_menu.is_some() {
                None
            } else {
                Some((Logcat, self.logcat.editing))
            };
        }
        match self.screen {
            Screen::Projects => Some((Projects, false)),
            Screen::Create => Some((Create, true)),
            Screen::Workspace => match self.page {
                SETTINGS => self.settings.shortcut_context(),
                0 => Some((
                    match self.content.focus {
                        2 => Components,
                        3 => Details,
                        4 => Permissions,
                        5 => Webviews,
                        _ => StaticInfo,
                    },
                    self.content.focus == 5 && self.webviews.searching,
                )),
                1 => Some((if self.content.focus == 0 { Files } else { Code }, false)),
                2 => self.dynamic.shortcut_context(),
                3 => Some((
                    match self.content.focus {
                        0 => DeviceFiles,
                        1 => DevicePreview,
                        _ => Memory,
                    },
                    self.content.focus == 2 && self.memory.editing,
                )),
                crate::app::VULNERABILITIES => {
                    Some((Vulnerabilities, self.vulnerabilities.searching))
                }
                API => self.endpoints.shortcut_context(),
                POC => {
                    if self.poc.popup.is_some() || self.poc.search.is_some() {
                        None
                    } else {
                        Some((
                            if self.poc.output_focus {
                                PocOutput
                            } else {
                                Poc
                            },
                            self.poc.editing,
                        ))
                    }
                }
                _ => None,
            },
        }
    }
}
impl crate::dynamic_tui::State {
    pub(crate) fn shortcut_context(&self) -> Option<(Context, bool)> {
        use Context::*;
        if self.choices.is_some()
            || self.hook_menu
            || self.execution_menu.is_some()
            || self.output_menu.is_some()
            || self.catalog.input.is_some()
            || self.catalog.remote.is_some()
        {
            return None;
        }
        let component = self
            .config
            .tabs
            .get(self.config.active)
            .is_some_and(|t| t.target.is_some());
        let context = match self.focus {
            0 if component => Component,
            0 => Traffic,
            1 if component => Intent,
            1 => Builtins,
            2 => Script,
            3 => Output,
            _ => Functions,
        };
        Some((context, self.editing || self.naming.is_some()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::Action,
        settings_tui::{self, Section},
        shortcuts::Key,
        store::Store,
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn settings_capture_conflicts_persist_and_dispatch_without_touching_text() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("data/projects.json"),
            default_root: temp.path().join("projects"),
        };
        store.create("Fixture", &store.default_root, &[]).unwrap();
        let mut app = App::new(store.clone());
        app.act(Action::Page(SETTINGS));
        app.settings
            .action(settings_tui::Command::Section(Section::Shortcuts));
        app.settings.sidebar_focus = false;
        app.settings.shortcuts.query = "ai.toggle".into();
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        key(&mut app, KeyCode::Char('e'));
        assert!(app.settings.shortcuts.capture.is_some());
        key(&mut app, KeyCode::F(2));
        assert!(!app.logcat.visible);
        assert!(
            app.settings
                .shortcuts
                .capture
                .as_ref()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("Logcat")
        );
        key(&mut app, KeyCode::Enter);
        assert!(app.settings.shortcuts.capture.is_some());
        assert!(!app.settings.shortcuts.store.path.exists());
        key(&mut app, KeyCode::F(12));
        assert!(!app.ai.visible);
        key(&mut app, KeyCode::Enter);
        assert!(app.settings.shortcuts.capture.is_none());
        let path = app.settings.shortcuts.store.path.clone();
        assert!(path.exists());
        key(&mut app, KeyCode::F(8));
        assert!(!app.ai.visible);
        key(&mut app, KeyCode::F(12));
        assert!(app.ai.visible);
        app.paste("q/ABC");
        assert_eq!(app.ai.input.value, "q/ABC");
        key(&mut app, KeyCode::F(12));
        assert!(!app.ai.visible);
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("Shortcuts") && text.contains("F12"));
        let restored = App::new(store);
        assert_eq!(
            restored
                .settings
                .shortcuts
                .keymap
                .keys(crate::shortcuts::Keymap::operation("ai.toggle").unwrap()),
            vec![Key::parse("F12").unwrap()]
        );
        app.settings
            .shortcuts
            .action(settings_tui::shortcuts::Command::Reset);
        assert_eq!(
            app.settings
                .shortcuts
                .keymap
                .keys(crate::shortcuts::Keymap::operation("ai.toggle").unwrap()),
            vec![Key::parse("F8").unwrap()]
        );
    }
    #[test]
    fn settings_sidebar_reaches_shortcuts_and_capture_is_escape_safe_at_small_sizes() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        });
        app.act(Action::Page(SETTINGS));
        for code in [
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char('e'),
        ] {
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        assert_eq!(app.settings.section, Section::Shortcuts);
        assert!(app.settings.shortcuts.capture.is_some());
        for (w, h) in [(64, 23), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(text.contains("Change shortcut"));
        }
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.settings.shortcuts.capture.is_none());
        assert!(!app.settings.shortcuts.store.path.exists());
    }
}
