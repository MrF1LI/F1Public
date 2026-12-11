use super::*;
pub(crate) fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    app.poc.code_area = Rect::default();
    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);
    let title = app
        .poc
        .book
        .as_ref()
        .map(|b| {
            format!(
                "{} · {}",
                b.notebook.name,
                b.notebook.package.as_deref().unwrap_or("No APK selected")
            )
        })
        .unwrap_or_else(|| "Proof of Concept notebooks".into());
    f.render_widget(
        Paragraph::new(title).style(Style::default().fg(ACCENT)),
        rows[0],
    );
    app.hits.push((rows[0], Action::Poc(Command::New)));
    let body = rows[1];
    if app
        .poc
        .book
        .as_ref()
        .is_none_or(|b| b.notebook.cells.is_empty())
    {
        f.render_widget(Paragraph::new(if app.poc.book.is_some(){"No steps yet. Press a to add Markdown, code evidence, Python, Frida, ADB, Bash or HTTP requests.\n\nAdd analyzed code from Decompiler or Static using Add to PoC."}else{"Press n to create a named PoC notebook.\n\nBuild a reproducible sequence of evidence and executable steps, then export it as Markdown."}).wrap(Wrap{trim:false}).style(Style::default().fg(MUTED)).block(panel("PoC",true)),body);
        app.hits.push((
            body,
            Action::Poc(if app.poc.book.is_some() {
                Command::Add
            } else {
                Command::New
            }),
        ));
    } else {
        let b = app.poc.book.as_ref().unwrap();
        let ids = app
            .poc
            .book
            .as_ref()
            .unwrap()
            .notebook
            .cells
            .iter()
            .map(|c| c.id)
            .collect::<std::collections::HashSet<_>>();
        app.poc.markdown.retain(|id, _| ids.contains(id));
        // Keep the whole selected cell (including its separate output) visible.
        let heights: Vec<_> = b
            .notebook
            .cells
            .iter()
            .enumerate()
            .map(|(index, c)| {
                let active = index == app.poc.selected;
                let source = if active {
                    &app.poc.editor.value
                } else {
                    &c.input.source
                };
                let output = app
                    .poc
                    .live
                    .get(&(b.notebook.id, c.id))
                    .map(Vec::as_slice)
                    .or_else(|| {
                        app.poc
                            .records
                            .iter()
                            .rev()
                            .find(|r| r.cell_id == c.id)
                            .map(|r| r.output.as_slice())
                    })
                    .unwrap_or(&[]);
                let count = if c.input.kind == Kind::Markdown && !(active && app.poc.editing) {
                    let cache = app.poc.markdown.entry(c.id).or_default();
                    cache.update(source, body.width.saturating_sub(2));
                    cache.lines.len()
                } else {
                    source.lines().count()
                };
                cell_heights(
                    count,
                    active,
                    if c.input.kind.executable() {
                        output
                    } else {
                        &[]
                    },
                )
            })
            .collect();
        app.poc.first = app.poc.first.min(app.poc.selected);
        while app.poc.first < app.poc.selected
            && heights[app.poc.first..=app.poc.selected]
                .iter()
                .map(|(code, output)| usize::from((*code + *output).min(body.height)) + 1)
                .sum::<usize>()
                .saturating_sub(1)
                > usize::from(body.height)
        {
            app.poc.first += 1;
        }
        let mut y = body.y;
        for (index, c) in b.notebook.cells.iter().enumerate().skip(app.poc.first) {
            let remaining = body.bottom().saturating_sub(y);
            if remaining < 4 {
                break;
            }
            let active = index == app.poc.selected;
            let live = app.poc.live.get(&(b.notebook.id, c.id));
            let latest = app.poc.records.iter().rev().find(|r| r.cell_id == c.id);
            let output = live
                .map(|e| e.as_slice())
                .or_else(|| latest.map(|r| r.output.as_slice()))
                .unwrap_or(&[]);
            let response = if c.input.kind == Kind::Http {
                poc::http_response_text(output)
            } else {
                String::new()
            };
            let output_text = if response.is_empty() {
                output
                    .iter()
                    .map(|e| format!("[{}] {}", e.kind, e.message))
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                format!(
                    "{}{}",
                    response,
                    if latest.is_some_and(|record| record.truncated) {
                        "\n[Saved output truncated at 256 KiB]"
                    } else {
                        ""
                    }
                )
            };
            let source = if active {
                app.poc.editor.value.as_str()
            } else {
                c.input.source.as_str()
            };
            let (ideal_code, ideal_output) = heights[index];
            let height = (ideal_code + ideal_output).min(remaining);
            let output_height = ideal_output.min(height.saturating_sub(4));
            let rect = Rect::new(body.x, y, body.width, height - output_height);
            let output_area = Rect::new(
                body.x + 1,
                rect.bottom(),
                body.width.saturating_sub(2),
                output_height,
            );
            y += height + 1;
            let state = if !c.input.kind.executable() {
                "evidence".into()
            } else if app
                .poc
                .jobs
                .iter()
                .any(|job| job.book == b.notebook.id && job.cell == c.id)
            {
                "running".into()
            } else if live.is_some() {
                "failed · output not saved".into()
            } else {
                latest
                    .map(|r| {
                        format!(
                            "{:?}{}",
                            r.status,
                            if r.cell_hash != poc::cell_hash(c) || r.package != b.notebook.package {
                                " · older revision/target"
                            } else {
                                ""
                            }
                        )
                    })
                    .unwrap_or_else(|| {
                        if c.input.kind.executable() {
                            "not run".into()
                        } else {
                            "evidence".into()
                        }
                    })
            };
            let title = if active && app.poc.search.is_some() {
                format!(" / {}", app.poc.query)
            } else {
                format!(
                    " {} · {} · {} · {}{}",
                    index + 1,
                    c.input.kind.label(),
                    c.input.title,
                    state,
                    if active && app.poc.editing {
                        " · EDIT"
                    } else {
                        ""
                    }
                )
            };
            let controls = active && rect.width >= 30;
            let title = crate::ui::truncate_status(
                &title,
                rect.width.saturating_sub(if controls { 23 } else { 2 }),
            );
            let block = panel(&title, active);
            let code = block.inner(rect);
            f.render_widget(block, rect);
            app.hits.push((rect, Action::Poc(Command::Cell(index))));
            if controls {
                let mut x = rect.right() - 21;
                for (label, width, command, enabled) in [
                    (" ↑ K ", 5, Command::MoveUp, index > 0),
                    (
                        " ↓ J ",
                        5,
                        Command::MoveDown,
                        index + 1 < b.notebook.cells.len(),
                    ),
                    (" Delete d ", 10, Command::Delete, true),
                ] {
                    let button = Rect::new(x, rect.y, width, 1);
                    f.render_widget(
                        Paragraph::new(label).style(Style::default().bg(BG).fg(if enabled {
                            ACCENT
                        } else {
                            MUTED
                        })),
                        button,
                    );
                    if enabled {
                        app.hits.push((button, Action::Poc(command)));
                    }
                    x += width;
                }
            }
            let markdown_preview = c.input.kind == Kind::Markdown && !(active && app.poc.editing);
            let lines: Vec<Line<'static>> = if markdown_preview {
                app.poc
                    .markdown
                    .get(&c.id)
                    .map(|cache| cache.lines.clone())
                    .unwrap_or_default()
            } else if c.input.kind == Kind::Markdown {
                source
                    .lines()
                    .map(|line| Line::styled(line.to_owned(), Style::default().fg(TEXT)))
                    .collect()
            } else if active {
                if app.poc.cached != source {
                    app.poc.cached = source.into();
                    let path = syntax_path(c.input.kind, &c.input.language);
                    app.poc.highlighted = crate::highlight::lines(
                        &path,
                        &source
                            .lines()
                            .map(|s| s.replace('\t', "    "))
                            .collect::<Vec<_>>(),
                    );
                }
                app.poc.highlighted.clone()
            } else {
                crate::highlight::lines(
                    &syntax_path(c.input.kind, &c.input.language),
                    &source
                        .lines()
                        .take(5)
                        .map(|s| s.replace('\t', "    "))
                        .collect::<Vec<_>>(),
                )
            };
            if active && app.poc.editing {
                let cursor_line = source[..app.poc.editor.cursor]
                    .chars()
                    .filter(|c| *c == '\n')
                    .count();
                let column = UnicodeWidthStr::width(
                    source[..app.poc.editor.cursor]
                        .rsplit('\n')
                        .next()
                        .unwrap_or_default()
                        .replace('\t', "    ")
                        .as_str(),
                );
                let width = code.width.saturating_sub(6).max(1) as usize;
                if column < app.poc.horizontal {
                    app.poc.horizontal = column;
                } else if column >= app.poc.horizontal + width {
                    app.poc.horizontal = column + 1 - width;
                }
                if cursor_line < app.poc.scroll {
                    app.poc.scroll = cursor_line;
                } else if cursor_line >= app.poc.scroll + code.height as usize {
                    app.poc.scroll = cursor_line + 1 - code.height.max(1) as usize;
                }
            }
            let scroll = if active {
                app.poc.scroll.min(lines.len().saturating_sub(1))
            } else {
                0
            };
            let brackets = if active
                && app.poc.editing
                && app.poc.popup.is_none()
                && app.poc.search.is_none()
                && !app.poc.output_focus
                && !app.logcat.focused
                && !app.ai.focused
            {
                app.poc.syntax().and_then(|syntax| {
                    crate::highlight::BracketHighlight::new(source, app.poc.editor.cursor, syntax)
                })
            } else {
                None
            };
            let display: Vec<_> = lines
                .iter()
                .skip(scroll)
                .take(code.height as usize)
                .enumerate()
                .map(|(i, line)| {
                    let marked = if active && !app.poc.query.is_empty() {
                        crate::highlight::mark(line, &app.poc.query)
                    } else {
                        line.clone()
                    };
                    let marked = brackets
                        .as_ref()
                        .map_or_else(|| marked.clone(), |pair| pair.paint(&marked, i + scroll));
                    if markdown_preview {
                        return marked;
                    }
                    let mut spans = vec![Span::styled(
                        format!("{:>3} │ ", i + scroll + 1),
                        Style::default().fg(MUTED),
                    )];
                    spans.extend(crate::highlight::clip(
                        &marked,
                        if active { app.poc.horizontal } else { 0 },
                    ));
                    Line::from(spans)
                })
                .collect();
            f.render_widget(Paragraph::new(display), code);
            if active {
                app.poc.code_area = code;
                if app.poc.editing && app.poc.popup.is_none() {
                    let before = &source[..app.poc.editor.cursor];
                    let line = before.chars().filter(|c| *c == '\n').count();
                    let text = before.rsplit('\n').next().unwrap_or_default();
                    let column = UnicodeWidthStr::width(text.replace('\t', "    ").as_str())
                        .saturating_sub(app.poc.horizontal) as u16;
                    if code.height > 0 && code.width > 7 {
                        f.set_cursor_position((
                            code.x + 6 + column.min(code.width - 7),
                            code.y
                                + line
                                    .saturating_sub(scroll)
                                    .min(code.height.saturating_sub(1) as usize)
                                    as u16,
                        ));
                    }
                }
            }
            if output_height > 0 {
                let stale = latest.is_some_and(|r| {
                    r.cell_hash != poc::cell_hash(c) || r.package != b.notebook.package
                });
                f.render_widget(
                    Paragraph::new("Output").style(Style::default().fg(
                        if active && app.poc.output_focus {
                            ACCENT
                        } else {
                            MUTED
                        },
                    )),
                    Rect::new(output_area.x, output_area.y, output_area.width, 1),
                );
                // Output belongs to this cell, but is deliberately outside its code outline.
                f.render_widget(
                    (if c.input.kind == Kind::Http {
                        Paragraph::new(output_text).wrap(Wrap { trim: false })
                    } else {
                        Paragraph::new(output_text)
                    })
                    .style(Style::default().fg(MUTED).add_modifier(if stale {
                        ratatui::style::Modifier::DIM
                    } else {
                        ratatui::style::Modifier::empty()
                    }))
                    .scroll((
                        if active {
                            app.poc.output_scroll.min(u16::MAX as usize) as u16
                        } else {
                            0
                        },
                        0,
                    )),
                    Rect::new(
                        output_area.x,
                        output_area.y + 1,
                        output_area.width,
                        output_area.height - 1,
                    ),
                );
                app.hits
                    .push((output_area, Action::Poc(Command::CellOutput(index))));
            }
        }
    }
    let mut x = rows[2].x;
    let labels: Vec<_> = app
        .poc
        .catalog
        .notebooks
        .iter()
        .map(|b| {
            let active = app.poc.book.as_ref().is_some_and(|a| a.notebook.id == b.id);
            let name =
                crate::ui::truncate_status(&b.name, rows[2].width.saturating_sub(13).min(30));
            let label = navigation_label(&name, active);
            let width = UnicodeWidthStr::width(label.as_str()) as u16 + 2;
            (b.id, label, width, active)
        })
        .collect();
    let mut first = labels
        .iter()
        .position(|(_, _, _, active)| *active)
        .unwrap_or(0);
    let mut used = labels.get(first).map_or(0, |(_, _, width, _)| *width);
    while first > 0 && used + labels[first - 1].2 < rows[2].width.saturating_sub(9) {
        first -= 1;
        used += labels[first].2;
    }
    for (id, label, width, active) in labels.into_iter().skip(first) {
        if x + width > rows[2].right() {
            break;
        }
        let rect = Rect::new(x, rows[2].y, width, 1);
        f.render_widget(
            Paragraph::new(label).style(Style::default().fg(if active { ACCENT } else { TEXT })),
            rect,
        );
        app.hits.push((rect, Action::Poc(Command::Tab(id))));
        x += width;
    }
    if x + 9 < rows[2].right() {
        let rect = Rect::new(x, rows[2].y, 9, 1);
        f.render_widget(
            Paragraph::new("+ New").style(Style::default().fg(MUTED)),
            rect,
        );
        app.hits.push((rect, Action::Poc(Command::New)));
    }
    super::assistance::draw(f, app);
    if app.poc.popup.is_some() {
        draw_popup(f, app, body);
    }
}
fn cell_heights(line_count: usize, active: bool, output: &[poc::Event]) -> (u16, u16) {
    let code =
        (line_count.max(1).min(if active { 14 } else { 5 }) + 2).max(if active { 8 } else { 5 })
            as u16;
    let output = if output.is_empty() {
        0
    } else {
        (1 + output
            .iter()
            .map(|event| event.message.lines().count().max(1))
            .sum::<usize>())
        .min(if active { 6 } else { 4 }) as u16
    };
    (code, output)
}
fn draw_popup(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(popup) = &app.poc.popup else {
        return;
    };
    let (title, height) = match popup {
        Popup::Output { .. } => ("Output", 3),
        Popup::Name { rename, .. } => (if *rename { "Rename PoC" } else { "New PoC" }, 5),
        Popup::Types(_) => ("Add cell", 8),
        Popup::Settings { .. } => ("Cell settings · Ctrl+Enter save", 10),
        Popup::Package(_) => (
            "Target APK",
            (app.current.as_ref().map_or(0, |p| p.apks.len()) + 3) as u16,
        ),
        Popup::Confirm { book, .. } => (
            if *book {
                "Remove PoC notebook?"
            } else {
                "Remove cell?"
            },
            5,
        ),
    };
    let width = if matches!(popup, Popup::Output { .. }) {
        22
    } else {
        64
    }
    .min(area.width);
    let height = height.min(area.height);
    let (x, y) = if let Popup::Output { anchor, .. } = popup {
        (
            anchor.0.clamp(area.x, area.right().saturating_sub(width)),
            anchor.1.clamp(area.y, area.bottom().saturating_sub(height)),
        )
    } else {
        (
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
        )
    };
    let rect = Rect::new(x, y, width, height);
    f.render_widget(Clear, rect);
    let block = panel(title, true);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    let line = |text: String, selected: bool| {
        Line::styled(
            text,
            Style::default()
                .fg(if selected { ACCENT } else { TEXT })
                .bg(if selected { SELECTED } else { BG }),
        )
    };
    let lines = match popup {
        Popup::Output { .. } => vec![line(" Copy value".into(), true)],
        Popup::Name { input, .. } => {
            crate::ui::search_input_row(
                f,
                Rect::new(inner.x, inner.y, inner.width, 1),
                input,
                "> ",
                true,
            );
            vec![]
        }
        Popup::Types(index) => Kind::ALL
            .iter()
            .enumerate()
            .map(|(i, k)| line(format!(" {}", k.label()), i == *index))
            .collect(),
        Popup::Package(index) => std::iter::once(line(
            " No APK (host/evidence cells only)".into(),
            *index == 0,
        ))
        .chain(app.current.iter().flat_map(|p| {
            p.apks
                .iter()
                .enumerate()
                .map(|(i, a)| line(format!(" {}", a.package), i + 1 == *index))
        }))
        .collect(),
        Popup::Settings {
            fields,
            kind,
            spawn,
            focus,
        } => {
            let names = ["Title", "Language", "Timeout (s)", "Wait for app (s)"];
            let mut lines = fields
                .iter()
                .enumerate()
                .map(|(i, input)| line(format!(" {}: {}", names[i], input.value), i == *focus))
                .collect::<Vec<_>>();
            lines.push(line(format!(" Type: {}", kind.label()), *focus == 4));
            lines.push(line(format!(" Spawn app: {}", spawn), *focus == 5));
            lines
        }
        Popup::Confirm { book, .. } => vec![line(
            if *book {
                "Notebook content will be removed. Run output and work files remain.".into()
            } else {
                "Remove the selected cell from this notebook?".into()
            },
            false,
        )],
    };
    if let Popup::Confirm { yes, .. } = popup {
        f.render_widget(
            Paragraph::new(lines[0].clone()).wrap(Wrap { trim: false }),
            Rect::new(
                inner.x,
                inner.y,
                inner.width,
                inner.height.saturating_sub(1),
            ),
        );
        let mut x = inner.x;
        for (label, width, choice) in [(" Cancel ", 8, false), (" Remove ", 8, true)] {
            let button = Rect::new(
                x,
                inner.bottom().saturating_sub(1),
                width.min(inner.right().saturating_sub(x)),
                inner.height.min(1),
            );
            f.render_widget(
                Paragraph::new(label).style(
                    Style::default()
                        .fg(if *yes == choice { ACCENT } else { TEXT })
                        .bg(if *yes == choice { SELECTED } else { BG }),
                ),
                button,
            );
            app.hits
                .push((button, Action::Poc(Command::Confirm(choice))));
            x += button.width;
        }
        return;
    }
    if matches!(popup, Popup::Output { .. }) {
        app.hits.push((inner, Action::Poc(Command::CopyOutput)));
    }
    if !matches!(popup, Popup::Name { .. }) {
        let selected = match popup {
            Popup::Types(index) | Popup::Package(index) => *index,
            _ => 0,
        };
        let scroll = selected.saturating_sub(inner.height.saturating_sub(1) as usize) as u16;
        f.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .scroll((scroll, 0)),
            inner,
        );
        if let Popup::Settings { fields, focus, .. } = popup
            && *focus < 4
            && inner.height > *focus as u16
        {
            let names = [
                "Title: ",
                "Language: ",
                "Timeout (s): ",
                "Wait for app (s): ",
            ];
            crate::ui::search_input_row(
                f,
                Rect::new(inner.x, inner.y + *focus as u16, inner.width, 1),
                &fields[*focus],
                names[*focus],
                true,
            );
        }
    }
}
fn syntax_path(kind: Kind, language: &str) -> PathBuf {
    let language = if language.is_empty() {
        kind.language()
    } else {
        language
    };
    let ext = match language {
        "javascript" => "js",
        "python" => "py",
        "bash" | "shell" => "sh",
        "markdown" => "md",
        other => other,
    };
    PathBuf::from(format!("cell.{ext}"))
}
