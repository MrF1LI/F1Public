#[cfg(feature = "tui")]
use anyhow::{Context, Result, ensure};
#[cfg(feature = "tui")]
use crossterm::{
    cursor::{Hide, Show},
    event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
#[cfg(feature = "tui")]
use std::io;
use std::{path::Path, process::Command};

pub fn command(path: &Path) -> Command {
    let mut command = Command::new(std::env::var_os("F1_VIM").unwrap_or_else(|| "vim".into()));
    command.arg("--").arg(path);
    command
}
#[cfg(feature = "tui")]
pub fn edit(terminal: &mut ratatui::DefaultTerminal, path: &Path) -> Result<()> {
    crate::terminal_keyboard::disable()?;
    execute!(
        io::stdout(),
        DisableMouseCapture,
        DisableBracketedPaste,
        Show,
        LeaveAlternateScreen
    )?;
    disable_raw_mode()?;
    // No shell interpolation: filenames with spaces and metacharacters remain literal.
    let result = command(path)
        .status()
        .context("Cannot start Vim; install vim or set F1_VIM");
    // Restore the TUI even when Vim was not found or exited with an error.
    enable_raw_mode()?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        Hide,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    crate::terminal_keyboard::enable()?;
    terminal.clear()?;
    let status = result?;
    ensure!(status.success(), "Vim exited with {status}");
    Ok(())
}
