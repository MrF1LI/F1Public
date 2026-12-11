use super::*;
pub(crate) fn apk_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &ApkCommand,
) -> Result<Effect> {
    match command {
        ApkCommand::Use { package } => {
            let project = project(cli, ws)?;
            output::value(cli, &ws.select_application(&project, package)?)?;
            return Ok(Effect::PackageSelected {
                project: project.path,
                package: package.clone(),
            });
        }
        ApkCommand::List => output::value(cli, &project(cli, ws)?.apks)?,
        ApkCommand::Add { apks } => {
            let p = project(cli, ws)?;
            let sources: Vec<_> = apks
                .iter()
                .map(|p| f1tool::store::expand_path(&p.to_string_lossy()))
                .collect();
            output::progress(cli, "Importing APKs and running JADX…");
            output::value(cli, &ws.add_apks(&p, &sources)?)?;
        }
        ApkCommand::Install => install(cli, ws)?,
        ApkCommand::Uninstall {
            keep_data,
            delete_data,
        } => {
            let app = app(cli, ws)?;
            let keep = if *keep_data {
                true
            } else if *delete_data {
                false
            } else {
                ensure!(
                    io::stdin().is_terminal() && !cli.json,
                    "Choose --keep-data or --delete-data for uninstall"
                );
                let mut editor = rustyline::DefaultEditor::new()?;
                let answer = editor.readline(&format!(
                    "Uninstall {}? [k] keep data, [d] delete data, Enter cancels: ",
                    app.apk.package
                ))?;
                match answer.trim().to_ascii_lowercase().as_str() {
                    "k" | "keep" => true,
                    "d" | "delete" => false,
                    _ => return Ok(Effect::None),
                }
            };
            notice(
                cli,
                &ws.uninstall(
                    &app,
                    ws.device_selection(cli.device.as_deref())?.as_deref(),
                    keep,
                )?,
            )?;
        }
        ApkCommand::Launch {
            activity,
            component,
        } => {
            let app = app(cli, ws)?;
            let result = if let Some(component) = component {
                ws.launch_component(
                    &app,
                    ws.device_selection(cli.device.as_deref())?.as_deref(),
                    component,
                )?
            } else {
                ws.launch(
                    &app,
                    ws.device_selection(cli.device.as_deref())?.as_deref(),
                    activity.as_deref(),
                )?
            };
            notice(cli, &result)?;
        }
        ApkCommand::Virustotal { hash, open } => {
            let info = ws.info(&app(cli, ws)?)?;
            let hash = match hash {
                HashKind::Md5 => info.file.md5,
                HashKind::Sha1 => info.file.sha1,
                HashKind::Sha256 => info.file.sha256,
            };
            let url = f1tool::item_actions::virus_url(&hash)?;
            if *open {
                f1tool::item_actions::open_url(&url)?;
            }
            if cli.json {
                output::value(cli, &json!({"hash":hash,"url":url}))?;
            } else {
                output::value(cli, &url)?;
            }
        }
    }
    Ok(Effect::None)
}
