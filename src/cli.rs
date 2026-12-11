//! One-shot CLI adapter. Interactive sessions do not depend on this module.
use crate::command::{self, Command, Invocation};
use anyhow::Result;
use f1tool::api::Workspace;

pub fn execute(invocation: Invocation) -> Result<()> {
    if let Some(Command::Completions { shell }) = invocation.command.as_ref() {
        command::completion(*shell);
        return Ok(());
    }
    let workspace = Workspace::new()?.with_cancel(command::run::signals()?);
    command::run::execute(&invocation, &workspace)?;
    Ok(())
}
