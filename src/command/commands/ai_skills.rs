//! Thin terminal adapter for the same skill catalog used by TUI and AI preparation.
use super::*;

pub(super) fn skill_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &AiSkillCommand,
) -> Result<()> {
    let mut catalog = f1tool::ai::skill_catalog(&ws.ai_settings())?;
    match command {
        AiSkillCommand::List => output::value(cli, &catalog.list()),
        // Show is an importable manifest; catalog list carries enabled/built-in metadata.
        AiSkillCommand::Show { id } => output::value(cli, &catalog.show(id)?.skill),
        AiSkillCommand::Install { file, replace } => {
            output::value(cli, &catalog.install(file, *replace)?)
        }
        AiSkillCommand::Enable { id } => output::value(cli, &catalog.set_enabled(id, true)?),
        AiSkillCommand::Disable { id } => output::value(cli, &catalog.set_enabled(id, false)?),
        AiSkillCommand::Remove { id } => output::value(cli, &catalog.remove(id)?),
    }
}
