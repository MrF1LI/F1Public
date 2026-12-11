#[cfg(feature = "cli")]
mod cli;
#[cfg(feature = "commands")]
mod command;
#[cfg(feature = "shell")]
mod shell;

fn main() -> std::process::ExitCode {
    match launch() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            #[cfg(feature = "commands")]
            if command::broken_pipe(&error) {
                return std::process::ExitCode::SUCCESS;
            }
            #[cfg(feature = "commands")]
            {
                std::process::ExitCode::from(command::report_error(&error))
            }
            #[cfg(not(feature = "commands"))]
            {
                eprintln!("error: {error:#}");
                std::process::ExitCode::FAILURE
            }
        }
    }
}

#[cfg(feature = "commands")]
fn launch() -> anyhow::Result<()> {
    use clap::Parser;
    #[cfg(any(feature = "tui", feature = "shell"))]
    use command::Command;
    use command::Invocation;
    let invocation = Invocation::parse();
    command::output::configure(&invocation);
    match invocation.command.as_ref() {
        #[cfg(feature = "tui")]
        None | Some(Command::Tui) => launch_tui(&invocation),
        #[cfg(all(not(feature = "tui"), feature = "shell"))]
        None => shell::launch(invocation),
        #[cfg(feature = "shell")]
        Some(Command::Shell(_) | Command::Project(command::ProjectCommand::Open { .. })) => {
            shell::launch(invocation)
        }
        #[cfg(all(not(feature = "tui"), not(feature = "shell")))]
        None => {
            use clap::CommandFactory;
            Invocation::command().print_help()?;
            Ok(())
        }
        _ => {
            #[cfg(feature = "cli")]
            {
                cli::execute(invocation)
            }
            #[cfg(not(feature = "cli"))]
            {
                anyhow::bail!("One-shot CLI is disabled in this build; use f1 shell")
            }
        }
    }
}

#[cfg(all(feature = "commands", feature = "tui"))]
fn launch_tui(invocation: &command::Invocation) -> anyhow::Result<()> {
    anyhow::ensure!(
        !invocation.json && !invocation.copy,
        "JSON/clipboard output is unavailable for the full-screen TUI; pass a command"
    );
    f1tool::tui::launch_context(
        invocation.project.as_deref(),
        invocation.package.as_deref(),
        invocation.device.as_deref(),
    )
}

#[cfg(not(feature = "commands"))]
fn launch() -> anyhow::Result<()> {
    #[cfg(feature = "tui")]
    {
        let arguments: Vec<_> = std::env::args().skip(1).collect();
        match arguments.as_slice() {
            [] => f1tool::tui::launch(None),
            [arg] if arg == "tui" => f1tool::tui::launch(None),
            [arg] if arg == "--version" || arg == "-V" => {
                println!("f1 {}", env!("CARGO_PKG_VERSION"));
                Ok(())
            }
            [arg] if arg == "--help" || arg == "-h" => {
                println!(
                    "F1 terminal UI\n\nUsage: f1 [tui]\n\nThis build includes only the TUI frontend."
                );
                Ok(())
            }
            _ => anyhow::bail!("This build includes only the TUI; run f1 or f1 tui"),
        }
    }
    #[cfg(not(feature = "tui"))]
    {
        anyhow::bail!(
            "No frontend enabled. Build with cli, shell and/or tui features, or use the f1tool library"
        )
    }
}
