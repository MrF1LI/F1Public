use super::*;
pub(crate) fn decompile_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &DecompileCommand,
) -> Result<()> {
    match command {
        DecompileCommand::Definition {
            file,
            line,
            column,
            source_hash,
            open,
        } => {
            let app = app(cli, ws)?;
            let request = f1tool::definitions::Request {
                file: file.clone(),
                line: *line,
                column: *column,
                source_hash: source_hash
                    .clone()
                    .unwrap_or(ws.source(&app, file)?.source_hash()),
            };
            let definition = ws.definition(&app, &request)?;
            if *open {
                ws.open_file(
                    &app,
                    &definition.file,
                    Position {
                        line: definition.line - 1,
                        column: definition.column - 1,
                    },
                )?;
            }
            output::value(cli, &definition)?;
        }
        DecompileCommand::Symbols { file } => {
            output::value(cli, &ws.symbols(&app(cli, ws)?, file)?)?
        }
        DecompileCommand::Renames => output::value(cli, &ws.renames(&app(cli, ws)?)?)?,
        DecompileCommand::Rename {
            file,
            line,
            column,
            name,
            source_hash,
        } => {
            let app = app(cli, ws)?;
            let hash = source_hash
                .clone()
                .unwrap_or(ws.source(&app, file)?.source_hash());
            output::progress(
                cli,
                "Renaming with JADX and regenerating source references…",
            );
            output::value(
                cli,
                &ws.rename_symbol(
                    &app,
                    &f1tool::renames::RenameRequest {
                        file: file.clone(),
                        line: *line,
                        column: *column,
                        new_name: name.clone(),
                        source_hash: hash,
                    },
                )?,
            )?;
        }
        DecompileCommand::Run { all } => {
            let p = project(cli, ws)?;
            let mut reports = vec![];
            for app in ws.applications(&p, cli.package.as_deref(), *all)? {
                output::progress(cli, &format!("Running JADX for {}…", app.apk.package));
                let report = ws.decompile(&app)?;
                ensure!(report.completed, "{}: {}", report.package, report.status);
                reports.push(report);
            }
            output::value(cli, &reports)?;
        }
        DecompileCommand::Files => output::value(cli, &ws.files(&app(cli, ws)?)?)?,
        DecompileCommand::View {
            file,
            number,
            line,
            end_line,
        } => {
            let app = app(cli, ws)?;
            let source = ws.source(&app, file)?;
            let start = line.unwrap_or(1);
            let end = end_line.unwrap_or(source.code.len());
            let empty = source.code.is_empty() && line.is_none() && end_line.is_none();
            ensure!(
                empty || (start > 0 && end >= start && end <= source.code.len()),
                "Line range is outside the source file"
            );
            if cli.json {
                output::value(
                    cli,
                    &json!({"file":source.path,"source_hash":source.source_hash(),"start_line":start,"end_line":end,"code":source.code[start-1..end],"annotations":ws.annotations(&app,file)?}),
                )?;
            } else {
                output::source(cli, &source, &app.decompiler(), *number, start - 1, end)?;
            }
        }
        DecompileCommand::Edit { file } => {
            ensure!(
                io::stdin().is_terminal() && io::stdout().is_terminal(),
                "Editing requires an interactive terminal"
            );
            let app = app(cli, ws)?;
            let source = ws.source(&app, file)?;
            ensure!(
                f1tool::editor::command(&source.path).status()?.success(),
                "Editor exited unsuccessfully"
            );
            ws.open_file(&app, file, Position::default())?;
        }
        DecompileCommand::Open { file, line, column } => {
            ensure!(*line > 0 && *column > 0, "Line and column are 1-based");
            let app = app(cli, ws)?;
            output::value(
                cli,
                &ws.open_file(
                    &app,
                    file,
                    Position {
                        line: line - 1,
                        column: column - 1,
                    },
                )?,
            )?;
        }
        DecompileCommand::Close { file } | DecompileCommand::Tabs(TabsCommand::Close { file }) => {
            let app = app(cli, ws)?;
            output::value(cli, &ws.close_file(&app, file)?)?;
        }
        DecompileCommand::Tabs(TabsCommand::List) => output::value(cli, &ws.tabs(&app(cli, ws)?)?)?,
        DecompileCommand::Tabs(TabsCommand::Use { file }) => {
            let app = app(cli, ws)?;
            let session = ws.tabs(&app)?;
            let relative = ws
                .source(&app, file)?
                .path
                .strip_prefix(std::fs::canonicalize(app.decompiler())?)?
                .to_owned();
            let buffer = session
                .buffers
                .iter()
                .find(|b| b.file == relative)
                .context("File is not open; use f1 decompile open FILE")?;
            output::value(cli, &ws.open_file(&app, file, buffer.cursor)?)?;
        }
    }
    Ok(())
}
