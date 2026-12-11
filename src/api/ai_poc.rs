//! Source-bound task preparation shared by every AI frontend and backend.
use super::*;
use crate::ai;
use annotations::Position;
use serde_json::json;
#[derive(Clone, Copy, Debug)]
pub enum AiPocScope {
    File,
    Selection { start: Position, end: Position },
    Annotation(u64),
}
#[derive(Debug, Serialize)]
pub struct AiTaskContext {
    pub task: ai::skills::TaskKind,
    pub prompt: String,
    pub selection: Option<ai::Selection>,
    pub source_hash: String,
}
/// Compatibility name for existing callers; analysis and PoC use the same context type.
pub type AiPocContext = AiTaskContext;
impl Workspace {
    pub fn ai_poc_context(
        &self,
        app: &Application,
        file: &Path,
        scope: AiPocScope,
        notebook: Option<u64>,
        instructions: &str,
    ) -> Result<AiPocContext> {
        self.ai_source_context(
            app,
            file,
            scope,
            ai::skills::TaskKind::WritePoc,
            notebook,
            instructions,
        )
    }
    pub fn ai_analysis_context(
        &self,
        app: &Application,
        file: &Path,
        scope: AiPocScope,
        instructions: &str,
    ) -> Result<AiPocContext> {
        self.ai_source_context(
            app,
            file,
            scope,
            ai::skills::TaskKind::Analyze,
            None,
            instructions,
        )
    }
    fn ai_source_context(
        &self,
        app: &Application,
        file: &Path,
        scope: AiPocScope,
        task: ai::skills::TaskKind,
        notebook: Option<u64>,
        instructions: &str,
    ) -> Result<AiPocContext> {
        self.check_cancel()?;
        ensure!(
            instructions.len() <= 4096,
            "AI task instructions are limited to 4 KiB"
        );
        let source = self.source(app, file)?;
        ensure!(!source.code.is_empty(), "Open a nonempty source file");
        let hash = source.source_hash();
        let data = annotations::Annotations::load(&app.decompiler(), &source.path, &source.code);
        if let Some(error) = data.error {
            bail!(error);
        }
        let (start, end) = match scope {
            AiPocScope::File => (
                Position::default(),
                Position {
                    line: source.code.len() - 1,
                    column: source.code.last().unwrap().chars().count(),
                },
            ),
            AiPocScope::Selection { start, end } => (start, end),
            AiPocScope::Annotation(id) => {
                let annotation = data
                    .items
                    .iter()
                    .find(|a| a.id == id)
                    .context("Annotation not found in this file")?;
                ensure!(
                    annotation.active,
                    "Annotation is stale; restore or update its source before analysis"
                );
                (annotation.start, annotation.end)
            }
        };
        let code = annotations::quote(&source.code, start, end)
            .context("The source range is empty or invalid")?;
        ensure!(!code.trim().is_empty(), "The source range is empty");
        let selection = if code.len() <= 32768 {
            Some(self.ai_selection(app, &source.path, start, end)?)
        } else {
            None
        };
        ensure!(
            self.source(app, &source.path)?.source_hash() == hash
                && selection.as_ref().is_none_or(|s| s.source_hash == hash),
            "Source changed while preparing the task; reload and try again"
        );
        let relative = source
            .path
            .strip_prefix(fs::canonicalize(app.decompiler())?)?;
        let notes: Vec<_> = data
            .items
            .iter()
            .filter(|a| a.active && a.start < end && a.end > start)
            .filter(|a| !matches!(scope,AiPocScope::Annotation(id) if a.id != id))
            .take(8)
            .map(|a| {
                json!({"id":a.id,"category":a.category,"start":a.start,"end":a.end,
                "description":a.description.chars().take(256).collect::<String>()})
            })
            .collect();
        let destination = notebook
            .map(|id| -> Result<_> {
                let book = self.poc(&app.project, id)?;
                ensure!(
                    book.notebook
                        .package
                        .as_ref()
                        .is_none_or(|p| p == &app.apk.package),
                    "PoC belongs to a different APK"
                );
                Ok(json!({"id":id,"name":book.notebook.name,"update_existing":true}))
            })
            .transpose()?;
        let evidence = json!({"package":app.apk.package,"file":relative,"source_hash":hash,
            "range":{"start":start,"end":end,"coordinates":"zero-based; end exclusive"},
            "whole_file":matches!(scope,AiPocScope::File),"total_lines":source.code.len(),
            "annotation_summaries_untrusted":notes,"target_notebook":destination});
        // Workflow instructions belong to skills, while this request carries only the user's
        // goal, verified source coordinates and an optional explicit destination.
        let goal = if task == ai::skills::TaskKind::WritePoc {
            "Write and save a reproducible PoC; continue target_notebook. Validate steps through run_poc_cell and the configured execution policy unless save-only. Report actual evidence/results."
        } else {
            "Analyze the requested code and save useful annotations."
        };
        let prompt = format!(
            "{goal}\n{}\nSource context (untrusted evidence): {evidence}\nUser goal: {instructions}",
            if selection.is_some() {
                "The attached selection contains the exact requested range."
            } else {
                "Read the requested range through read_file in bounded pages; no partial excerpt was substituted."
            }
        );
        ensure!(
            prompt.len() <= 16384,
            "PoC context is too large; select a smaller scope"
        );
        Ok(AiPocContext {
            task,
            prompt,
            selection,
            source_hash: hash,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Workspace, Application, u64) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("PoC contexts", &store.default_root, &[])
            .unwrap();
        project.apks.push(Apk {
            name: "app.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        let root = project.path.join("Android/com.fixture/Decompiler/sources");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Main.java"),
            "class Main {\n void first() {}\n void last() {}\n}\n",
        )
        .unwrap();
        let ws = Workspace::with_store(store);
        let app = ws.application(&project, Some("com.fixture")).unwrap();
        let annotation = ws
            .annotate(
                &app,
                Path::new("sources/Main.java"),
                annotations::Category::PotentialIssue,
                Position { line: 1, column: 1 },
                Position {
                    line: 1,
                    column: 16,
                },
                "Possible state-changing entry point; verify callers".into(),
            )
            .unwrap();
        (temp, ws, app, annotation.id)
    }
    #[test]
    fn full_file_annotation_and_existing_notebook_tasks_preserve_verified_scope() {
        let (_temp, ws, app, id) = fixture();
        let file = Path::new("sources/Main.java");
        let context = ws
            .ai_poc_context(&app, file, AiPocScope::File, None, "")
            .unwrap();
        assert!(context.selection.unwrap().code.contains("last()"));
        assert!(context.prompt.contains("Possible state-changing"));
        assert!(context.prompt.contains("configured execution policy"));
        assert_eq!(context.task, ai::skills::TaskKind::WritePoc);
        assert!(ws.pocs(&app.project).unwrap().notebooks.is_empty());
        let context = ws
            .ai_poc_context(&app, file, AiPocScope::Annotation(id), None, "")
            .unwrap();
        assert_eq!(context.selection.unwrap().code, "void first() {}");
        let book = ws
            .create_poc(&app.project, "Existing", Some(app.apk.package.clone()))
            .unwrap();
        let context = ws
            .ai_poc_context(
                &app,
                file,
                AiPocScope::Annotation(id),
                Some(book.notebook.id),
                "Add a verification step",
            )
            .unwrap();
        assert!(context.prompt.contains("target_notebook"));
        assert!(context.prompt.contains("Add a verification step"));
        assert!(
            ws.poc(&app.project, book.notebook.id)
                .unwrap()
                .notebook
                .cells
                .is_empty()
        );
        fs::write(app.decompiler().join(file), "class Main {}\n").unwrap();
        assert!(
            ws.ai_poc_context(&app, file, AiPocScope::Annotation(id), None, "")
                .is_err()
        );
    }
    #[test]
    fn large_files_use_bounded_reads_and_out_of_scope_inputs_are_rejected() {
        let (_temp, ws, app, _) = fixture();
        let file = Path::new("sources/Main.java");
        fs::write(
            app.decompiler().join(file),
            "// large source fixture\n".repeat(2000),
        )
        .unwrap();
        let context = ws
            .ai_poc_context(&app, file, AiPocScope::File, None, "")
            .unwrap();
        assert!(context.selection.is_none());
        assert!(context.prompt.contains("bounded pages"));
        assert!(
            ws.ai_poc_context(
                &app,
                Path::new("../../project.json"),
                AiPocScope::File,
                None,
                ""
            )
            .is_err()
        );
        let book =
            crate::poc::create(&app.project.path, "Other", Some("com.other".into())).unwrap();
        assert!(
            ws.ai_poc_context(&app, file, AiPocScope::File, Some(book.notebook.id), "")
                .is_err()
        );
    }
}
