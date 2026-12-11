use super::*;
pub(crate) fn project_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &ProjectCommand,
) -> Result<Effect> {
    match command {
        ProjectCommand::Create { name, apks, path } => {
            let path = path
                .as_ref()
                .map(|p| f1tool::store::expand_path(&p.to_string_lossy()))
                .unwrap_or_else(|| ws.store.default_root.clone());
            let apks: Vec<_> = apks
                .iter()
                .map(|p| f1tool::store::expand_path(&p.to_string_lossy()))
                .collect();
            output::progress(cli, "Creating project and processing APKs…");
            output::value(cli, &ws.create(name, &path, &apks)?)?;
        }
        ProjectCommand::List => {
            let (projects, warnings) = ws.list()?;
            for warning in warnings {
                output::progress(cli, &format!("warning: {warning}"));
            }
            output::value(cli, &projects)?;
        }
        ProjectCommand::Show { target } => {
            output::value(cli, &project_target(cli, ws, target.as_deref())?)?
        }
        ProjectCommand::Use { target } => {
            let project = project_target(cli, ws, Some(target))?;
            let project = ws.use_project(&project)?;
            output::value(cli, &project)?;
            return Ok(Effect::ProjectSelected(project));
        }
        ProjectCommand::Register { path } => output::value(
            cli,
            &ws.store
                .register(&f1tool::store::expand_path(&path.to_string_lossy()))?,
        )?,
        ProjectCommand::Rename { target, name } => {
            let p = project_target(cli, ws, Some(target))?;
            output::value(cli, &ws.store.rename(&p, name)?)?;
        }
        ProjectCommand::Remove {
            target,
            delete_files,
            yes,
        } => {
            let p = project_target(cli, ws, Some(target))?;
            if *delete_files && !*yes {
                ensure!(
                    io::stdin().is_terminal(),
                    "Permanent deletion requires --yes when stdin is not a terminal"
                );
                eprint!(
                    "Delete {} and all its files? Type its name ({}) to confirm: ",
                    p.path.display(),
                    p.name
                );
                io::stderr().flush()?;
                let mut input = String::new();
                io::stdin().read_line(&mut input)?;
                ensure!(input.trim() == p.name, "Deletion cancelled");
            }
            ws.store.remove(&p, *delete_files)?;
            output::value(
                cli,
                &json!({"removed":p.name,"path":p.path,"files_deleted":delete_files}),
            )?;
            return Ok(Effect::ProjectRemoved(p.path));
        }
        ProjectCommand::Upgrade { target } => {
            let p = project_target(cli, ws, target.as_deref())?;
            output::value(cli, &f1tool::store::upgrade(p)?)?;
        }
        #[cfg(feature = "shell")]
        ProjectCommand::Open { target } => {
            let project = project_target(cli, ws, target.as_deref())?;
            let project = ws.use_project(&project)?;
            if cli.json {
                output::value(cli, &project)?;
            } else {
                output::success(cli, &format!("Opened {}", project.name))?;
            }
            return Ok(Effect::ProjectSelected(project));
        }
    }
    Ok(Effect::None)
}
