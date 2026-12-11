//! Page-local module selection. Every navigation path captures and restores focus here.
use crate::app::{API, App, PAGES, POC, SETTINGS};
impl App {
    fn module_focus(&self) -> usize {
        match self.page {
            0 | 1 | 3 => self.content.focus,
            2 => self.dynamic.focus,
            crate::app::VULNERABILITIES => self.vulnerabilities.focus,
            API => self.endpoints.focus,
            POC => usize::from(self.poc.output_focus),
            SETTINGS => usize::from(!self.settings.sidebar_focus),
            _ => 0,
        }
    }
    pub(crate) fn remember_page_focus(&mut self) {
        if let Some(name) = PAGES.get(self.page) {
            self.page_focus.insert((*name).into(), self.module_focus());
        }
    }
    pub(crate) fn restore_page_focus(&mut self) {
        let focus = PAGES
            .get(self.page)
            .and_then(|p| self.page_focus.get(*p))
            .copied()
            .unwrap_or(0);
        match self.page {
            0 => self.content.focus = focus.min(5),
            1 => self.content.focus = focus.min(1),
            3 => self.content.focus = focus.min(2),
            2 => self.dynamic.focus = focus.min(4),
            crate::app::VULNERABILITIES => self.vulnerabilities.focus = focus.min(1),
            API => self.endpoints.focus = focus.min(3),
            POC => {
                self.poc.output_focus = focus == 1
                    && self
                        .poc
                        .current_cell()
                        .is_some_and(|c| c.input.kind.executable())
            }
            SETTINGS => self.settings.sidebar_focus = focus == 0,
            _ => {}
        }
    }
    pub(crate) fn activate_page(&mut self, page: usize) {
        if page >= PAGES.len() {
            return;
        }
        if self.page == page {
            self.remember_page_focus();
            return;
        }
        self.remember_page_focus();
        if self.page == 1 && self.browser_search() {
            self.search = None;
        }
        self.page = page;
        self.restore_page_focus();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Action, store::Store};
    #[test]
    fn focus_is_page_local_for_navigation_and_survives_project_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        store.create("Focus", &store.default_root, &[]).unwrap();
        let mut app = App::new(store.clone());
        let expected = [(0, 4), (1, 1), (2, 3), (3, 2), (API, 1), (SETTINGS, 1)];
        for &(page, focus) in &expected {
            app.act(Action::Page(page));
            match page {
                0 | 1 | 3 => app.content.focus = focus,
                2 => app.dynamic.focus = focus,
                API => app.endpoints.focus = focus,
                SETTINGS => app.settings.sidebar_focus = false,
                _ => {}
            }
        }
        for &(page, focus) in expected.iter().rev() {
            app.act(Action::Page(page));
            assert_eq!(app.module_focus(), focus, "page {}", PAGES[page]);
        }
        app.save_editor().unwrap();
        let mut restored = App::new(store);
        for &(page, focus) in &expected {
            restored.act(Action::Page(page));
            assert_eq!(restored.module_focus(), focus, "restored {}", PAGES[page]);
        }
    }
    #[test]
    fn source_navigation_can_override_focus_without_losing_static_selection() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        });
        app.page = 0;
        app.content.focus = 2;
        app.activate_page(1);
        app.content.focus = 1;
        app.activate_page(0);
        assert_eq!(app.content.focus, 2);
        app.activate_page(1);
        assert_eq!(app.content.focus, 1);
    }
}
