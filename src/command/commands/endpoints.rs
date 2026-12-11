use super::*;
pub(crate) fn endpoint_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &ApiCommand,
) -> Result<()> {
    let app = app(cli, ws)?;
    match command {
        ApiCommand::Scan => {
            output::progress(
                cli,
                "Discovering API endpoints from source (no AI or network requests)…",
            );
            output::value(cli, &ws.discover_api_endpoints(&app, |_, _| {})?)
        }
        ApiCommand::List => output::value(cli, &ws.api_endpoints(&app)?),
        ApiCommand::Show { id } => output::value(cli, &ws.api_endpoint(&app, id)?),
        ApiCommand::Edit {
            id,
            method,
            path,
            base_url,
            notes,
        } => {
            let old = ws.api_endpoint(&app, id)?;
            let input = f1tool::endpoints::Input {
                method: method.clone().unwrap_or_else(|| old.method.clone()),
                path: path.clone().unwrap_or_else(|| old.path.clone()),
                base_url: base_url.clone().or_else(|| old.base_urls.first().cloned()),
                notes: notes.clone().unwrap_or_else(|| old.notes.clone()),
            };
            output::value(
                cli,
                &ws.edit_api_endpoint(
                    &app,
                    id,
                    f1tool::endpoints::Edit {
                        input,
                        expected_revision: old.revision(),
                        validation: None,
                    },
                )?,
            )
        }
        ApiCommand::Export => output::value(cli, &ws.export_api_endpoints_for_burp(&app)?),
        ApiCommand::Review { options } => {
            super::ai_analysis::ask(
                cli,
                ws,
                f1tool::ai::skills::ENDPOINT_REVIEW_PROMPT,
                options,
                None,
                f1tool::ai::skills::TaskKind::CleanApi,
            )?;
            Ok(())
        }
        ApiCommand::ImportHar { file } => {
            output::value(cli, &ws.import_api_traffic_har(&app, file)?)
        }
        ApiCommand::Capture { spawn, duration } => {
            ensure!(!cli.copy, "Streaming capture cannot use --copy");
            let capture =
                ws.capture_api_requests(&app, ws.device_selection(cli.device.as_deref())?, *spawn)?;
            let started = Instant::now();
            loop {
                if interrupted()
                    || duration.is_some_and(|n| started.elapsed() >= Duration::from_secs(n))
                {
                    capture.stop();
                }
                for event in capture.poll() {
                    if cli.json {
                        output::event(&event)?;
                    } else if !event.message.is_empty() {
                        output::progress(cli, &event.message);
                    }
                    ensure!(!event.failed, "{}", event.message);
                }
                if !capture.running() {
                    for event in capture.poll() {
                        if cli.json {
                            output::event(&event)?;
                        } else if !event.message.is_empty() {
                            output::progress(cli, &event.message);
                        }
                        ensure!(!event.failed, "{}", event.message);
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Ok(())
        }
        ApiCommand::Send { target, file } => {
            ensure!(!cli.copy, "Use api request --copy to copy without sending");
            let metadata = std::fs::metadata(file)?;
            ensure!(
                metadata.len() <= f1tool::endpoints::http::MAX_REQUEST as u64,
                "Request exceeds 1 MiB"
            );
            let input = f1tool::endpoints::http::Request {
                target: target.clone(),
                raw: std::fs::read_to_string(file)?,
            };
            let response = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(ws.send_api_request(input))?;
            if cli.json {
                output::value(cli, &response)
            } else {
                output::text(cli, &response.display())
            }
        }
        ApiCommand::Request { id, format } => {
            let text = ws.api_endpoint_request(&app, id, format.parse()?)?;
            if cli.json {
                output::value(cli, &text)
            } else {
                output::text(cli, &text)
            }
        }
        ApiCommand::Add {
            method,
            path,
            base_url,
            notes,
        } => output::value(
            cli,
            &ws.add_api_endpoint(
                &app,
                f1tool::endpoints::Input {
                    method: method.clone(),
                    path: path.clone(),
                    base_url: base_url.clone(),
                    notes: notes.clone(),
                },
            )?,
        ),
        ApiCommand::Remove { id } => output::value(cli, &ws.remove_api_endpoint(&app, id)?),
    }
}
