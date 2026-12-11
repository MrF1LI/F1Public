use super::*;
use f1tool::ai::{self, Conversation, Event};
fn request(
    cli: &Invocation,
    ws: &Workspace,
    prompt: &str,
    options: &AiRunOptions,
    selection: Option<ai::Selection>,
    conversation: Conversation,
    task: ai::skills::TaskKind,
) -> Result<ai::Request> {
    Ok(ai::Request {
        task,
        skills: options.skills.clone(),
        device: ws.device_selection(cli.device.as_deref())?,
        project: project(cli, ws)?,
        package: cli.package.clone(),
        profile: options.profile.clone(),
        execution: options.execution_mode,
        prompt: prompt.into(),
        selection,
        conversation,
        tools: !options.no_tools,
    })
}
pub(super) fn ask(
    cli: &Invocation,
    ws: &Workspace,
    prompt: &str,
    options: &AiRunOptions,
    selection: Option<ai::Selection>,
    task: ai::skills::TaskKind,
) -> Result<ai::Outcome> {
    let request = request(
        cli,
        ws,
        prompt,
        options,
        selection,
        Conversation::default(),
        task,
    )?;
    drive(cli, ws.ai_run(request)?)
}
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn reply(cli: &Invocation, run: &ai::Run, question: &ai::Question) -> Result<()> {
    // Never consume a pipe, shell command stream or JSON protocol as an approval.
    if cli.json || cli.copy || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        if !cli.json && !cli.quiet {
            eprintln!("AI question declined: an interactive terminal is required");
        }
        return run.respond(question.id, ai::Response::Decline);
    }
    eprintln!("\n{}", clean(&question.prompt));
    if !question.details.is_empty() {
        eprintln!("{}", clean(&question.details));
    }
    for (index, option) in question.options.iter().enumerate() {
        eprintln!("  {}. {}", index + 1, clean(option));
    }
    let mut editor = rustyline::DefaultEditor::new()?;
    loop {
        let prompt = if question.kind == ai::QuestionKind::Approval {
            "Approve this action? [yes/no] "
        } else {
            "Answer (number, text, /decline): "
        };
        let answer = match editor.readline(prompt) {
            Ok(answer) => answer,
            Err(rustyline::error::ReadlineError::Eof) => {
                return run.respond(question.id, ai::Response::Decline);
            }
            Err(rustyline::error::ReadlineError::Interrupted) => {
                run.cancel();
                anyhow::bail!("AI task cancelled");
            }
            Err(error) => return Err(error.into()),
        };
        let text = answer.trim();
        let response = if question.kind == ai::QuestionKind::Approval {
            match text.to_ascii_lowercase().as_str() {
                "yes" => ai::Response::Approve,
                "no" | "" => ai::Response::Decline,
                _ => {
                    eprintln!("Type yes or no.");
                    continue;
                }
            }
        } else if text == "/decline" {
            ai::Response::Decline
        } else {
            if text.is_empty() {
                continue;
            }
            let selected = text
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| question.options.get(i));
            ai::Response::Answer {
                value: selected.cloned().unwrap_or_else(|| text.into()),
            }
        };
        match run.respond(question.id, response) {
            Ok(()) => return Ok(()),
            Err(error) => {
                eprintln!("{error}");
                if text.len() <= 16384 {
                    return Err(error);
                }
            }
        }
    }
}
pub(super) fn drive(cli: &Invocation, mut run: ai::Run) -> Result<ai::Outcome> {
    loop {
        let (events, result) = run.poll();
        for event in events {
            if let Event::Question { question } = &event {
                if cli.json {
                    output::event(&event)?;
                }
                reply(cli, &run, question)?;
                continue;
            }
            if cli.copy {
                continue;
            }
            if cli.json {
                output::event(&event)?;
                continue;
            }
            match event {
                Event::Progress { task } if !cli.quiet => {
                    eprintln!("  {} {}", task.status.symbol(), clean(&task.title))
                }
                Event::Plan { steps } if !cli.quiet => {
                    eprintln!("AI tasks:");
                    for step in steps {
                        eprintln!("  {} {}", step.status.symbol(), clean(&step.title));
                    }
                }
                Event::Text { delta } => {
                    print!("{}", clean(&delta));
                    io::stdout().flush()?;
                }
                Event::Started { profile, model, .. } if !cli.quiet => {
                    eprintln!("{} · {}", clean(&profile), clean(&model))
                }
                Event::AnnotationSaved { file, id, .. } if !cli.quiet => {
                    eprintln!(
                        "  Saved annotation {id}: {}",
                        clean(&file.display().to_string())
                    )
                }
                Event::PocChanged { notebook_id } if !cli.quiet => {
                    eprintln!("Saved PoC {notebook_id}")
                }
                Event::PocOutput {
                    notebook_id,
                    cell_id,
                    event,
                } if !cli.quiet => eprintln!(
                    "PoC {notebook_id} · cell {cell_id}: {}",
                    clean(&event.message)
                ),
                Event::DynamicSaved {
                    package,
                    tab_id,
                    script,
                } if !cli.quiet => eprintln!(
                    "  Saved Dynamic script: {} · tab {tab_id} · {}",
                    clean(&package),
                    clean(&script)
                ),
                Event::DynamicOutput { event, .. } if !cli.quiet => eprintln!(
                    "  Frida · {} · {}",
                    clean(&event.kind),
                    clean(&event.message)
                ),
                Event::Status { message } if !cli.quiet => eprintln!("{}", clean(&message)),
                _ => (),
            }
        }
        if let Some(result) = result {
            match result {
                Ok(outcome) => {
                    if cli.copy {
                        output::text(cli, &outcome.answer)?;
                    } else if !cli.json {
                        println!();
                    }
                    if !cli.quiet
                        && let Some(path) = &outcome.history
                    {
                        eprintln!("Conversation saved: {}", path.display());
                    }
                    return Ok(outcome);
                }
                Err(error) => {
                    if !cli.json && !cli.copy {
                        println!();
                    }
                    if cli.json && !cli.copy {
                        output::event(&json!({"type":"error","message":error}))?;
                    }
                    return Err(anyhow::Error::msg(error));
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}
pub(super) fn chat(cli: &Invocation, ws: &Workspace, options: &AiRunOptions) -> Result<()> {
    ensure!(
        !cli.json && !cli.copy,
        "Use ai ask or ai analyze for --json/--copy output"
    );
    let project = project(cli, ws)?;
    let mut conversation = Conversation::default();
    let interactive = io::stdin().is_terminal();
    if interactive && !cli.quiet {
        eprintln!(
            "AI · {}. /exit leaves, /clear resets context; Ctrl+C cancels a task.",
            project.name
        );
    }
    loop {
        crate::command::run::reset(&ws.cancel);
        let prompt = if interactive {
            // Release Rustyline's signal ownership before running a model request.
            let mut editor = rustyline::DefaultEditor::new()?;
            match editor.readline("ai> ") {
                Ok(line) => line,
                Err(rustyline::error::ReadlineError::Interrupted) => continue,
                Err(rustyline::error::ReadlineError::Eof) => break,
                Err(e) => return Err(e.into()),
            }
        } else {
            let mut line = String::new();
            if io::stdin().read_line(&mut line)? == 0 {
                break;
            }
            line.trim_end().into()
        };
        match prompt.trim() {
            "/exit" | "/quit" => break,
            "/clear" => {
                conversation = Conversation::default();
                continue;
            }
            "" => continue,
            _ => (),
        }
        let mut req = request(
            cli,
            ws,
            &prompt,
            options,
            None,
            conversation.clone(),
            ai::skills::TaskKind::Chat,
        )?;
        req.project = project.clone();
        match drive(cli, ws.ai_run(req)?) {
            Ok(outcome) => conversation = outcome.conversation,
            Err(e) => {
                eprintln!("{e}");
                if !interactive {
                    return Err(e);
                }
            }
        }
    }
    crate::command::run::reset(&ws.cancel);
    Ok(())
}
