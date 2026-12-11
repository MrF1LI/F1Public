//! Session-only context. Business operations run through the shared command dispatcher/API.
use crate::command::{
    self, Command, DeviceCommand, DynamicBuiltin, DynamicCommand, DynamicProxy, Invocation,
    ProjectCommand, run::Effect,
};
use anyhow::{Result, bail, ensure};
use clap::{CommandFactory, FromArgMatches};
use f1tool::{api::Workspace, store::Project};
use std::path::PathBuf;

pub enum Flow {
    Continue,
    Exit,
}

pub struct Session {
    pub workspace: Workspace,
    pub project: Option<PathBuf>,
    pub previous_dir: Option<PathBuf>,
    pub package: Option<String>,
    pub device: Option<String>,
    pub json: bool,
    pub quiet: bool,
    pub no_color: bool,
    pub copy: bool,
}
impl Session {
    pub fn new(options: &Invocation) -> Result<Self> {
        let workspace = Workspace::new()?.with_cancel(command::run::signals()?);
        let mut session = Self {
            workspace,
            project: None,
            previous_dir: None,
            package: options.package.clone(),
            device: options.device.clone(),
            json: options.json,
            quiet: options.quiet,
            no_color: options.no_color,
            copy: options.copy,
        };
        let target =
            if let Some(Command::Project(ProjectCommand::Open { target })) = &options.command {
                target.as_deref().or(options.project.as_deref())
            } else {
                options.project.as_deref()
            };
        if target.is_some()
            || options.package.is_some()
            || matches!(
                options.command,
                Some(Command::Project(ProjectCommand::Open { .. }))
            )
        {
            let project = session.workspace.project(target)?;
            if let Some(package) = &session.package {
                session.workspace.application(&project, Some(package))?;
            }
            session.workspace.use_project(&project)?;
            session.project = Some(project.path);
        }
        Ok(session)
    }
    pub fn output_options(&self) -> Invocation {
        Invocation {
            project: None,
            package: None,
            device: None,
            json: self.json,
            quiet: self.quiet,
            no_color: self.no_color,
            copy: self.copy,
            command: None,
        }
    }
    pub fn colors(&self) -> bool {
        command::output::colors(&self.output_options())
    }
    pub fn selected(&self) -> Result<Option<Project>> {
        self.project
            .as_ref()
            .map(|p| self.workspace.project(Some(&p.to_string_lossy())))
            .transpose()
    }
    pub fn prompt(&mut self) -> String {
        match self.selected() {
            Ok(Some(project)) => format!(
                "{}> ",
                project
                    .name
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>()
            ),
            Ok(None) => "f1> ".into(),
            Err(error) => {
                eprintln!("warning: active project is unavailable: {error:#}");
                self.project = None;
                self.package = None;
                "f1> ".into()
            }
        }
    }
    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::None => {}
            Effect::ProjectSelected(project) => {
                self.project = Some(project.path);
                self.package = None;
            }
            Effect::PackageSelected { project, package } => {
                if self.project.as_ref().is_none_or(|p| p == &project) {
                    self.project = Some(project);
                    self.package = Some(package);
                }
            }
            Effect::ProjectRemoved(path) if self.project.as_ref() == Some(&path) => {
                self.project = None;
                self.package = None;
            }
            Effect::ProjectRemoved(_) => {}
        }
    }
    pub fn execute(&mut self, words: Vec<String>) -> Result<Flow> {
        if words.is_empty() {
            return Ok(Flow::Continue);
        }
        command::output::configure(&self.output_options());
        command::run::reset(&self.workspace.cancel);
        let local_help = words.len() == 2
            && words[0] == "help"
            && super::local::NAMES.contains(&words[1].as_str());
        let suffix_help = words.len() == 1
            && words[0]
                .strip_suffix('?')
                .is_some_and(|s| super::local::NAMES.contains(&s));
        if local_help || suffix_help {
            let name = if local_help {
                words[1].clone()
            } else {
                words[0].trim_end_matches('?').into()
            };
            super::local::execute(self, &[name, "--help".into()])?;
            return Ok(Flow::Continue);
        }
        if super::local::NAMES.contains(&words[0].as_str()) {
            super::local::execute(self, &words)?;
            return Ok(Flow::Continue);
        }
        match words[0].as_str() {
            "q" | "quit" | "exit" => {
                ensure!(words.len() == 1, "Usage: exit");
                return Ok(Flow::Exit);
            }
            "back" => {
                ensure!(words.len() == 1, "Usage: back");
                self.project = None;
                self.package = None;
                return Ok(Flow::Continue);
            }
            "context" => {
                self.context(&words[1..])?;
                return Ok(Flow::Continue);
            }
            _ => {}
        }
        let mut words = help_alias(words);
        words.insert(0, "f1".into());
        // Environment defaults are imported once at session startup; opening another
        // project must not silently reapply F1_PROJECT on every line.
        let root_help = words.len() == 2 && words[1] == "--help" || words == ["f1", "help"];
        let parser = Invocation::command()
            .color(super::theme::choice(self.colors()))
            .styles(super::theme::styles())
            .mut_arg("project", |a| a.env(None::<&str>))
            .mut_arg("package", |a| a.env(None::<&str>));
        let mut invocation = match parser
            .try_get_matches_from(words)
            .and_then(|m| Invocation::from_arg_matches(&m))
        {
            Ok(value) => value,
            Err(error)
                if matches!(
                    error.kind(),
                    clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
                ) =>
            {
                error.print()?;
                if root_help {
                    println!(
                        "\nSession commands:\n  clear / ls [-alh] [PATH...] / pwd / cd [DIR]  Navigate the host filesystem\n  context [--device SERIAL | --clear-device]  Show or change session defaults\n  back                                       Leave the current project\n  exit / quit / q                            Exit the shell (also Ctrl+D)\n\nUse project ?, project create?, or help project create for nested help.\nTab completes; Up/Down recalls history; Ctrl+C cancels input or the current operation."
                    );
                }
                return Ok(Flow::Continue);
            }
            Err(error) => return Err(error.into()),
        };
        let same_project = invocation.project.as_deref().is_none_or(|selector| {
            self.workspace
                .project(Some(selector))
                .ok()
                .is_some_and(|p| self.project.as_ref() == Some(&p.path))
        });
        invocation.project = invocation.project.or_else(|| {
            self.project
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
        });
        let selecting = matches!(
            invocation.command,
            Some(Command::Project(
                ProjectCommand::Open { .. } | ProjectCommand::Use { .. }
            ))
        );
        if !selecting && same_project {
            invocation.package = invocation.package.or_else(|| self.package.clone());
        }
        invocation.device = invocation.device.or_else(|| self.device.clone());
        invocation.json |= self.json;
        invocation.quiet |= self.quiet;
        invocation.no_color |= self.no_color;
        invocation.copy |= self.copy;
        let Some(command) = invocation.command.as_ref() else {
            Invocation::command().print_help()?;
            return Ok(Flow::Continue);
        };
        if requires_project(command) && invocation.project.is_none() {
            bail!("No project open. Use project open NAME or pass --project NAME");
        }
        #[cfg(feature = "tui")]
        if matches!(command, Command::Tui) {
            crate::launch_tui(&invocation)?;
            return Ok(Flow::Continue);
        }
        command::run::reset(&self.workspace.cancel);
        let effect = command::run::execute(&invocation, &self.workspace)?;
        self.apply(effect);
        Ok(Flow::Continue)
    }
    fn context(&mut self, args: &[String]) -> Result<()> {
        use clap::Parser;
        #[derive(Parser)]
        #[command(
            name = "context",
            about = "Show session context or set its default ADB device"
        )]
        struct Context {
            #[arg(long, conflicts_with = "clear_device")]
            device: Option<String>,
            #[arg(long)]
            clear_device: bool,
        }
        let args = std::iter::once("context".to_owned()).chain(args.iter().cloned());
        let options = match Context::try_parse_from(args) {
            Ok(value) => value,
            Err(error) if error.kind() == clap::error::ErrorKind::DisplayHelp => {
                error.print()?;
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(device) = options.device {
            ensure!(
                !device.is_empty() && !device.chars().any(char::is_control),
                "Enter a device serial"
            );
            self.device = Some(device);
        } else if options.clear_device {
            self.device = None;
        }
        let project = self.selected()?;
        let package = project
            .as_ref()
            .and_then(|p| self.workspace.application(p, self.package.as_deref()).ok())
            .map(|a| a.apk.package);
        let output = self.output_options();
        command::output::value(
            &output,
            &serde_json::json!({"project":project.as_ref().map(|p| &p.name),"path":self.project,"package":package,"device":self.device,"cwd":std::env::current_dir().ok()}),
        )
    }
}
fn requires_project(command: &Command) -> bool {
    if matches!(
        command,
        Command::Dynamic(
            DynamicCommand::Builtin(DynamicBuiltin::List)
                | DynamicCommand::Proxy(DynamicProxy::Stop | DynamicProxy::Status)
        )
    ) {
        return false;
    }

    matches!(
        command,
        Command::Ai(
            crate::command::AiCommand::Scan { .. }
                | crate::command::AiCommand::Ask { .. }
                | crate::command::AiCommand::Analyze { .. }
                | crate::command::AiCommand::Chat { .. }
        ) | Command::Vulnerability(_)
            | Command::Api(_)
            | Command::Report(_)
            | Command::Poc(_)
            | Command::Dynamic(_)
            | Command::Apk(_)
            | Command::Analyze(_)
            | Command::Decompile(_)
            | Command::Show(_)
            | Command::Search { .. }
            | Command::Annotation(_)
            | Command::Memory(_)
            | Command::Device(
                DeviceCommand::Sqlite { .. }
                    | DeviceCommand::Check
                    | DeviceCommand::Ls { .. }
                    | DeviceCommand::Cat { .. }
                    | DeviceCommand::Search { .. }
            )
    ) || matches!(command, Command::Logcat(args) if args.filter.contains("package:mine"))
}
/// Help aliases apply only to command paths, never to quoted search arguments.
fn help_alias(mut words: Vec<String>) -> Vec<String> {
    if words == ["?"] {
        return vec!["--help".into()];
    }
    let mut node = Invocation::command();
    for i in 0..words.len() {
        let word = &words[i];
        if word == "?" && i == words.len() - 1 && node.get_subcommands().next().is_some() {
            words[i] = "--help".into();
            break;
        }
        let (name, help) = word
            .strip_suffix('?')
            .map(|s| (s, true))
            .unwrap_or((word.as_str(), false));
        let Some(child) = node.find_subcommand(name).cloned() else {
            break;
        };
        if help && i == words.len() - 1 {
            words[i] = name.into();
            words.push("--help".into());
            break;
        }
        node = child;
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn help_shortcuts_do_not_rewrite_search_values() {
        let words = |s: &str| shell_words::split(s).unwrap();
        assert_eq!(
            help_alias(words("project create?")),
            words("project create --help")
        );
        assert_eq!(help_alias(words("project ?")), words("project --help"));
        assert_eq!(help_alias(words("search '?'")), words("search '?'"));
        assert_eq!(
            help_alias(words("search 'token?'")),
            words("search 'token?'")
        );
    }
}
