use super::*;
pub(crate) fn vulnerability_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &VulnerabilityCommand,
) -> Result<()> {
    let app = app(cli, ws)?;
    match command {
        VulnerabilityCommand::List => {
            let inventory = ws.vulnerabilities(&app)?;
            output::value(cli, &inventory.sorted().into_iter().map(|f|json!({"id":f.id,"severity":f.data.severity,"cvss_score":f.data.cvss_score,"name":f.data.name})).collect::<Vec<_>>())?
        }
        VulnerabilityCommand::Show { id } => {
            let inventory = ws.vulnerabilities(&app)?;
            let finding = inventory
                .findings
                .iter()
                .find(|f| f.id == *id)
                .context("Finding not found")?;
            output::value(
                cli,
                &json!({"finding":finding,"revision":finding.revision()}),
            )?
        }
        VulnerabilityCommand::Report => output::value(cli, &ws.vulnerability_report(&app)?)?,
        VulnerabilityCommand::Remove {
            id,
            expected_revision,
        } => {
            ws.remove_vulnerability(&app, *id, expected_revision)?;
            output::text(cli, "Finding removed")?
        }
        VulnerabilityCommand::Scan {
            prompt,
            dry_run,
            options,
        } => scan(cli, ws, prompt, *dry_run, options)?,
        VulnerabilityCommand::Add {
            file,
            data,
            quote_file,
        }
        | VulnerabilityCommand::Edit {
            file,
            data,
            quote_file,
            ..
        } => {
            ensure!(
                std::fs::metadata(data)?.len() <= 32 * 1024
                    && std::fs::metadata(quote_file)?.len() <= 16 * 1024,
                "Finding input exceeds limits"
            );
            let input = serde_json::from_slice(&std::fs::read(data)?)?;
            let quote = std::fs::read_to_string(quote_file)?;
            let source = ws.source(&app, file)?;
            let update = if let VulnerabilityCommand::Edit {
                id,
                expected_revision,
                ..
            } = command
            {
                Some((*id, expected_revision.as_str()))
            } else {
                None
            };
            output::value(
                cli,
                &ws.save_vulnerability(
                    &app,
                    input,
                    f1tool::api::SourceQuote::new(file, &source.source_hash(), &quote),
                    "user",
                    update,
                )?,
            )?;
        }
    }
    Ok(())
}
pub(super) fn scan(
    cli: &Invocation,
    ws: &Workspace,
    prompt: &str,
    dry_run: bool,
    options: &AiRunOptions,
) -> Result<()> {
    ensure!(
        !options.no_tools,
        "Vulnerability scanning requires project tools"
    );
    ensure!(prompt.len() <= 4096, "Additional instructions exceed 4 KiB");
    let app = app(cli, ws)?;
    let mut context = ws.ai_vulnerability_context(&app)?;
    if !prompt.is_empty() {
        context.prompt.push_str("\nAdditional instructions: ");
        context.prompt.push_str(prompt);
    }
    if dry_run {
        return output::value(cli, &context);
    }
    let mut request =
        f1tool::ai::Request::from_context(app.project.clone(), Some(app.apk.package), context);
    request.profile = options.profile.clone();
    request.skills = options.skills.clone();
    request.device = ws.device_selection(cli.device.as_deref())?;
    request.execution = options.execution_mode;
    super::ai_analysis::drive(cli, ws.ai_run(request)?)?;
    Ok(())
}
