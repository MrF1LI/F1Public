//! Panel command language. Parsing and preparation never call a model or execute source code.
use super::*;

pub(super) const HELP: &str = "## AI commands\n\n- `/scan-vulns [-- instructions]` — review the application, save findings and report missing tools.\n- `/analyze [file|selection|project|PATH] [-- instructions]` — analyze and annotate code; `/scan` is an alias.\n- `/poc [file|selection|PATH] [-- instructions]` — prepare or update a PoC for review.\n- `/run-poc [ID|NAME] [-- instructions]` — choose and execute a saved PoC step by step, inspecting outputs. Each executable cell uses the existing approval flow.\n- `/mode ask|auto|default` — choose execution approval policy; Auto approves enabled actions.\n- `/models` or `/model` — choose from profiles saved in Settings.\n- `/model \"Profile name\"` — switch this panel's model; `/model default` follows Settings again.\n- `/skills`, `/skill ID`, `/skill clear` — list/select installed skills.\n- `/tools` — toggle project tools for subsequent requests.\n- `/detach` — detach selected code.\n- `/exit` — end the AI session and hide the panel.\n- `/cancel` — stop the current task.\n- `/clear` — start a new conversation.\n\nPaths are relative to the selected APK's Decompiler folder. Omit a target to use selected code, then the open file. Use `--` before additional instructions, for example:\n\n```text\n/analyze sources/com/example/MainActivity.java -- Follow callers and explain preference writes\n/analyze selection -- Check how the key is derived\n/poc file -- Include Frida and ADB steps; save without running\n```\n\nTab completes commands and configured profiles. Up/Down chooses a suggestion; Enter completes it, then Enter runs the command. Commands are local controls; only analysis, PoC and ordinary prompts start AI tasks.";
const COMMANDS: &[(&str, &str)] = &[
    ("/help", "Command reference"),
    ("/exit", "End this AI session and hide the panel"),
    ("/analyze", "Analyze selected code, a file, or the project"),
    ("/scan", "Alias for /analyze"),
    (
        "/scan-vulns",
        "Scan this application and save vulnerability findings",
    ),
    ("/poc", "Prepare or update a PoC"),
    ("/run-poc", "Choose and run a saved PoC step by step"),
    ("/models", "Choose a configured model"),
    ("/model", "Switch configured profile"),
    ("/mode", "Execution permissions: ask, auto or default"),
    ("/skills", "List installed skills"),
    ("/skill", "Select an additional skill"),
    ("/tools", "Toggle project tools"),
    ("/detach", "Detach selected code"),
    ("/cancel", "Stop the current task"),
    ("/clear", "New conversation"),
];
#[derive(Clone)]
pub(super) struct Model {
    pub id: String,
    pub name: String,
    pub label: String,
    pub default: bool,
}
#[derive(Clone)]
pub(super) struct Suggestion {
    pub insert: String,
    pub label: String,
    pub hint: String,
}
#[derive(Debug, PartialEq)]
pub(super) enum Target {
    Current,
    File,
    Selection,
    Project,
    Path(PathBuf),
}
#[derive(Debug, PartialEq)]
pub(super) enum Slash {
    ScanVulnerabilities(String),
    Help,
    Exit,
    Models,
    Model(String),
    Mode(String),
    Skills,
    Skill(String),
    Cancel,
    Clear,
    Tools,
    Detach,
    RunPoc {
        selector: Option<String>,
        instructions: String,
    },
    Task {
        poc: bool,
        target: Target,
        instructions: String,
    },
}
fn prompt_parts(input: &str) -> (&str, &str) {
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if matches!(c, '\'' | '"') {
            if quote == Some(c) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(c);
            }
        }
        if quote.is_none()
            && input[i..].starts_with("--")
            && input[..i].ends_with(char::is_whitespace)
            && input[i + 2..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
        {
            return (input[..i].trim_end(), input[i + 2..].trim_start());
        }
    }
    (input, "")
}
pub(super) fn parse(input: &str) -> Result<Option<Slash>> {
    if !input.starts_with('/') {
        return Ok(None);
    }
    let (invocation, instructions) = prompt_parts(input);
    let words = shell_words::split(invocation).context("Unclosed quote in AI command")?;
    let (head, args) = words.split_first().context("Enter a command; use /help")?;
    ensure!(
        instructions.is_empty()
            || matches!(
                head.as_str(),
                "/analyze" | "/scan" | "/poc" | "/run-poc" | "/scan-vulns"
            ),
        "{head} does not accept additional instructions"
    );
    let local = |command| {
        ensure!(args.is_empty(), "{head} takes no arguments");
        Ok(Some(command))
    };
    match head.as_str() {
        "/scan-vulns" => {
            ensure!(
                args.is_empty(),
                "Use /scan-vulns -- additional instructions"
            );
            Ok(Some(Slash::ScanVulnerabilities(instructions.into())))
        }
        "/help" => local(Slash::Help),
        "/exit" => local(Slash::Exit),
        "/mode" => {
            ensure!(args.len() <= 1, "Use /mode ask|auto|default");
            let mode = args.first().map(String::as_str).unwrap_or("");
            ensure!(
                matches!(mode, "" | "ask" | "auto" | "default"),
                "Use /mode ask|auto|default"
            );
            Ok(Some(Slash::Mode(mode.into())))
        }
        "/models" => local(Slash::Models),
        "/model" if args.is_empty() => local(Slash::Models),
        "/model" => {
            ensure!(args.len() == 1, "Use /model \"Profile name\"");
            Ok(Some(Slash::Model(args[0].clone())))
        }
        "/skills" => local(Slash::Skills),
        "/skill" => {
            ensure!(args.len() == 1, "Use /skill ID or /skill clear");
            Ok(Some(Slash::Skill(args[0].clone())))
        }
        "/cancel" => local(Slash::Cancel),
        "/clear" | "/new" => local(Slash::Clear),
        "/tools" => local(Slash::Tools),
        "/detach" => local(Slash::Detach),
        "/run-poc" => {
            ensure!(
                args.len() <= 1,
                "Use /run-poc [ID|NAME] -- additional instructions"
            );
            ensure!(
                instructions.len() <= 4096,
                "Additional instructions are limited to 4 KiB"
            );
            Ok(Some(Slash::RunPoc {
                selector: args.first().cloned(),
                instructions: instructions.into(),
            }))
        }
        "/analyze" | "/scan" | "/poc" => {
            ensure!(
                args.len() <= 1,
                "Use {head} [file|selection|project|PATH] -- additional instructions; quote paths containing spaces"
            );
            let target = match args.first().map(String::as_str) {
                None => Target::Current,
                Some("file") => Target::File,
                Some("selection") => Target::Selection,
                Some("project") => Target::Project,
                Some(path) => Target::Path(path.into()),
            };
            ensure!(
                instructions.len() <= 4096,
                "Additional instructions are limited to 4 KiB"
            );
            Ok(Some(Slash::Task {
                poc: head == "/poc",
                target,
                instructions: instructions.into(),
            }))
        }
        _ => anyhow::bail!(
            "Unknown AI command {head}; use /help. Commands are not sent to the model."
        ),
    }
}
impl State {
    pub(super) fn suggestions(&self) -> Vec<Suggestion> {
        if self.history_focus || self.pending_question.is_some() || self.command_dismissed {
            return vec![];
        }
        let input = self.input.value.as_str();
        if let Some(query) = input.strip_prefix("/run-poc ") {
            let (invocation, instructions) = prompt_parts(input);
            let query = invocation
                .strip_prefix("/run-poc")
                .unwrap_or(query)
                .trim_start();
            let query = query.trim().trim_matches(['\'', '"']).to_lowercase();
            return self
                .pocs
                .iter()
                .filter(|p| p.name.to_lowercase().contains(&query) || p.id.to_string() == query)
                .map(|p| Suggestion {
                    insert: format!(
                        "/run-poc {}{}",
                        p.id,
                        if instructions.is_empty() {
                            String::new()
                        } else {
                            format!(" -- {instructions}")
                        }
                    ),
                    label: format!("{} · #{}", p.name, p.id),
                    hint: format!(
                        "{} · {} cells",
                        p.package.as_deref().unwrap_or("Project"),
                        p.cells
                    ),
                })
                .collect();
        }
        if let Some(query) = input.strip_prefix("/model ") {
            let query = query.trim_matches(['\'', '"']).to_lowercase();
            return self
                .models
                .iter()
                .filter(|p| {
                    format!("{} {}", p.name, p.label)
                        .to_lowercase()
                        .contains(&query)
                })
                .map(|p| Suggestion {
                    insert: format!("/model {}", shell_words::quote(&p.name)),
                    label: p.name.clone(),
                    hint: format!(
                        "{}{}",
                        p.label,
                        if self.profile.as_deref() == Some(&p.id)
                            || (self.profile.is_none() && p.default)
                        {
                            " · selected"
                        } else {
                            ""
                        }
                    ),
                })
                .collect();
        }
        if !input.starts_with('/') || input.contains(char::is_whitespace) {
            return vec![];
        }
        let mut matches = COMMANDS
            .iter()
            .filter(|(name, _)| name.starts_with(input))
            .collect::<Vec<_>>();
        matches.sort_by_key(|(name, _)| *name != input);
        matches
            .into_iter()
            .map(|(name, hint)| Suggestion {
                insert: (*name).into(),
                label: (*name).into(),
                hint: (*hint).into(),
            })
            .collect()
    }
    pub(super) fn complete(&mut self, index: usize) {
        if let Some(choice) = self.suggestions().get(index) {
            let suffix = if matches!(
                choice.insert.as_str(),
                "/model" | "/skill" | "/analyze" | "/scan" | "/poc" | "/run-poc"
            ) {
                " "
            } else {
                ""
            };
            self.input = Input::new(format!("{}{suffix}", choice.insert));
            self.command_selected = 0;
        }
    }
}
impl App {
    pub(super) fn ai_pocs(&mut self) -> Result<()> {
        self.ai.pocs.clear();
        if let Some(project) = &self.current {
            let package = project
                .apks
                .get(self.content.app)
                .map(|a| a.package.as_str());
            self.ai.pocs = Workspace::with_store(self.store.clone())
                .pocs(project)?
                .notebooks
                .into_iter()
                .filter(|b| {
                    package.is_none() || b.package.is_none() || b.package.as_deref() == package
                })
                .collect();
        }
        Ok(())
    }
    pub(super) fn ai_models(&mut self) -> Result<()> {
        let settings = Workspace::with_store(self.store.clone())
            .ai_settings()
            .load()?;
        self.ai.profile_execution = self
            .ai
            .profile
            .as_deref()
            .or(settings.active.as_deref())
            .and_then(|id| settings.profile(id).ok())
            .map(|p| p.execution)
            .unwrap_or_default();
        self.ai.models = settings
            .profiles
            .iter()
            .map(|p| Model {
                id: p.id.clone(),
                name: p.name.clone(),
                label: format!("{} · {}", p.backend_label(), p.model),
                default: settings.active.as_deref() == Some(&p.id),
            })
            .collect();
        self.ai.model_label = self
            .ai
            .models
            .iter()
            .find(|p| {
                self.ai.profile.as_deref() == Some(&p.id)
                    || (self.ai.profile.is_none() && p.default)
            })
            .map(|p| format!("{} · {}", p.name, p.label))
            .unwrap_or_else(|| "Configure a model in Settings".into());
        Ok(())
    }
    pub(super) fn ai_command_context(
        &self,
        poc: bool,
        target: Target,
        instructions: &str,
    ) -> Result<crate::api::AiTaskContext> {
        let project = self.current.as_ref().context("Open a project first")?;
        let apk = project
            .apks
            .get(self.content.app)
            .context("Select an APK first")?;
        let ws = Workspace::with_store(self.store.clone());
        let app = ws.application(project, Some(&apk.package))?;
        if matches!(target, Target::Selection | Target::Current)
            && let Some(selection) = &self.ai.selection
        {
            ensure!(
                selection.package == apk.package,
                "Attached code belongs to another APK; detach or select it again"
            );
        }
        if target == Target::Project {
            ensure!(!poc, "PoC preparation requires a file or selection");
            return Ok(crate::api::AiTaskContext {
                task: ai::skills::TaskKind::Analyze,
                selection: None,
                source_hash: String::new(),
                prompt: format!(
                    "Analyze the current APK. Inspect its manifest, prioritize application components, search/read relevant source files and save useful source-verified annotations through the project tools. Report scope covered and remaining work. Additional instructions: {instructions}"
                ),
            });
        }
        let viewer_selection = if self.page == 1 {
            self.content.selection()
        } else {
            None
        };
        let selected = matches!(target, Target::Selection)
            || (target == Target::Current
                && (viewer_selection.is_some() || self.ai.selection.is_some()));
        let (file, scope) = if selected {
            if let Some((start, end)) = viewer_selection {
                (
                    self.content
                        .opened
                        .clone()
                        .context("Open a source file first")?,
                    crate::api::AiPocScope::Selection { start, end },
                )
            } else if let Some(selection) = &self.ai.selection {
                if selection.file.starts_with("Dynamic") {
                    return Ok(crate::api::AiTaskContext {
                        task: if poc {
                            ai::skills::TaskKind::WritePoc
                        } else {
                            ai::skills::TaskKind::Analyze
                        },
                        prompt: format!(
                            "{} the attached Frida code. Use project tools for related context. Save results for review without executing code. {instructions}",
                            if poc {
                                "Prepare or update a PoC for"
                            } else {
                                "Analyze"
                            }
                        ),
                        source_hash: selection.source_hash.clone(),
                        selection: Some(selection.clone()),
                    });
                }
                (
                    selection.file.clone(),
                    crate::api::AiPocScope::Selection {
                        start: selection.start,
                        end: selection.end,
                    },
                )
            } else {
                anyhow::bail!("Select code in Decompiler or attach a selection first");
            }
        } else {
            let file = match target {
                Target::Path(path) => path,
                _ => self
                    .content
                    .opened
                    .clone()
                    .context("Open a file or provide its Decompiler-relative path")?,
            };
            (file, crate::api::AiPocScope::File)
        };
        let context = if poc {
            ws.ai_poc_context(&app, &file, scope, None, instructions)?
        } else {
            ws.ai_analysis_context(&app, &file, scope, instructions)?
        };
        let source = ws.source(&app, &file)?;
        if self.content.opened.as_ref() == Some(&source.path) {
            ensure!(
                context.source_hash == crate::annotations::source_hash(&self.content.code),
                "Source changed on disk; reopen it before analysis"
            );
        }
        if selected
            && let Some(attached) = &self.ai.selection
            && attached.file == file
        {
            ensure!(
                attached.source_hash == context.source_hash,
                "Attached source changed; attach it again"
            );
        }
        Ok(context)
    }
    pub(super) fn ai_slash(&mut self, command: Slash) -> Result<()> {
        match command {
            Slash::ScanVulnerabilities(instructions) => {
                self.ai_scan_vulnerabilities(&instructions)?
            }
            Slash::Mode(mode) => {
                ensure!(
                    self.ai.run.is_none(),
                    "Finish or cancel the running task before changing execution mode"
                );
                if !mode.is_empty() {
                    self.ai.execution = if mode == "default" {
                        None
                    } else {
                        Some(mode.parse()?)
                    };
                }
                self.ai.status = format!(
                    "Execution: {}",
                    self.ai.execution_mode(&self.settings.settings).label()
                );
                self.ai.transcript.push_str(&format!("\n\n{} · {}\n",self.ai.status,if self.ai.execution_mode(&self.settings.settings)==ai::ExecutionMode::Auto {"Enabled F1 execution actions and PoC repairs are auto-approved. Missing inputs still require answers."}else{"Review and approve each exact request or script before it runs."}));
                self.ai.input = Input::default();
                self.ai.follow = true;
            }
            Slash::Exit => {
                self.ai.reset();
                self.ai.execution = None;
                self.ai.input = Input::default();
                self.ai.visible = false;
                self.ai.focused = false;
                self.ai.history_focus = false;
            }
            Slash::Help => {
                self.ai.transcript.push_str(&format!("\n\n{HELP}\n"));
                self.ai.input = Input::default();
                self.ai.follow = true;
                self.ai.status = "AI command reference".into();
            }
            Slash::Cancel => {
                self.ai.stop();
                self.ai.input = Input::default();
            }
            Slash::Clear => {
                self.ai.reset();
                self.ai.input = Input::default();
            }
            Slash::Models => {
                self.ai_models()?;
                self.ai.input = Input::new("/model ".into());
                self.ai.command_selected = 0;
                self.ai.command_dismissed = false;
                self.ai.status = if self.ai.models.is_empty() {
                    "Add an AI profile in Settings first"
                } else {
                    "Choose a configured profile · tab/enter complete, enter switch"
                }
                .into();
            }
            Slash::Model(name) => {
                ensure!(
                    self.ai.run.is_none(),
                    "Stop the current task before switching models"
                );
                self.ai_models()?;
                self.ai.profile = if name == "default" {
                    None
                } else {
                    Some(
                        self.ai
                            .models
                            .iter()
                            .find(|p| p.name == name || p.id == name)
                            .context("Configured profile not found; use /models")?
                            .id
                            .clone(),
                    )
                };
                self.ai_models()?;
                self.ai.status = format!("Selected {}", self.ai.model_label);
                self.ai.input = Input::default();
            }
            Slash::RunPoc {
                selector,
                instructions,
            } => {
                ensure!(
                    self.ai.run.is_none(),
                    "Wait for or cancel the current AI task"
                );
                self.save_poc()?;
                self.ai_pocs()?;
                ensure!(
                    !self.ai.pocs.is_empty(),
                    "No saved PoCs are available for the selected APK"
                );
                if let Some(selector) = selector {
                    ensure!(
                        self.ai.tools,
                        "Enable project tools with /tools before running a PoC"
                    );
                    let project = self.current.as_ref().context("Open a project first")?;
                    let package = project
                        .apks
                        .get(self.content.app)
                        .map(|a| a.package.as_str());
                    let context = Workspace::with_store(self.store.clone()).ai_poc_run_context(
                        project,
                        package,
                        Some(&selector),
                        &instructions,
                    )?;
                    let display = self.ai.input.value.clone();
                    self.ai_start(context.prompt, context.task, None, Some(display))?;
                } else {
                    self.ai.input = Input::new(format!(
                        "/run-poc {}",
                        if instructions.is_empty() {
                            String::new()
                        } else {
                            format!("-- {instructions}")
                        }
                    ));
                    self.ai.command_selected = 0;
                    self.ai.command_dismissed = false;
                    self.ai.status =
                        "Choose a saved PoC · additional instructions are preserved".into();
                }
            }
            Slash::Task {
                poc,
                target,
                instructions,
            } => {
                ensure!(
                    self.ai.run.is_none(),
                    "Wait for or cancel the current AI task"
                );
                let context = self.ai_command_context(poc, target, &instructions)?;
                if poc {
                    self.save_poc()?;
                }
                let display = self.ai.input.value.clone();
                self.ai_start(
                    context.prompt,
                    context.task,
                    context.selection,
                    Some(display),
                )?;
            }
            Slash::Tools | Slash::Detach => {
                ensure!(
                    self.ai.run.is_none(),
                    "Wait for or cancel the current AI task"
                );
                self.ai_action(if command == Slash::Tools {
                    Command::ToggleTools
                } else {
                    Command::ClearSelection
                });
                self.ai.input = Input::default();
            }
            Slash::Skills => {
                let catalog = ai::skill_catalog(&ai::Store::for_workspace(&self.store))?;
                let lines = catalog
                    .list()
                    .into_iter()
                    .map(|e| {
                        format!(
                            "- **{}** · {}{}",
                            e.skill.id,
                            if e.enabled { "enabled" } else { "disabled" },
                            if self.ai.skills.contains(&e.skill.id) {
                                " · selected"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect::<Vec<_>>();
                self.ai.transcript.push_str(&format!("\n\n## Skills\n\n{}\n\nSelect with `/skill ID`; `/skill clear` clears additional skills.\n", lines.join("\n")));
                self.ai.input = Input::default();
                self.ai.follow = true;
                self.ai.status = "Skill catalog loaded · manage skills in Settings".into();
            }
            Slash::Skill(id) => {
                ensure!(
                    self.ai.run.is_none(),
                    "Wait for or cancel the current AI task"
                );
                if id == "clear" {
                    self.ai.skills.clear();
                } else {
                    let catalog = ai::skill_catalog(&ai::Store::for_workspace(&self.store))?;
                    ensure!(
                        catalog.show(&id)?.enabled,
                        "This skill is disabled; enable it in Settings first"
                    );
                    if !self.ai.skills.contains(&id) {
                        self.ai.skills.push(id);
                    }
                }
                self.ai.input = Input::default();
                self.ai.status = format!("Additional skills: {}", self.ai.skills.join(", "));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        (temp, App::new(store))
    }
    #[test]
    fn commands_preserve_prose_and_quoted_paths_and_reject_unknown_commands() {
        assert_eq!(parse("Explain /api/test").unwrap(), None);
        assert_eq!(
            parse(
                "/scan 'sources/My -- File.java' -- Explain method's \"key\"\nThen trace callers."
            )
            .unwrap(),
            Some(Slash::Task {
                poc: false,
                target: Target::Path("sources/My -- File.java".into()),
                instructions: "Explain method's \"key\"\nThen trace callers.".into()
            })
        );
        assert_eq!(
            parse("/model 'Local AI'").unwrap(),
            Some(Slash::Model("Local AI".into()))
        );
        assert!(parse("/unknown analyze everything").is_err());
        assert!(parse("/analyze 'broken").is_err());
        assert!(parse("/help unexpected").is_err());
        assert!(parse("/scan file -- ").is_ok());
        assert!(parse(&format!("/scan -- {}", "x".repeat(4097))).is_err());
    }
    #[test]
    fn configured_models_can_be_chosen_without_credentials_or_changing_settings() {
        let (_temp, mut app) = app();
        let store = ai::Store::for_workspace(&app.store);
        let mut settings = store.load().unwrap();
        for name in ["Local AI", "Other AI"] {
            settings
                .upsert(ai::Profile::new(
                    name.into(),
                    ai::Provider::Ollama,
                    format!("model-{}", name.replace(' ', "-")),
                ))
                .unwrap();
        }
        let settings = store.save(&settings).unwrap();
        app.ai_slash(Slash::Models).unwrap();
        assert_eq!(app.ai.suggestions().len(), 2);
        app.ai.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.ai.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert!(app.ai.input.value.contains("Other AI"));
        app.ai_send().unwrap();
        assert_eq!(app.ai.profile, Some(settings.profiles[1].id.clone()));
        assert!(app.ai.model_label.contains("Other AI"));
        assert_eq!(store.load().unwrap().active, settings.active);
        assert!(app.ai.run.is_none());
        app.ai_slash(Slash::Model("missing".into())).unwrap_err();
        assert_eq!(app.ai.profile, Some(settings.profiles[1].id.clone()));
        app.ai_slash(Slash::Model("default".into())).unwrap();
        assert!(app.ai.profile.is_none());
        assert!(app.ai.model_label.contains("Local AI"));
        app.ai_slash(Slash::Help).unwrap();
        assert!(app.ai.transcript.contains("/analyze"));
        app.ai.input = Input::new("/does-not-exist".into());
        assert!(app.ai_send().is_err());
        assert!(app.ai.run.is_none());
    }
    #[test]
    fn analysis_commands_use_shared_source_context_and_preserve_the_viewer() {
        let (_temp, mut app) = app();
        let mut project = app
            .store
            .create("Context", &app.store.default_root, &[])
            .unwrap();
        let root = project.path.join("Android/com.fixture/Decompiler");
        std::fs::create_dir_all(root.join("sources")).unwrap();
        let file = root.join("sources/Main.java");
        std::fs::write(&file, "class Main {\n void method() {}\n}\n").unwrap();
        project.apks.push(crate::store::Apk {
            name: "app.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        app.current = Some(project);
        app.content.root = root;
        app.content.preview(file.clone()).unwrap();
        app.page = 1;
        app.content.cursor = crate::annotations::Position {
            line: 1,
            column: 17,
        };
        app.content.anchor = Some(crate::annotations::Position { line: 1, column: 1 });
        let cursor = app.content.cursor;
        let selected = app
            .ai_command_context(false, Target::Selection, "Follow callers")
            .unwrap();
        assert_eq!(selected.task, ai::skills::TaskKind::Analyze);
        assert!(selected.prompt.contains("Follow callers"));
        assert!(selected.selection.unwrap().code.contains("method"));
        let file_context = app
            .ai_command_context(
                false,
                Target::Path("sources/Main.java".into()),
                "Inspect all functions",
            )
            .unwrap();
        assert!(file_context.selection.unwrap().code.contains("class Main"));
        assert_eq!(app.content.cursor, cursor);
        assert!(app.content.anchor.is_some());
        assert!(
            app.ai_command_context(false, Target::Path("../../outside".into()), "")
                .is_err()
        );
        assert!(
            app.ai_command_context(true, Target::File, "Include Frida")
                .unwrap()
                .prompt
                .contains("Include Frida")
        );
        assert!(
            app.ai_command_context(false, Target::Project, "Trace API calls")
                .unwrap()
                .selection
                .is_none()
        );
        assert!(app.ai_command_context(true, Target::Project, "").is_err());
        std::fs::write(file, "class Changed {}\n").unwrap();
        assert!(
            app.ai_command_context(false, Target::File, "")
                .unwrap_err()
                .to_string()
                .contains("changed on disk")
        );
    }
    #[test]
    fn slash_completion_does_not_leak_into_answers_and_uses_exact_commands_first() {
        let mut state = State {
            input: Input::new("/model".into()),
            ..Default::default()
        };
        assert_eq!(state.suggestions()[0].insert, "/model");
        state.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(state.input.value, "/model ");
        state.input = Input::new("/".into());
        state.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(state.suggestions().is_empty());
        state.paste("h");
        assert_eq!(state.suggestions()[0].insert, "/help");
        state.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(state.input.value, "/help");
        state.pending_question = Some(ai::Question {
            id: 1,
            kind: ai::QuestionKind::Question,
            prompt: "Question".into(),
            options: vec![],
            details: String::new(),
        });
        state.input = Input::new("/models".into());
        assert!(state.suggestions().is_empty());
        state
            .questions
            .open(state.pending_question.as_ref().unwrap());
        assert!(matches!(
            state.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(Command::QuestionText(1))
        ));
    }
}

#[cfg(test)]
mod poc_run_tests {
    use super::*;
    #[test]
    fn exit_also_cancels_pending_questions_and_run_picker_preserves_the_goal() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        let project = app
            .store
            .create("Run", &app.store.default_root, &[])
            .unwrap();
        let ws = Workspace::with_store(app.store.clone());
        ws.create_poc(&project, "PoC4", None).unwrap();
        app.current = Some(project);
        app.ai.input = Input::new("/run-poc -- find the flag's value".into());
        app.ai_send().unwrap();
        let suggestions = app.ai.suggestions();
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].label, "PoC4 · #1");
        app.ai.complete(0);
        assert_eq!(
            parse(&app.ai.input.value).unwrap(),
            Some(Slash::RunPoc {
                selector: Some("1".into()),
                instructions: "find the flag's value".into()
            })
        );
        assert!(
            app.ai.run.is_none(),
            "Choosing a notebook must not execute it"
        );
        app.ai.visible = true;
        app.ai.focused = true;
        app.ai.transcript = "Previous conversation".into();
        app.ai.pending_question = Some(ai::Question {
            id: 1,
            kind: ai::QuestionKind::Approval,
            prompt: "Run?".into(),
            options: vec![],
            details: String::new(),
        });
        app.ai.input = Input::new("/exit".into());
        app.ai_send().unwrap();
        assert!(!app.ai.visible && !app.ai.focused);
        assert!(
            app.ai.transcript.is_empty()
                && app.ai.conversation.exchanges.is_empty()
                && app.ai.pending_question.is_none()
        );
        assert!(parse("/exit unexpected").is_err());
    }
}
