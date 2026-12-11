use super::*;
pub(crate) fn device_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &DeviceCommand,
) -> Result<()> {
    use f1tool::android::certificates;
    match command {
        DeviceCommand::List => return output::value(cli, &ws.android_devices()?),
        DeviceCommand::Use { serial, .. } => {
            ws.select_android_device(serial.as_deref())?;
            return notice(
                cli,
                &format!(
                    "Default Android device: {} (applies to new operations)",
                    serial.as_deref().unwrap_or("automatic")
                ),
            );
        }
        DeviceCommand::Info => return output::value(cli, &ws.android_info(cli.device.as_deref())?),
        DeviceCommand::Frida(command) => {
            match command {
                DeviceFrida::Status => {
                    output::value(cli, &ws.android_frida_status(cli.device.as_deref())?)?
                }
                DeviceFrida::Install { server } => notice(
                    cli,
                    &ws.install_frida_server(cli.device.as_deref(), server.as_deref(), &mut |p| {
                        output::progress(cli, &p.stage)
                    })?,
                )?,
                DeviceFrida::Start => notice(cli, &ws.start_frida_server(cli.device.as_deref())?)?,
                DeviceFrida::Stop => notice(cli, &ws.stop_frida_server(cli.device.as_deref())?)?,
            };
            return Ok(());
        }
        DeviceCommand::Certificate(command) => {
            match command {
                DeviceCertificate::Inspect { file } => {
                    output::value(cli, &ws.inspect_certificate(file)?)?
                }
                DeviceCertificate::Install { file, store } => output::value(
                    cli,
                    &ws.install_android_certificate(
                        cli.device.as_deref(),
                        file,
                        match store {
                            CertificateStore::User => certificates::Store::User,
                            CertificateStore::System => certificates::Store::System,
                        },
                        &mut |p| output::progress(cli, &p.stage),
                    )?,
                )?,
            };
            return Ok(());
        }
        _ => {}
    }
    let app = app(cli, ws)?;
    let client = ws.device(&app, ws.device_selection(cli.device.as_deref())?.as_deref())?;
    match command {
        DeviceCommand::Sqlite {
            path,
            table,
            offset,
        } => {
            let path = remote_path(&client, path);
            let mut snapshot = client.sqlite_snapshot(&path, &ws.cancel)?;
            let table = table.as_deref().unwrap_or(&snapshot.page.table).to_owned();
            if !table.is_empty() {
                snapshot.load(&table, *offset, &ws.cancel)?;
            }
            if cli.json {
                output::value(cli, &snapshot.page)?
            } else {
                output::text(cli, &snapshot.page.lines().join("\n"))?
            }
        }
        DeviceCommand::Check => output::value(
            cli,
            &json!({"serial":client.serial,"package":client.package,"access":client.access.label(),"root":client.root,"entries":client.list(&client.root,&ws.cancel)?}),
        )?,
        DeviceCommand::Ls { path } => {
            let path = remote_path(&client, path.as_deref().unwrap_or("."));
            output::value(cli, &client.list(&path, &ws.cancel)?)?;
        }
        DeviceCommand::Cat { path } => {
            let path = remote_path(&client, path);
            let preview = client.read(&path, &ws.cancel)?;
            if cli.json {
                output::value(
                    cli,
                    &json!({"path":preview.path,"binary":preview.binary,"truncated":preview.truncated,"code":preview.code,"sqlite":preview.sqlite}),
                )?;
            } else {
                if preview.binary {
                    output::text(cli, &preview.code.join("\n"))?;
                } else {
                    output::code(cli, std::path::Path::new(&preview.path), &preview.code)?;
                }
                if preview.truncated {
                    output::progress(cli, "Preview truncated to the viewer limit");
                }
            }
        }
        DeviceCommand::Search { query, names } => output::value(
            cli,
            &f1tool::api::search_results(f1tool::device::search_files(
                &client, query, !names, &ws.cancel,
            )),
        )?,
        DeviceCommand::List
        | DeviceCommand::Use { .. }
        | DeviceCommand::Info
        | DeviceCommand::Frida(_)
        | DeviceCommand::Certificate(_) => unreachable!(),
    }
    Ok(())
}
fn remote_path(client: &f1tool::device::Client, path: &str) -> String {
    if path == "." {
        client.root.clone()
    } else if path.starts_with('/') {
        path.into()
    } else {
        format!("{}/{}", client.root, path)
    }
}
