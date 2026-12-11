use super::commands::*;
use super::output;
use super::*;
use anyhow::{Result, ensure};
use f1tool::api::{Application, Workspace};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[derive(Debug)]
#[cfg_attr(not(feature = "shell"), allow(dead_code))]
pub enum Effect {
    None,
    ProjectSelected(f1tool::store::Project),
    PackageSelected {
        project: std::path::PathBuf,
        package: String,
    },
    ProjectRemoved(std::path::PathBuf),
}
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}
/// One signal handler per process, shared by repeated commands in a session.
pub fn signals() -> Result<Arc<AtomicBool>> {
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    ctrlc::set_handler(move || {
        INTERRUPTED.store(true, Ordering::Relaxed);
        signal.store(true, Ordering::Relaxed);
    })?;
    Ok(cancel)
}
pub fn reset(cancel: &AtomicBool) {
    INTERRUPTED.store(false, Ordering::Relaxed);
    cancel.store(false, Ordering::Relaxed);
}
pub(super) fn project(cli: &Invocation, ws: &Workspace) -> Result<f1tool::store::Project> {
    ws.project(cli.project.as_deref())
}
pub(super) fn app(cli: &Invocation, ws: &Workspace) -> Result<Application> {
    ws.application(&project(cli, ws)?, cli.package.as_deref())
}
pub(super) fn project_target(
    cli: &Invocation,
    ws: &Workspace,
    target: Option<&str>,
) -> Result<f1tool::store::Project> {
    ws.project(target.or(cli.project.as_deref()))
}
pub(super) fn notice(cli: &Invocation, msg: &str) -> Result<()> {
    if cli.json {
        output::value(cli, &json!({"message":msg}))
    } else {
        output::success(cli, msg)
    }
}
pub fn execute(cli: &Invocation, ws: &Workspace) -> Result<Effect> {
    output::configure(cli);
    if cli.no_color {
        crossterm::style::force_color_output(false);
    }
    match cli.command.as_ref().unwrap() {
        Command::Vulnerability(command) => vulnerability_command(cli, ws, command)?,
        Command::Api(command) => endpoint_command(cli, ws, command)?,
        Command::Poc(command) => poc_command(cli, ws, command)?,
        Command::Ai(command) => ai_command(cli, ws, command)?,
        Command::Report(command) => {
            let app = app(cli, ws)?;
            let path = match command {
                ReportCommand::Component { name } => ws.report_manifest(&app, name, false)?,
                ReportCommand::Permission { name } => ws.report_manifest(&app, name, true)?,
                ReportCommand::Code {
                    file,
                    start_line,
                    end_line,
                } => ws.report_source(&app, file, *start_line, *end_line)?,
                ReportCommand::Script {
                    name,
                    start_line,
                    end_line,
                } => ws.report_script(&app, name, *start_line, *end_line)?,
            };
            output::value(cli, &json!({"path":path}))?;
        }
        Command::Project(command) => {
            let effect = project_command(cli, ws, command)?;
            ws.check_cancel()?;
            return Ok(effect);
        }
        Command::Apk(command) => {
            let effect = apk_command(cli, ws, command)?;
            ws.check_cancel()?;
            return Ok(effect);
        }
        Command::Analyze(AnalyzeCommand::Webviews) => {
            let app = app(cli, ws)?;
            output::value(cli, &ws.scan_webviews(&app)?)?;
        }
        Command::Analyze(command) => {
            let p = project(cli, ws)?;
            let (all, decompile) = match command {
                AnalyzeCommand::Webviews => unreachable!(),
                AnalyzeCommand::Static { all } => (*all, false),
                AnalyzeCommand::All { all } => (*all, true),
            };
            let mut reports = vec![];
            for app in ws.applications(&p, cli.package.as_deref(), all)? {
                if decompile {
                    output::progress(cli, &format!("Decompiling {}…", app.apk.package));
                    let report = ws.decompile(&app)?;
                    ensure!(report.completed, "{}: {}", report.package, report.status);
                }
                output::progress(cli, &format!("Analyzing {}…", app.apk.package));
                reports.push(ws.analyze(&app)?);
            }
            output::value(cli, &reports)?;
        }
        Command::Dynamic(command) => dynamic_command(cli, ws, command)?,
        Command::Decompile(command) => decompile_command(cli, ws, command)?,
        Command::Show(command) => show_command(cli, ws, command)?,
        Command::Search { query, names } => output::value(
            cli,
            &ws.search(&project(cli, ws)?, cli.package.as_deref(), query, *names)?,
        )?,
        Command::Annotation(command) => annotation_command(cli, ws, command)?,
        Command::Device(command) => device_command(cli, ws, command)?,
        Command::Memory(MemoryCommand::Scan { text, encoding }) => {
            memory(cli, ws, text, *encoding)?
        }
        Command::Logcat(args) => logcat(cli, ws, args)?,
        Command::Doctor => doctor(cli)?,
        Command::ImportApk { project, apks } => {
            let project = ws.project(Some(&project.to_string_lossy()))?;
            output::progress(cli, "Importing APKs and running JADX…");
            output::value(cli, &ws.add_apks(&project, apks)?)?;
        }
        Command::AnalyzeStatic { project } => {
            let p = ws.project(Some(&project.to_string_lossy()))?;
            let mut reports = vec![];
            for apk in ws.applications(&p, None, true)? {
                let (c, p) = f1tool::manifest::analyze(&apk.base)?;
                reports.push(
                    json!({"package":apk.apk.package,"components":c.len(),"permissions":p.len()}),
                );
            }
            output::value(cli, &reports)?;
        }
        Command::DeviceCheck { package } => {
            let client = f1tool::device::Client::connect_with(
                f1tool::device::adb_path(),
                package,
                ws.device_selection(cli.device.as_deref())?.as_deref(),
                &ws.cancel,
            )?;
            output::value(
                cli,
                &json!({"serial":client.serial,"access":client.access.label(),"path":client.root,"entries":client.list(&client.root,&ws.cancel)?}),
            )?;
        }
        #[cfg(feature = "tui")]
        Command::Tui => anyhow::bail!("TUI launch must be handled by the interface host"),
        #[cfg(feature = "shell")]
        Command::Shell(_) => anyhow::bail!("Already in the command shell"),
        Command::Completions { shell } => super::completion(*shell),
    }
    ws.check_cancel()?;
    Ok(Effect::None)
}
