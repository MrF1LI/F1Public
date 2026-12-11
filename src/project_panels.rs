//! Project-owned auxiliary panels. Global Settings may retain the last loaded project.
use crate::app::{App, SETTINGS, Screen};
impl App {
    pub(crate) fn has_project_context(&self) -> bool {
        self.screen == Screen::Workspace
            && self.current.is_some()
            && !(self.page == SETTINGS && self.settings_from_projects)
    }
    pub(crate) fn close_project_panels(&mut self) {
        self.ai.close_project();
        self.logcat.reset_project();
        self.logcat_area = Default::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ai_tui, app::Action, store::Store};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn panels_stay_with_project_pages_but_close_on_leave_and_switch() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let first = store.create("First", &store.default_root, &[]).unwrap();
        let second = store.create("Second", &store.default_root, &[]).unwrap();
        let mut app = App::new(store);
        let open = |app: &mut App, name: &str| {
            let i = app.projects.iter().position(|p| p.name == name).unwrap();
            app.act(Action::Open(i));
            assert!(app.has_project_context());
        };
        open(&mut app, &first.name);
        app.ai_action(ai_tui::Command::Toggle);
        assert!(app.ai.visible);
        app.ai.transcript = "Project-private conversation".into();
        app.logcat.visible = true;
        app.logcat.input = crate::input::Input::new("package:first".into());
        app.logcat.packages.push("first".into());
        app.logcat.requested = Some("fixture-device".into());
        app.act(Action::Page(1));
        app.act(Action::Page(SETTINGS));
        assert!(app.ai.visible && app.logcat.visible);
        assert!(app.ai.transcript.contains("private"));
        app.act(Action::Back);
        assert!(!app.has_project_context());
        assert!(!app.ai.visible && !app.ai.focused && app.ai.run.is_none());
        assert!(app.ai.transcript.is_empty() && app.ai.pending_question.is_none());
        assert!(!app.logcat.visible && !app.logcat.running);
        assert!(app.logcat.packages.is_empty() && app.logcat.input.value.is_empty());
        assert_eq!(app.logcat.requested.as_deref(), Some("fixture-device"));
        // Retaining a loaded project for editor persistence does not grant a global context.
        assert!(app.current.is_some());
        app.ai_action(ai_tui::Command::Toggle);
        app.act(Action::LogToggle);
        assert!(!app.ai.visible && !app.logcat.visible);
        app.act(Action::Page(SETTINGS));
        assert!(!app.has_project_context());
        app.ai_action(ai_tui::Command::Toggle);
        app.act(Action::LogToggle);
        assert!(!app.ai.visible && !app.logcat.visible);
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert_eq!(app.ai.area.width, 0);
        assert_eq!(app.logcat_area.width, 0);
        open(&mut app, &first.name);
        app.ai_action(ai_tui::Command::Toggle);
        app.ai.transcript = "Old project".into();
        app.logcat.visible = true;
        open(&mut app, &second.name);
        assert!(!app.ai.visible && !app.logcat.visible);
        assert!(app.ai.transcript.is_empty());
        app.ai_action(ai_tui::Command::Toggle);
        assert!(app.ai.visible && app.ai.transcript.is_empty());
        app.act(Action::New);
        assert!(!app.ai.visible && !app.has_project_context());
    }
}
