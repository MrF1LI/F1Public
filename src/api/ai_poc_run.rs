//! Execution-task preparation; actual execution remains in the existing approved cell runner.
use super::*;
impl Workspace {
    pub fn ai_poc_run_context(
        &self,
        project: &Project,
        package: Option<&str>,
        selector: Option<&str>,
        instructions: &str,
    ) -> Result<AiTaskContext> {
        self.check_cancel()?;
        ensure!(
            instructions.len() <= 4096,
            "Additional instructions are limited to 4 KiB"
        );
        let mut catalog = self.pocs(project)?;
        catalog.notebooks.retain(|b| {
            package.is_none() || b.package.is_none() || b.package.as_deref() == package
        });
        let target = if let Some(selector) = selector {
            let matches = catalog
                .notebooks
                .iter()
                .filter(|b| b.name == selector || b.id.to_string() == selector)
                .collect::<Vec<_>>();
            ensure!(
                matches.len() == 1,
                "PoC not found or ambiguous in the selected APK; choose its exact name or ID"
            );
            let target = matches[0];
            let book = self.poc(project, target.id)?;
            ensure!(
                book.notebook
                    .cells
                    .iter()
                    .any(|c| c.input.kind.executable()),
                "This PoC contains no executable cells"
            );
            serde_json::json!({"id": target.id, "name":target.name,"package":target.package,"revision":book.revision})
        } else {
            ensure!(
                !catalog.notebooks.is_empty(),
                "No PoCs are available for the selected APK"
            );
            serde_json::Value::Null
        };
        Ok(AiTaskContext {
            task: crate::ai::skills::TaskKind::RunPoc,
            selection: None,
            source_hash: String::new(),
            prompt: format!(
                "Run an existing saved PoC step by step and inspect its actual outputs. Target: {target}. First list/read the chosen notebook; if no exact target is provided, ask the user to choose. Do not create new notebooks. Only modify the selected notebook after the runner obtains explicit repair consent. Read evidence cells without executing them. Run executable cells in saved order using run_poc_cell, let F1 apply its configured Ask/Auto policy and await each result before continuing. Inspect output, paging read_poc_output when needed. On failure or timeout, follow the runner's repair_allowed result: with approval, inspect relevant source and save corrected cells using put_poc_cell; without approval, stop. Reruns use the same execution policy. Report observed results and unmet goals honestly; never invent a flag. User goal / additional instructions: {instructions}"
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_preparation_resolves_exact_notebooks_and_never_executes() {
        let temp = tempfile::tempdir().unwrap();
        let ws = Workspace::with_store(Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        });
        let mut project = ws
            .store
            .create("Runs", &ws.store.default_root, &[])
            .unwrap();
        for package in ["com.one", "com.two"] {
            project.apks.push(Apk {
                name: "app.apk".into(),
                file: format!("Android/{package}/file.apk").into(),
                size: 0,
                package: package.into(),
            });
        }
        let mut book = ws
            .create_poc(&project, "PoC4", Some("com.one".into()))
            .unwrap();
        assert!(
            ws.ai_poc_run_context(&project, Some("com.one"), Some("PoC4"), "")
                .is_err()
        );
        book = ws
            .append_poc_cell(
                &project,
                book.notebook.id,
                &book.revision,
                crate::poc::CellInput::new("Run", crate::poc::Kind::Bash, "printf fixture"),
            )
            .unwrap();
        for selector in ["PoC4", &book.notebook.id.to_string()] {
            let context = ws
                .ai_poc_run_context(&project, Some("com.one"), Some(selector), "find the flag")
                .unwrap();
            assert_eq!(context.task, crate::ai::skills::TaskKind::RunPoc);
            assert!(context.selection.is_none() && context.prompt.contains("find the flag"));
        }
        assert!(
            ws.ai_poc_run_context(&project, Some("com.two"), Some("PoC4"), "")
                .is_err()
        );
        assert!(
            ws.ai_poc_run_context(&project, None, Some("missing"), "")
                .is_err()
        );
        assert!(
            ws.ai_poc_run_context(&project, None, None, "")
                .unwrap()
                .prompt
                .contains("ask the user to choose")
        );
        assert!(ws.poc_runs(&project, book.notebook.id).unwrap().is_empty());
        assert_eq!(
            ws.poc(&project, book.notebook.id).unwrap().revision,
            book.revision
        );
    }
}
