use super::*;
use f1tool::poc::{self, CellInput, Edit, Kind};
pub(super) fn selected(
    cli: &Invocation,
    ws: &Workspace,
    selector: Option<&str>,
) -> Result<(f1tool::store::Project, poc::Snapshot)> {
    let project = project(cli, ws)?;
    let catalog = ws.pocs(&project)?;
    let id = if let Some(selector) = selector {
        catalog
            .notebooks
            .iter()
            .find(|n| n.name == selector || n.id.to_string() == selector)
            .context("PoC not found; use poc list")?
            .id
    } else {
        catalog.active.context("Create or select a PoC first")?
    };
    let book = ws.poc(&project, id)?;
    Ok((project, book))
}
pub(crate) fn poc_command(cli: &Invocation, ws: &Workspace, command: &PocCommand) -> Result<()> {
    match command {
        PocCommand::List => output::value(cli, &ws.pocs(&project(cli, ws)?)?)?,
        PocCommand::Create { name } => {
            let p = project(cli, ws)?;
            let package = cli
                .package
                .clone()
                .or_else(|| ws.application(&p, None).ok().map(|a| a.apk.package));
            output::value(cli, &ws.create_poc(&p, name, package)?)?;
        }
        PocCommand::Show { notebook } => {
            let (_, book) = selected(cli, ws, notebook.as_deref())?;
            output::value(cli, &book)?;
        }
        PocCommand::Use { notebook } => {
            let (p, book) = selected(cli, ws, Some(notebook))?;
            ws.select_poc(&p, book.notebook.id)?;
            output::value(cli, &book)?;
        }
        PocCommand::Rename { notebook, name } => {
            let (p, book) = selected(cli, ws, notebook.as_deref())?;
            output::value(
                cli,
                &ws.edit_poc(
                    &p,
                    book.notebook.id,
                    &book.revision,
                    Edit::Rename { name: name.clone() },
                )?,
            )?;
        }
        PocCommand::Package {
            notebook,
            target_package: package,
            clear,
        } => {
            let (p, b) = selected(cli, ws, notebook.as_deref())?;
            ensure!(*clear || package.is_some(), "Pass --package or --clear");
            output::value(
                cli,
                &ws.edit_poc(
                    &p,
                    b.notebook.id,
                    &b.revision,
                    Edit::SetPackage {
                        package: if *clear { None } else { package.clone() },
                    },
                )?,
            )?;
        }
        PocCommand::Remove { notebook, yes } => {
            ensure!(
                *yes,
                "Pass --yes to remove the notebook; saved run output and work files remain"
            );
            let (p, b) = selected(cli, ws, Some(notebook))?;
            ws.remove_poc(&p, b.notebook.id, &b.revision)?;
            notice(cli, "Removed PoC notebook")?;
        }
        PocCommand::Cell(command) => cell(cli, ws, command)?,
        PocCommand::Run {
            notebook,
            cell,
            all,
        } => {
            ensure!(!cli.copy, "Use poc output --copy to copy saved run results");
            ensure!(*all || cell.is_some(), "Pass --cell ID or --all");
            let (p, b) = selected(cli, ws, notebook.as_deref())?;
            let cells = if *all {
                b.notebook.cells.clone()
            } else {
                vec![
                    b.notebook
                        .cells
                        .iter()
                        .find(|c| Some(c.id) == *cell)
                        .context("Cell not found")?
                        .clone(),
                ]
            };
            for c in cells {
                let plan = ws.prepare_poc_run(
                    &p,
                    b.notebook.id,
                    c.id,
                    &poc::cell_hash(&c),
                    ws.device_selection(cli.device.as_deref())?.as_deref(),
                )?;
                let mut error = None;
                let record = ws.execute_poc(plan, |event| {
                    let result = if cli.json {
                        output::event(
                            &json!({"notebook_id":b.notebook.id,"cell_id":c.id,"event":event}),
                        )
                    } else if !cli.quiet
                        || matches!(
                            event.kind.as_str(),
                            "stdout" | "stderr" | "console" | "message" | "error"
                        )
                    {
                        if matches!(
                            event.kind.as_str(),
                            "stdout" | "console" | "message" | "send"
                        ) {
                            print!("{}", event.message);
                            if event.kind != "stdout" && !event.message.ends_with('\n') {
                                println!();
                            }
                            io::stdout().flush()
                        } else {
                            eprint!("{}", event.message);
                            if event.kind != "stderr" && !event.message.ends_with('\n') {
                                eprintln!();
                            }
                            io::stderr().flush()
                        }
                        .map_err(anyhow::Error::from)
                    } else {
                        Ok(())
                    };
                    if let Err(e) = result {
                        ws.cancel.store(true, Ordering::Relaxed);
                        error = Some(e);
                    }
                })?;
                if let Some(e) = error {
                    return Err(e);
                }
                if cli.json {
                    output::event(&json!({"result":record}))?;
                } else {
                    output::progress(cli, &format!("Cell {}: {:?}", c.id, record.status));
                }
                ensure!(
                    matches!(
                        record.status,
                        poc::RunStatus::Succeeded | poc::RunStatus::Skipped
                    ),
                    "PoC cell {} ended with {:?}",
                    c.id,
                    record.status
                );
            }
        }
        PocCommand::Output { notebook } => {
            let (p, b) = selected(cli, ws, notebook.as_deref())?;
            output::value(cli, &ws.poc_runs(&p, b.notebook.id)?)?;
        }
        PocCommand::Export { notebook } => {
            let (p, b) = selected(cli, ws, notebook.as_deref())?;
            output::value(cli, &json!({"path":ws.export_poc(&p,b.notebook.id)?}))?;
        }
    }
    Ok(())
}
fn cell(cli: &Invocation, ws: &Workspace, command: &PocCell) -> Result<()> {
    let selector = match command {
        PocCell::Add { notebook, .. }
        | PocCell::Set { notebook, .. }
        | PocCell::Remove { notebook, .. }
        | PocCell::Move { notebook, .. }
        | PocCell::Source { notebook, .. }
        | PocCell::Manifest { notebook, .. }
        | PocCell::Script { notebook, .. } => notebook.as_deref(),
    };
    let (p, b) = selected(cli, ws, selector)?;
    let edit = match command {
        PocCell::Add {
            kind,
            title,
            source,
            file,
            language,
            timeout,
            spawn,
            wait,
            ..
        }
        | PocCell::Set {
            kind,
            title,
            source,
            file,
            language,
            timeout,
            spawn,
            wait,
            ..
        } => {
            let code = if let Some(file) = file {
                let meta = std::fs::metadata(file)?;
                ensure!(meta.len() <= 256 * 1024, "Cell file exceeds 256 KiB");
                std::fs::read_to_string(file)?
            } else {
                source.clone().unwrap_or_default()
            };
            let kind: Kind = kind.parse()?;
            let mut input = CellInput::new(title, kind, code);
            if let Some(language) = language {
                input.language = language.clone();
            }
            input.timeout_seconds = *timeout;
            input.spawn = *spawn;
            input.wait_seconds = *wait;
            let (id, after) = match command {
                PocCell::Set { id, .. } => (Some(*id), None),
                PocCell::Add { after, .. } => (None, *after),
                _ => unreachable!(),
            };
            Edit::PutCell {
                id,
                cell: input,
                after,
            }
        }
        PocCell::Remove { id, yes, .. } => {
            ensure!(*yes, "Pass --yes to remove this cell");
            Edit::RemoveCell { id: *id }
        }
        PocCell::Move { id, position, .. } => {
            ensure!(*position > 0, "Cell positions are 1-based");
            Edit::MoveCell {
                id: *id,
                index: position - 1,
            }
        }
        PocCell::Source {
            file,
            line,
            end_line,
            ..
        } => Edit::PutCell {
            id: None,
            cell: ws.poc_source(&app(cli, ws)?, file, *line, *end_line)?,
            after: None,
        },
        PocCell::Manifest {
            name, permission, ..
        } => Edit::PutCell {
            id: None,
            cell: ws.poc_manifest(&app(cli, ws)?, name, *permission)?,
            after: None,
        },
        PocCell::Script { name, tab, .. } => Edit::PutCell {
            id: None,
            cell: ws.poc_dynamic_script(&app(cli, ws)?, *tab, name)?,
            after: None,
        },
    };
    output::value(cli, &ws.edit_poc(&p, b.notebook.id, &b.revision, edit)?)
}
