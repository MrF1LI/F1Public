//! Contextual PoC entry points; persistence and AI execution stay behind Workspace APIs.
use crate::{
    api::{AiPocScope, Workspace},
    app::App,
    input::Input,
};
use anyhow::{Context, Result, ensure};
impl App {
    fn prepare_ai_poc(&self, scope: AiPocScope) -> Result<crate::api::AiPocContext> {
        let project = self.current.as_ref().context("No project selected")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("No APK selected")?;
        let file = self
            .content
            .opened
            .as_ref()
            .context("Open a source file first")?;
        let ws = Workspace::with_store(self.store.clone());
        let app = ws.application(project, Some(&apk.package))?;
        let context = ws.ai_poc_context(&app, file, scope, None, "")?;
        ensure!(
            context.source_hash == crate::annotations::source_hash(&self.content.code),
            "Source changed on disk; reopen it before writing a PoC"
        );
        Ok(context)
    }
    pub(crate) fn ai_write_poc(&mut self, scope: AiPocScope) {
        let result = (|| -> Result<()> {
            ensure!(
                self.ai.run.is_none(),
                "Cancel or finish the current AI task first"
            );
            let context = self.prepare_ai_poc(scope)?;
            self.save_poc()?;
            let project = self.current.as_ref().unwrap();
            let package = project.apks[self.content.app].package.clone();
            self.ai.bind(project.path.clone(), Some(package));
            self.ai.task = context.task;
            self.ai.selection = context.selection;
            self.ai.tools = true;
            self.ai.visible = true;
            self.ai.focused = true;
            self.logcat.focused = false;
            self.content.annotation_popup = None;
            self.ai.input = Input::new(context.prompt);
            self.ai_send()
        })();
        if let Err(e) = result {
            self.message = format!("{e:#}");
            self.ai.status = self.message.clone();
        }
    }
    pub(crate) fn ai_poc_annotation(&mut self, index: usize) {
        if let Some(annotation) = self.content.annotations.items.get(index) {
            self.ai_write_poc(AiPocScope::Annotation(annotation.id));
        } else {
            self.message = "Select an annotation first".into();
        }
    }
    pub(crate) fn ai_edit_poc(&mut self) {
        let result = (|| -> Result<()> {
            ensure!(
                self.ai.run.is_none(),
                "Cancel or finish the current AI task first"
            );
            self.save_poc()?;
            let project = self.current.as_ref().context("No project")?;
            let book = self
                .poc
                .book
                .as_ref()
                .context("Create or select a PoC first")?;
            let id = book.notebook.id;
            let package = book.notebook.package.clone();
            self.ai.bind(project.path.clone(), package);
            self.ai.task = crate::ai::skills::TaskKind::WritePoc;
            self.ai.selection = None;
            self.ai.tools = true;
            self.ai.visible = true;
            self.ai.focused = true;
            self.logcat.focused = false;
            self.ai.input = Input::new(format!(
                "Edit existing PoC notebook ID {id}; read it first and preserve unrelated cells. Save changes without running them. Requested changes: "
            ));
            self.ai.status = "Describe the notebook changes, then press Enter".into();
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
    use crate::{
        annotations::{Category, Popup, Position},
        app::{Action, Screen},
        store::{Apk, Store},
    };
    #[test]
    fn annotation_context_and_menu_preserve_cursor_and_do_not_run_a_model() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("AI PoC", &store.default_root, &[]).unwrap();
        project.apks.push(Apk {
            name: "app.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        let root = project.path.join("Android/com.fixture/Decompiler");
        std::fs::create_dir_all(root.join("sources")).unwrap();
        let file = root.join("sources/Main.java");
        std::fs::write(&file, "class Main {\n void first() {}\n}\n").unwrap();
        let ws = Workspace::with_store(store.clone());
        let application = ws.application(&project, Some("com.fixture")).unwrap();
        let annotation = ws
            .annotate(
                &application,
                &file,
                Category::PotentialIssue,
                Position { line: 1, column: 1 },
                Position {
                    line: 1,
                    column: 16,
                },
                "Check method preconditions".into(),
            )
            .unwrap();
        let mut app = App::new(store);
        app.current = Some(project);
        app.screen = Screen::Workspace;
        app.page = 1;
        app.content.root = root;
        app.content.preview(file.clone()).unwrap();
        app.content.focus = 1;
        app.content.cursor = Position { line: 1, column: 2 };
        app.content.anchor = Some(Position { line: 1, column: 0 });
        let cursor = app.content.cursor;
        let anchor = app.content.anchor;
        let context = app
            .prepare_ai_poc(AiPocScope::Annotation(annotation.id))
            .unwrap();
        assert!(context.prompt.contains("Check method preconditions"));
        assert_eq!(context.selection.unwrap().code, "void first() {}");
        assert_eq!((app.content.cursor, app.content.anchor), (cursor, anchor));
        assert!(app.ai.run.is_none());
        app.content.annotation_popup = Some(Popup::List(0));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        assert!(
            app.hits
                .iter()
                .any(|(_, a)| matches!(a, Action::AnnotationPoc(0)))
        );
        std::fs::write(file, "class Changed {}\n").unwrap();
        assert!(
            app.prepare_ai_poc(AiPocScope::File)
                .unwrap_err()
                .to_string()
                .contains("changed on disk")
        );
    }
}
