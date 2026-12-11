use super::*;
pub(crate) fn annotation_command(
    cli: &Invocation,
    ws: &Workspace,
    command: &AnnotationCommand,
) -> Result<()> {
    if let AnnotationCommand::List { file: None, filter } = command {
        let p = project(cli, ws)?;
        let roots = p
            .apks
            .iter()
            .filter(|a| cli.package.as_ref().is_none_or(|p| p == &a.package))
            .map(|a| p.path.join(&a.file).parent().unwrap().join("Decompiler"))
            .collect::<Vec<_>>();
        return output::value(
            cli,
            &f1tool::annotations::list_all(&roots, filter.as_deref().unwrap_or(""), &ws.cancel),
        );
    }
    let app = app(cli, ws)?;
    match command {
        AnnotationCommand::List {
            file: Some(file),
            filter,
        } => {
            let mut items = ws.annotations(&app, file)?;
            if let Some(filter) = filter {
                items.retain(|a| {
                    f1tool::search::column(
                        &format!("{} {} {}", a.category.label(), a.quote, a.description),
                        filter,
                    )
                    .is_some()
                });
            }
            output::value(cli, &items)?;
        }
        AnnotationCommand::Show { file, id } => output::value(
            cli,
            &ws.annotations(&app, file)?
                .into_iter()
                .find(|a| a.id == *id)
                .context("Annotation ID was not found")?,
        )?,
        AnnotationCommand::Add {
            file,
            category,
            range,
            description,
        } => {
            let source = ws.source(&app, file)?;
            let (start, end) = range_positions(&source.code, range)?;
            output::value(
                cli,
                &ws.annotate(
                    &app,
                    file,
                    (*category).into(),
                    start,
                    end,
                    description.clone(),
                )?,
            )?;
        }
        AnnotationCommand::Edit {
            file,
            id,
            category,
            description,
        } => {
            ensure!(
                category.is_some() || description.is_some(),
                "Pass --category or --description"
            );
            output::value(
                cli,
                &ws.edit_annotation(
                    &app,
                    file,
                    *id,
                    category.map(Into::into),
                    description.clone(),
                )?,
            )?;
        }
        AnnotationCommand::Remove { file, id } => {
            ws.remove_annotation(&app, file, *id)?;
            notice(cli, &format!("Removed annotation {id}"))?;
        }
        AnnotationCommand::Undo { file } => output::value(cli, &ws.undo_annotations(&app, file)?)?,
        AnnotationCommand::List { file: None, .. } => unreachable!(),
    }
    Ok(())
}
fn range_positions(code: &[String], range: &RangeArgs) -> Result<(Position, Position)> {
    let end = range.end_line.unwrap_or(range.start_line);
    ensure!(
        range.start_line > 0
            && range.start_column > 0
            && end >= range.start_line
            && end <= code.len(),
        "Line range is outside the source file"
    );
    let start = Position {
        line: range.start_line - 1,
        column: range.start_column - 1,
    };
    let end = if let Some(column) = range.end_column {
        ensure!(column > 0, "Columns are 1-based");
        Position {
            line: end - 1,
            column: column - 1,
        }
    } else if end < code.len() {
        Position {
            line: end,
            column: 0,
        }
    } else {
        Position {
            line: end - 1,
            column: code[end - 1].chars().count(),
        }
    };
    ensure!(
        start < end && f1tool::annotations::quote(code, start, end).is_some(),
        "Column range is outside the source file or empty"
    );
    Ok((start, end))
}
