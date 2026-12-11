use super::*;
pub(crate) fn show_command(cli: &Invocation, ws: &Workspace, command: &ShowCommand) -> Result<()> {
    let app = app(cli, ws)?;
    if matches!(command, ShowCommand::Webviews) {
        return output::value(cli, &ws.webviews(&app)?);
    }
    if let ShowCommand::Icon { output: path } = command {
        let info = ws.info(&app)?;
        let icon = f1tool::icon::load(&app.base, info.app.app_icon.as_deref())?;
        icon.save_with_format(path, image::ImageFormat::Png)?;
        return notice(cli, &format!("Saved {}", path.display()));
    }
    let info = ws.info(&app)?;
    if matches!(
        command,
        ShowCommand::Components { .. }
            | ShowCommand::Component { .. }
            | ShowCommand::Permissions { .. }
            | ShowCommand::Permission { .. }
    ) && let Some(error) = &info.manifest_error
    {
        bail!("Static manifest analysis is unavailable: {error}");
    }
    let value = match command {
        ShowCommand::App(args) => field(serde_json::to_value(info.app)?, args.field.as_deref())?,
        ShowCommand::File(args) => field(serde_json::to_value(info.file)?, args.field.as_deref())?,
        ShowCommand::Components { kind, exported } => serde_json::to_value(
            info.components
                .into_iter()
                .filter(|c| {
                    kind.as_ref().is_none_or(|k| k == &c.kind)
                        && exported.is_none_or(|e| (c.exported == "Yes") == e)
                })
                .collect::<Vec<_>>(),
        )?,
        ShowCommand::Component { name } => serde_json::to_value(
            info.components
                .into_iter()
                .find(|c| c.name == f1tool::manifest::full_name(&app.apk.package, name))
                .context("Component was not found")?,
        )?,
        ShowCommand::Permissions { status } => serde_json::to_value(
            info.permissions
                .into_iter()
                .filter(|p| status.as_ref().is_none_or(|s| s == &p.status))
                .collect::<Vec<_>>(),
        )?,
        ShowCommand::Permission { name } => serde_json::to_value(
            info.permissions
                .into_iter()
                .find(|p| p.permission == *name)
                .context("Permission was not found")?,
        )?,
        ShowCommand::Webviews | ShowCommand::Icon { .. } => unreachable!(),
    };
    output::value(cli, &value)
}
fn field(value: serde_json::Value, key: Option<&str>) -> Result<serde_json::Value> {
    if let Some(key) = key {
        let normalized = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        value
            .get(key)
            .cloned()
            .or_else(|| {
                value.as_object().and_then(|map| {
                    map.iter()
                        .find(|(name, _)| normalized(name) == normalized(key))
                        .map(|(_, v)| v.clone())
                })
            })
            .with_context(|| format!("Unknown field '{key}'"))
    } else {
        Ok(value)
    }
}
