use super::*;
use f1tool::dynamic;
fn script_index(tab: &dynamic::Tab, name: &str) -> Result<usize> {
    let name = dynamic::script_name(name)?;
    tab.scripts
        .iter()
        .position(|s| s.name == name)
        .context("Custom script was not found")
}
fn read_script(path: &std::path::Path) -> Result<String> {
    ensure!(
        std::fs::metadata(path)?.len() <= 256 * 1024,
        "Script exceeds 256 KiB"
    );
    std::fs::read_to_string(path).context("Script must be UTF-8 JavaScript")
}
pub(crate) fn dynamic_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &DynamicCommand,
) -> Result<()> {
    if let DynamicCommand::Codeshare(command) = command {
        return codeshare_command(cli, ws, command);
    }
    if let DynamicCommand::Builtin(builtin) = command {
        if matches!(builtin, DynamicBuiltin::List) {
            return output::value(cli, &ws.script_library().entries()?);
        }
        if let DynamicBuiltin::Save { name, file } = builtin {
            let source = read_script(file)?;
            return output::value(cli, &ws.save_builtin_script(name, &source)?);
        }
    }
    if let DynamicCommand::Proxy(proxy) = command {
        match proxy {
            DynamicProxy::Stop => {
                let state = dynamic::proxy::stop(
                    ws.device_selection(cli.device.as_deref())?.as_deref(),
                    &ws.cancel,
                )?;
                return notice(
                    cli,
                    &format!("Restored proxy settings for {}", state.serial),
                );
            }
            DynamicProxy::Status => {
                return output::value(
                    cli,
                    &dynamic::proxy::status(
                        ws.device_selection(cli.device.as_deref())?.as_deref(),
                        &ws.cancel,
                    )?,
                );
            }
            _ => (),
        }
    }
    let app = app(cli, ws)?;
    let (mut config, fingerprint) = ws.dynamic(&app)?;
    match command {
        DynamicCommand::Codeshare(_) => unreachable!(),
        DynamicCommand::Component { name } => {
            ws.configure_component(&app, &mut config, name)?;
        }
        DynamicCommand::Intent {
            action,
            uri,
            category,
            flags,
            extras,
            send,
        } => {
            let target = config.tabs[config.active]
                .target
                .as_mut()
                .context("Select a component tab first")?;
            for (field, value) in [
                (&mut target.intent.action, action),
                (&mut target.intent.uri, uri),
                (&mut target.intent.category, category),
                (&mut target.intent.flags, flags),
                (&mut target.intent.extras, extras),
            ] {
                if let Some(value) = value {
                    *field = value.clone();
                }
            }
            let target = target.clone();
            ws.save_dynamic(&app, &config, fingerprint.as_deref())?;
            if *send {
                let result = dynamic::component::launch(
                    &target,
                    ws.device_selection(cli.device.as_deref())?.as_deref(),
                    &ws.cancel,
                )?;
                if cli.json {
                    return output::value(cli, &json!({"output":result}));
                }
                return output::text(cli, &result);
            }
            return output::value(cli, &target.intent);
        }
        DynamicCommand::Methods | DynamicCommand::Hook { .. } => {
            let tab = &mut config.tabs[config.active];
            let target = tab
                .target
                .as_ref()
                .context("Select a component tab first")?
                .clone();
            let mut enumeration = dynamic::component::Enumeration::start(
                &target.package,
                &target.class_name(),
                ws.device_selection(cli.device.as_deref())?,
            )?;
            let methods = loop {
                ws.check_cancel()?;
                if let Some(result) = enumeration.poll() {
                    break result?;
                }
                thread::sleep(Duration::from_millis(40));
            };
            drop(enumeration);
            if let DynamicCommand::Hook { name } = command {
                let matches = methods
                    .iter()
                    .filter(|m| &m.name == name)
                    .collect::<Vec<_>>();
                ensure!(!matches.is_empty(), "Method was not found");
                let script = &mut tab.scripts[tab.selected_script];
                for method in matches {
                    script
                        .source
                        .push_str(&dynamic::component::hook(&target.class_name(), method));
                }
                script.enabled = true;
            } else {
                return output::value(cli, &methods);
            }
        }
        DynamicCommand::Show => return output::value(cli, &config.tabs[config.active]),
        DynamicCommand::Tabs(command) => match command {
            DynamicTabs::List => return output::value(
                cli,
                &config
                    .tabs
                    .iter()
                    .enumerate()
                    .map(
                        |(index, t)| json!({"name":t.name,"id":t.id,"active":index==config.active}),
                    )
                    .collect::<Vec<_>>(),
            ),
            DynamicTabs::New { name } => config.add_tab(name.clone())?,
            DynamicTabs::Use { name } => {
                config.active = config
                    .tabs
                    .iter()
                    .position(|t| &t.name == name)
                    .context("Dynamic tab was not found")?
            }
            DynamicTabs::Close { name } => {
                let index = config
                    .tabs
                    .iter()
                    .position(|t| &t.name == name)
                    .context("Dynamic tab was not found")?;
                config.close_tab(index)?;
            }
        },
        DynamicCommand::Scripts(command) => {
            let tab = &mut config.tabs[config.active];
            match command {
                DynamicScripts::List=>return output::value(cli,&tab.scripts.iter().enumerate().map(|(index,s)|json!({"name":s.name,"enabled":s.enabled,"selected":index==tab.selected_script,"bytes":s.source.len()})).collect::<Vec<_>>()),
                DynamicScripts::Add{name,file}=>{

                    let source=match file{Some(path)=>read_script(path)?,None=>dynamic::TEMPLATE.into()};
                    tab.add_script(name.clone(),source)?;
                },
                DynamicScripts::Show{name}=>{let index=script_index(tab,name)?;if cli.json{return output::value(cli,&tab.scripts[index]);}return output::text(cli,&tab.scripts[index].source);},
                DynamicScripts::Set{name,file}=>{let index=script_index(tab,name)?;tab.scripts[index].source=read_script(file)?;},
                DynamicScripts::Enable{name}|DynamicScripts::Disable{name}=>{let index=script_index(tab,name)?;tab.scripts[index].enabled=matches!(command,DynamicScripts::Enable{..});},
                DynamicScripts::Remove{name}=>{let index=script_index(tab,name)?;let hash=dynamic::script_hash(&tab.scripts[index].source);dynamic::delete_script(&app.base,tab.id,&tab.scripts[index].name,&hash)?;return notice(cli,"Deleted script file");},
            }
        }
        DynamicCommand::Builtin(command) => {
            let ids = match command {
                DynamicBuiltin::Enable { ids } | DynamicBuiltin::Disable { ids } => ids,
                _ => unreachable!(),
            };
            let entries = ws.script_library().entries()?;
            let tab = &mut config.tabs[config.active];
            for id in ids {
                ensure!(
                    !matches!(command, DynamicBuiltin::Enable { .. })
                        || entries.iter().any(|e| e.id == *id),
                    "Unknown built-in script: {id}"
                );
                tab.set_builtin(id, matches!(command, DynamicBuiltin::Enable { .. }))?;
            }
        }
        DynamicCommand::Mode { mode } => {
            config.tabs[config.active].spawn = matches!(mode, DynamicMode::Spawn)
        }
        DynamicCommand::Proxy(DynamicProxy::Start { host, port }) => {
            let tab = &mut config.tabs[config.active];
            if let Some(host) = host {
                tab.host = host.clone();
            }
            if let Some(port) = port {
                tab.port = *port;
            }
            ws.save_dynamic(&app, &config, fingerprint.as_deref())?;
            let tab = &config.tabs[config.active];
            let state = dynamic::proxy::start(
                ws.device_selection(cli.device.as_deref())?.as_deref(),
                &tab.host,
                tab.port,
                &ws.cancel,
            )?;
            return output::value(cli, &state);
        }
        DynamicCommand::Proxy(_) => unreachable!(),
        DynamicCommand::Run {
            spawn,
            duration,
            tab_id,
        } => {
            ensure!(!cli.copy, "Streaming Dynamic output cannot use --copy");
            let mut tab = if let Some(id) = tab_id {
                config
                    .tabs
                    .iter()
                    .find(|t| t.id == *id)
                    .context("Dynamic tab was not found")?
                    .clone()
            } else {
                config.tabs[config.active].clone()
            };
            if *spawn {
                tab.spawn = true;
            }
            let mut run = ws.dynamic_run(&app, tab, ws.device_selection(cli.device.as_deref())?)?;
            let started = Instant::now();
            loop {
                if interrupted()
                    || ws.cancel.load(Ordering::Relaxed)
                    || duration.is_some_and(|s| started.elapsed() >= Duration::from_secs(s))
                {
                    run.stop();
                }
                let (events, result) = run.poll();
                for event in events {
                    if cli.json {
                        output::event(&event)?;
                    } else {
                        let prefix = if event.script.is_empty() {
                            event.kind.clone()
                        } else {
                            format!("{} / {}", event.kind, event.script)
                        };
                        let color = match event.kind.as_str() {
                            "error" => "31",
                            "warn" => "33",
                            "command" => output::ACCENT,
                            _ => "37",
                        };
                        let text = format!(
                            "{} {}",
                            output::paint(output::colors(cli), color, &prefix),
                            event
                                .message
                                .chars()
                                .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
                                .collect::<String>()
                        );
                        output::text(cli, &text)?;
                    }
                }
                if let Some(result) = result {
                    result.map_err(anyhow::Error::msg)?;
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }
            return Ok(());
        }
    }
    ws.save_dynamic(&app, &config, fingerprint.as_deref())?;
    notice(cli, "Dynamic workspace saved")
}

fn codeshare_command(cli: &Invocation, ws: &Workspace, command: &DynamicCodeshare) -> Result<()> {
    use f1tool::codeshare::{Reply, Request};
    let application = if matches!(command, DynamicCodeshare::Import { .. }) {
        Some(app(cli, ws)?)
    } else {
        None
    };
    let request = match command {
        DynamicCodeshare::Search { query, limit } => Request::Search {
            query: query.clone(),
            limit: usize::from(*limit),
        },
        DynamicCodeshare::Show { project } | DynamicCodeshare::Import { project, .. } => {
            let (owner,slug)=project.trim_start_matches('@').split_once('/').context("Use author/slug, for example pcipolloni/universal-android-ssl-pinning-bypass-with-frida")?;
            Request::Fetch {
                owner: owner.into(),
                slug: slug.into(),
            }
        }
    };
    let mut request = ws.codeshare(request)?;
    let reply = loop {
        ws.check_cancel()?;
        if let Some(reply) = request.poll() {
            break reply.map_err(anyhow::Error::msg)?;
        }
        thread::sleep(Duration::from_millis(20));
    };
    match (command, reply) {
        (DynamicCodeshare::Search { .. }, Reply::Search(projects)) => output::value(cli, &projects),
        (DynamicCodeshare::Show { .. }, Reply::Script(script)) => {
            if cli.json {
                output::value(cli, &script)
            } else {
                output::text(cli, &script.source)
            }
        }
        (DynamicCodeshare::Import { name, tab, .. }, Reply::Script(script)) => {
            let app = application.as_ref().unwrap();
            let (config, _) = ws.dynamic(app)?;
            let tab = tab.unwrap_or(config.tabs[config.active].id);
            let imported = ws.import_dynamic_script(
                app,
                tab,
                name.as_deref().unwrap_or(&script.filename()),
                &script.source,
            )?;
            output::value(
                cli,
                &json!({"name":imported.name,"path":dynamic::script_path(&app.base,tab,&imported.name)?,"enabled":false,"url":script.project.url,"sha256":script.sha256}),
            )
        }
        _ => bail!("Unexpected CodeShare response"),
    }
}
