use super::*;
use f1tool::ai::{Credential, Profile, Secret};
use zeroize::Zeroizing;
pub(crate) fn ai_command(cli: &Invocation, ws: &Workspace, command: &AiCommand) -> Result<()> {
    match command {
        AiCommand::Scan {
            prompt,
            dry_run,
            options,
        } => return super::vulnerabilities::scan(cli, ws, prompt, *dry_run, options),
        AiCommand::Skill(command) => return super::ai_skills::skill_command(cli, ws, command),
        AiCommand::Deobfuscate(command) => {
            let app = app(cli, ws)?;
            match command {
                DeobfuscateCommand::Plan(options) => {
                    output::value(cli, &ws.plan_deobfuscation(&app, &options.options())?)?
                }
                DeobfuscateCommand::Status => output::value(cli, &ws.deobfuscation_status(&app)?)?,
                DeobfuscateCommand::Stop => output::text(cli, &ws.stop_deobfuscation(&app)?)?,
                DeobfuscateCommand::Run(options) => {
                    let mut run = ws.start_deobfuscation(&app, options.options())?;
                    loop {
                        let (events, result) = run.poll();
                        for event in events {
                            if cli.json {
                                output::event(&event)?;
                            } else if !cli.quiet
                                && let f1tool::deobfuscation::Event::Progress {
                                    message,
                                    completed,
                                    total,
                                    renamed,
                                } = event
                            {
                                output::progress(
                                    cli,
                                    &format!("[{completed}/{total} · {renamed} renamed] {message}"),
                                );
                            }
                        }
                        if let Some(result) = result {
                            let state = result.map_err(anyhow::Error::msg)?;
                            if cli.json {
                                output::event(
                                    &json!({"type":"deobfuscation_result","state":state}),
                                )?;
                            } else {
                                output::value(cli, &state)?;
                            }
                            ensure!(
                                state.status != f1tool::deobfuscation::Status::Failed,
                                "De-obfuscation finished with errors; inspect ai deobfuscate status"
                            );
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(40));
                    }
                }
            }
            return Ok(());
        }
        AiCommand::Ask { prompt, options } => {
            super::ai_analysis::ask(
                cli,
                ws,
                prompt,
                options,
                None,
                f1tool::ai::skills::TaskKind::Chat,
            )?;
            return Ok(());
        }
        AiCommand::RunPoc {
            notebook,
            prompt,
            dry_run,
            options,
        } => {
            ensure!(!options.no_tools, "PoC execution requires project tools");
            let project = project(cli, ws)?;
            let context = ws.ai_poc_run_context(
                &project,
                cli.package.as_deref(),
                notebook.as_deref(),
                prompt,
            )?;
            if *dry_run {
                output::value(cli, &context)?;
                return Ok(());
            }
            let mut request =
                f1tool::ai::Request::from_context(project, cli.package.clone(), context);
            request.device = ws.device_selection(cli.device.as_deref())?;
            request.profile = options.profile.clone();
            request.skills = options.skills.clone();
            super::ai_analysis::drive(cli, ws.ai_run(request)?)?;
            return Ok(());
        }
        AiCommand::Analyze {
            file,
            prompt,
            range,
            options,
        } => {
            let app = app(cli, ws)?;
            let source = ws.source(&app, file)?;
            let end = range.end_line.unwrap_or(source.code.len());
            ensure!(
                range.start_line > 0 && end >= range.start_line && end <= source.code.len(),
                "Invalid AI source line range"
            );
            let context = ws.ai_analysis_context(
                &app,
                file,
                f1tool::api::AiPocScope::Selection {
                    start: Position {
                        line: range.start_line - 1,
                        column: range.start_column.saturating_sub(1),
                    },
                    end: Position {
                        line: end - 1,
                        column: range
                            .end_column
                            .map(|c| c.saturating_sub(1))
                            .unwrap_or_else(|| source.code[end - 1].chars().count()),
                    },
                },
                prompt,
            )?;
            let mut request =
                f1tool::ai::Request::from_context(app.project, Some(app.apk.package), context);
            request.device = ws.device_selection(cli.device.as_deref())?;
            request.profile = options.profile.clone();
            request.skills = options.skills.clone();
            request.tools = !options.no_tools;
            super::ai_analysis::drive(cli, ws.ai_run(request)?)?;
            return Ok(());
        }
        AiCommand::Poc {
            file,
            annotation,
            notebook,
            prompt,
            dry_run,
            range,
            options,
        } => {
            ensure!(!options.no_tools, "PoC creation requires project tools");
            let app = app(cli, ws)?;
            let ranged = range.start_line != 1
                || range.end_line.is_some()
                || range.start_column != 1
                || range.end_column.is_some();
            ensure!(
                annotation.is_none() || !ranged,
                "Choose either --annotation or a source range"
            );
            let scope = if let Some(id) = annotation {
                f1tool::api::AiPocScope::Annotation(*id)
            } else if ranged {
                let source = ws.source(&app, file)?;
                let end = range.end_line.unwrap_or(source.code.len());
                ensure!(
                    range.start_line > 0 && end >= range.start_line && end <= source.code.len(),
                    "Invalid source line range"
                );
                f1tool::api::AiPocScope::Selection {
                    start: Position {
                        line: range.start_line - 1,
                        column: range.start_column.saturating_sub(1),
                    },
                    end: Position {
                        line: end - 1,
                        column: range
                            .end_column
                            .map(|c| c.saturating_sub(1))
                            .unwrap_or_else(|| source.code[end - 1].chars().count()),
                    },
                }
            } else {
                f1tool::api::AiPocScope::File
            };
            let target = notebook
                .as_deref()
                .map(|name| super::poc::selected(cli, ws, Some(name)).map(|(_, b)| b.notebook.id))
                .transpose()?;
            let context = ws.ai_poc_context(&app, file, scope, target, prompt)?;
            if *dry_run {
                output::value(cli, &context)?;
            } else {
                super::ai_analysis::drive(
                    cli,
                    ws.ai_run(f1tool::ai::Request {
                        task: context.task,
                        skills: options.skills.clone(),
                        project: app.project,
                        package: Some(app.apk.package),
                        device: ws.device_selection(cli.device.as_deref())?,
                        profile: options.profile.clone(),
                        execution: options.execution_mode,
                        prompt: context.prompt,
                        selection: context.selection,
                        conversation: Default::default(),
                        tools: true,
                    })?,
                )?;
            }
            return Ok(());
        }
        AiCommand::Chat { options } => return super::ai_analysis::chat(cli, ws, options),
        _ => (),
    }
    let store = ws.ai_settings();
    let mut settings = store.load()?;
    match command {

        AiCommand::Scan {..} | AiCommand::RunPoc { .. } | AiCommand::Skill(_) | AiCommand::Ask { .. } | AiCommand::Analyze { .. } | AiCommand::Poc { .. } | AiCommand::Chat { .. } | AiCommand::Deobfuscate(_) => unreachable!(),
        AiCommand::Status => {
            let backends: Vec<_> = [f1tool::ai::BackendKind::ModelApi, f1tool::ai::BackendKind::Opencode]
                .into_iter().filter(|backend|backend.available()).collect();
            return output::value(cli, &json!({
                "path":store.path,
                "active":settings.active.as_ref().and_then(|id|settings.profile(id).ok()).map(|p|&p.name),
                "profiles":settings.profiles.len(),"analysis_available":!backends.is_empty(),"backends":backends
            }));
        }
        AiCommand::Profile(command) => match command {
            AiProfileCommand::List => return output::value(cli, &settings.profiles.iter().map(|p| json!({"name":p.name,"backend":p.backend,"provider":p.provider,"model":p.model,"active":settings.active.as_deref()==Some(&p.id),"credential":p.credential})).collect::<Vec<_>>()),
            AiProfileCommand::Show { name } => return output::value(cli, settings.profile(name)?),
            AiProfileCommand::Add { name, provider, model, options } => {
                ensure!(!settings.profiles.iter().any(|p| &p.name == name), "An AI profile with this name already exists");
                let mut profile = Profile::new(name.clone(), *provider, model.clone());
                apply(&mut profile, options)?; settings.upsert(profile)?;
            }
            AiProfileCommand::Set { name, new_name, provider, model, options } => {
                let mut profile = settings.profile(name)?.clone();
                if let Some(new_name) = new_name { profile.name = new_name.clone(); }
                if let Some(provider) = provider && *provider != profile.provider { ensure!(model.is_some(), "Changing the provider also requires --model"); profile.provider = *provider; profile.endpoint = provider.endpoint().into(); profile.credential = provider.credential(); }
                if let Some(model) = model { profile.model = model.clone(); }
                apply(&mut profile, options)?; settings.upsert(profile)?;
            }
            AiProfileCommand::Use { name } => settings.active = Some(settings.profile(name)?.id.clone()),
            AiProfileCommand::Remove { name } => { store.remove_profile(&settings, name)?; return notice(cli, "AI profile removed"); }
        },
        AiCommand::Credential(command) => {
            let name = match command { AiCredentialCommand::Set { name, .. } | AiCredentialCommand::Clear { name } | AiCredentialCommand::Status { name } => name };
            let profile = settings.profile(name)?;
            match command {

                AiCredentialCommand::Status { .. } => return output::value(cli, &json!({"profile":profile.name,"status":store.credential_status(profile)?})),
                AiCredentialCommand::Clear { .. } => { store.clear_key(profile)?; return notice(cli, "API key removed from the OS credential store"); }
                AiCredentialCommand::Set { stdin, .. } => {
                    ensure!(profile.credential == Credential::Keychain, "Select keychain authentication first: f1 ai profile set NAME --auth keychain");
                    let value = if *stdin {
                        use std::io::Read;
                        ensure!(!io::stdin().is_terminal(), "Pipe the key on stdin, or omit --stdin for a hidden prompt");
                        let mut bytes = Zeroizing::new(Vec::new());
                        io::stdin().take(16386).read_to_end(&mut bytes)?;
                        ensure!(bytes.len() <= 16385, "API key is too long");
                        let text = std::str::from_utf8(&bytes).context("API key must be UTF-8")?;
                        text.trim_end_matches(['\r','\n']).to_owned()
                    } else {
                        ensure!(io::stdin().is_terminal(), "Use --stdin when piping an API key");
                        rpassword::prompt_password("API key (hidden): ")?
                    };
                    store.set_key(profile, &Secret::new(value)?)?;
                    return notice(cli, "API key saved in the OS credential store");
                }
            }
        }
    }
    store.save(&settings)?;
    notice(cli, "AI settings saved")
}
fn apply(profile: &mut Profile, options: &AiProfileOptions) -> Result<()> {
    if let Some(backend) = options.backend
        && backend != profile.backend
    {
        profile.backend = backend;
        profile.credential = if backend == f1tool::ai::BackendKind::Opencode {
            Credential::None
        } else {
            profile.provider.credential()
        };
    }
    if let Some(executable) = &options.executable {
        profile.executable = executable.clone();
    }
    ensure!(
        profile.backend != f1tool::ai::BackendKind::Opencode
            || (options.endpoint.is_none() && options.env_var.is_none()),
        "OpenCode manages its own endpoints and credentials; configure it with opencode /connect"
    );
    if let Some(endpoint) = &options.endpoint {
        profile.endpoint = endpoint.clone();
    }
    if let Some(auth) = &options.auth {
        profile.credential = match auth.as_str() {
            "none" => Credential::None,
            "keychain" => Credential::Keychain,
            _ => options
                .env_var
                .clone()
                .map(|variable| Credential::Environment { variable })
                .unwrap_or_else(|| match profile.provider.credential() {
                    Credential::None => Credential::Environment {
                        variable: "F1_AI_API_KEY".into(),
                    },
                    c => c,
                }),
        };
    }
    if let Some(variable) = &options.env_var {
        ensure!(
            options.auth.as_deref().is_none_or(|a| a == "environment"),
            "--env-var requires environment authentication"
        );
        profile.credential = Credential::Environment {
            variable: variable.clone(),
        };
    }
    if let Some(v) = options.context_tokens {
        profile.context_tokens = v;
    }
    if let Some(v) = options.output_tokens {
        profile.output_tokens = v;
    }
    if let Some(v) = options.max_tool_calls {
        profile.max_tool_calls = v;
    }
    if let Some(v) = options.timeout_seconds {
        profile.timeout_seconds = v;
    }
    if let Some(v) = options.execution_mode {
        profile.execution = v;
    }
    if let Some(v) = options.access {
        profile.access = v;
    }
    if let Some(v) = options.save_history {
        profile.save_history = v;
    }
    profile.validate()
}
