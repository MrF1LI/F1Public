use super::*;
use crate::ui::{ACCENT, MUTED, SELECTED, TEXT, panel};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{List, ListItem, ListState, Paragraph},
};
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 {
        return;
    }
    let columns = Layout::horizontal([
        Constraint::Length(if area.width >= 80 { 20 } else { 16 }.min(area.width / 3)),
        Constraint::Min(0),
    ])
    .split(area);
    let sidebar = panel("Settings", app.settings.sidebar_focus);
    let menu_area = sidebar.inner(columns[0]);
    f.render_widget(sidebar, columns[0]);
    for (index, section) in Section::ALL
        .into_iter()
        .enumerate()
        .take(menu_area.height as usize)
    {
        let row = Rect::new(menu_area.x, menu_area.y + index as u16, menu_area.width, 1);
        let selected = app.settings.section == section;
        f.render_widget(
            Paragraph::new(format!(" {}", section.label())).style(if selected {
                Style::default().fg(ACCENT).bg(SELECTED)
            } else {
                Style::default().fg(TEXT)
            }),
            row,
        );
        app.hits
            .push((row, Action::Settings(Command::Section(section))));
    }
    let area = columns[1];
    if app.settings.section == Section::Android {
        crate::android_tui::draw(f, app, area);
        return;
    }
    if app.settings.section == Section::Shortcuts {
        draw_shortcuts(f, app, area);
        return;
    }
    if app.settings.section == Section::Skills {
        draw_skills(f, app, area);
        return;
    }
    let cols =
        Layout::horizontal([Constraint::Percentage(32), Constraint::Percentage(68)]).split(area);
    let block = panel(
        "AI profiles",
        app.settings.draft.is_none() && !app.settings.sidebar_focus,
    );
    let inner = block.inner(cols[0]);
    f.render_widget(block, cols[0]);
    let list_height = inner.height.saturating_sub(4);
    let items: Vec<_> = app
        .settings
        .settings
        .profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let active = app.settings.settings.active.as_deref() == Some(&p.id);
            ListItem::new(vec![
                Line::from(format!("{}{}", if active { "● " } else { "  " }, p.name)),
                Line::from(Span::styled(
                    format!("  {} · {}", p.backend_label(), p.model),
                    Style::default().fg(MUTED),
                )),
            ])
            .style(Style::default().fg(if i == app.settings.selected {
                ACCENT
            } else {
                TEXT
            }))
        })
        .collect();
    let mut list = ListState::default().with_selected(Some(app.settings.selected));
    f.render_stateful_widget(
        List::new(items).highlight_style(Style::default().bg(SELECTED)),
        Rect::new(inner.x, inner.y, inner.width, list_height),
        &mut list,
    );
    let start = app
        .settings
        .selected
        .saturating_sub((list_height as usize / 2).saturating_sub(1));
    for slot in 0..(list_height as usize / 2) {
        let i = start + slot;
        if i < app.settings.settings.profiles.len() {
            app.hits.push((
                Rect::new(inner.x, inner.y + slot as u16 * 2, inner.width, 2),
                Action::Settings(Command::Select(i)),
            ));
        }
    }
    let buttons = [
        ("+ New", Command::New),
        ("Edit", Command::Edit),
        ("Set default", Command::Default),
    ];
    for (i, (label, command)) in buttons.into_iter().enumerate() {
        let rect = Rect::new(
            inner.x,
            inner.bottom().saturating_sub(3) + i as u16,
            inner.width,
            1,
        );
        f.render_widget(
            Paragraph::new(label).style(Style::default().fg(ACCENT)),
            rect,
        );
        app.hits.push((rect, Action::Settings(command)));
    }
    let block = panel(
        if app.settings.draft.as_ref().is_some_and(|d| d.new) {
            "New AI profile"
        } else {
            "AI configuration"
        },
        app.settings.draft.is_some(),
    );
    let right = block.inner(cols[1]).inner(Margin::new(1, 0));
    f.render_widget(block, cols[1]);
    let fallback = app
        .settings
        .settings
        .profiles
        .get(app.settings.selected)
        .map(|p| Draft::new(p.clone(), false));
    let draft = app.settings.draft.as_ref().or(fallback.as_ref());
    if let Some(d) = draft {
        let count = right.height.saturating_sub(5) as usize;
        let start = if app.settings.draft.is_some() {
            d.field.saturating_sub(count.saturating_sub(1))
        } else {
            0
        };
        for (slot, i) in (start..LABELS.len()).take(count).enumerate() {
            let row = Rect::new(right.x, right.y + slot as u16, right.width, 1);
            let active = app.settings.draft.is_some() && d.field == i;
            let width = (right.width / 2).min(21);
            let value = d.value(i);
            let available = right.width.saturating_sub(width) as usize;
            let offset = if active && d.typing {
                d.inputs[i].value[..d.inputs[i].cursor]
                    .chars()
                    .count()
                    .saturating_sub(available.saturating_sub(1))
            } else {
                0
            };
            let shown: String = value.chars().skip(offset).collect();
            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(
                        format!("{:<width$}", d.label(i), width = width as usize),
                        Style::default().fg(if active { ACCENT } else { MUTED }),
                    ),
                    Span::styled(shown, Style::default().fg(TEXT)),
                ]))
                .style(if active {
                    Style::default().bg(SELECTED)
                } else {
                    Style::default()
                }),
                row,
            );
            app.hits.push((row, Action::Settings(Command::Field(i))));
            if active
                && d.typing
                && right.width > width
                && !app.logcat.focused
                && app.menu.is_none()
                && app.project_menu.is_none()
            {
                let prefix: String = d.inputs[i].value[..d.inputs[i].cursor]
                    .chars()
                    .skip(offset)
                    .collect();
                let x = unicode_width::UnicodeWidthStr::width(prefix.as_str()) as u16;
                if !app.ai.focused {
                    f.set_cursor_position((
                        row.x + width + x.min(row.width.saturating_sub(width + 1)),
                        row.y,
                    ));
                }
            }
        }
    } else {
        f.render_widget(Paragraph::new("No AI profiles yet.\n\nPress n to configure OpenCode, OpenAI, Claude, Ollama, or a compatible server.\n\nChoose the exact model ID available from your provider.").style(Style::default().fg(MUTED)).wrap(ratatui::widgets::Wrap{trim:false}),right);
    }
    let bottom = right.bottom().saturating_sub(4);
    let actions = if app.settings.draft.is_some() {
        vec![
            ("Save [Ctrl+S]", Command::Save),
            ("Cancel [Esc]", Command::Cancel),
        ]
    } else {
        vec![
            ("Set key [k]", Command::KeySet),
            ("Check [c]", Command::Check),
            ("Clear key [D]", Command::KeyClear),
            ("Remove [d]", Command::Remove),
        ]
    };
    let mut x = right.x;
    for (label, command) in actions {
        let w = (label.len() as u16 + 2).min(right.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let rect = Rect::new(x, bottom, w, 1);
        f.render_widget(
            Paragraph::new(label).style(Style::default().fg(ACCENT)),
            rect,
        );
        app.hits.push((rect, Action::Settings(command)));
        x += w;
    }
    let notice = if app.settings.secret.is_some() {
        "API key: [hidden] · Enter saves to OS keychain"
    } else if app.settings.confirm {
        "Remove selected profile? Enter confirms · Esc cancels"
    } else {
        "F8 AI panel · F9 focus · selected code → Analyze with AI"
    };
    f.render_widget(
        Paragraph::new(notice)
            .style(Style::default().fg(ACCENT))
            .wrap(ratatui::widgets::Wrap { trim: false }),
        Rect::new(
            right.x,
            bottom + 1,
            right.width,
            3.min(right.bottom().saturating_sub(bottom + 1)),
        ),
    );
}

fn draw_skills(f: &mut Frame, app: &mut App, area: Rect) {
    let cols =
        Layout::horizontal([Constraint::Percentage(34), Constraint::Percentage(66)]).split(area);
    let block = panel("AI skills", !app.settings.sidebar_focus);
    let inner = block.inner(cols[0]);
    f.render_widget(block, cols[0]);
    let entries = app
        .settings
        .skills
        .as_ref()
        .map(|c| c.list())
        .unwrap_or_default();
    let list_height = inner.height.saturating_sub(2);
    let rows: Vec<_> = entries
        .iter()
        .map(|entry| {
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(
                        if entry.enabled { "[✓] " } else { "[ ] " },
                        Style::default().fg(if entry.enabled { ACCENT } else { MUTED }),
                    ),
                    Span::raw(entry.skill.name.clone()),
                ]),
                Line::from(Span::styled(
                    format!(
                        "    {} · {}",
                        entry.skill.id,
                        if entry.built_in { "built-in" } else { "custom" }
                    ),
                    Style::default().fg(MUTED),
                )),
            ])
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(app.settings.skill_selected));
    f.render_stateful_widget(
        List::new(rows).highlight_style(Style::default().bg(SELECTED)),
        Rect::new(inner.x, inner.y, inner.width, list_height),
        &mut state,
    );
    for (slot, index) in (state.offset()..entries.len())
        .take((list_height as usize) / 2)
        .enumerate()
    {
        app.hits.push((
            Rect::new(inner.x, inner.y + slot as u16 * 2, inner.width, 2),
            Action::Settings(Command::SkillSelect(index)),
        ));
    }
    for (slot, (label, command)) in [
        ("Enable/disable [Space]", Command::SkillToggle),
        ("Install local JSON [i]", Command::SkillInstall),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = Rect::new(
            inner.x,
            inner.bottom().saturating_sub(2) + slot as u16,
            inner.width,
            1,
        );
        f.render_widget(
            Paragraph::new(label).style(Style::default().fg(ACCENT)),
            rect,
        );
        app.hits.push((rect, Action::Settings(command)));
    }
    let block = panel("Skill details", false);
    let right = block.inner(cols[1]).inner(Margin::new(1, 0));
    f.render_widget(block, cols[1]);
    let body_height = right.height.saturating_sub(3);
    if let Some(entry) = entries.get(app.settings.skill_selected) {
        let details = format!(
            "{}
{} · {} · {}

{}

Tools
{}

Instructions
{}",
            entry.skill.name,
            entry.skill.id,
            if entry.enabled { "Enabled" } else { "Disabled" },
            if entry.built_in { "Built-in" } else { "Custom" },
            entry.skill.description,
            if entry.skill.tools.is_empty() {
                "Instructions only".into()
            } else {
                entry.skill.tools.join(", ")
            },
            entry.skill.instructions
        );
        f.render_widget(
            Paragraph::new(details)
                .style(Style::default().fg(TEXT))
                .wrap(ratatui::widgets::Wrap { trim: false })
                .scroll((app.settings.skill_scroll, 0)),
            Rect::new(right.x, right.y, right.width, body_height),
        );
    } else {
        f.render_widget(
            Paragraph::new("No skills loaded. Press r to reload.")
                .style(Style::default().fg(MUTED)),
            right,
        );
    }
    let bottom = right.bottom().saturating_sub(3);
    if let Some(input) = &app.settings.skill_import {
        f.render_widget(
            Paragraph::new("Install local skill JSON · Enter saves · Esc cancels")
                .style(Style::default().fg(ACCENT)),
            Rect::new(right.x, bottom, right.width, 1),
        );
        let available = right.width.saturating_sub(1) as usize;
        let prefix = &input.value[..input.cursor];
        let offset = prefix.chars().count().saturating_sub(available);
        let shown: String = input.value.chars().skip(offset).collect();
        f.render_widget(
            Paragraph::new(shown).style(Style::default().fg(TEXT).bg(SELECTED)),
            Rect::new(
                right.x,
                bottom.saturating_add(1),
                right.width,
                right.height.min(1),
            ),
        );
        if right.width > 0
            && right.height >= 2
            && !app.ai.focused
            && !app.logcat.focused
            && app.menu.is_none()
            && app.project_menu.is_none()
        {
            let prefix: String = prefix.chars().skip(offset).collect();
            let width = unicode_width::UnicodeWidthStr::width(prefix.as_str()) as u16;
            f.set_cursor_position((
                right.x + width.min(right.width.saturating_sub(1)),
                bottom.saturating_add(1),
            ));
        }
    } else if let Some((id, approved)) = &app.settings.skill_remove {
        f.render_widget(
            Paragraph::new(format!("Remove custom skill {id}?")),
            Rect::new(right.x, bottom, right.width, 1),
        );
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    if *approved { " Cancel " } else { "[Cancel]" },
                    Style::default().fg(if *approved { TEXT } else { ACCENT }),
                ),
                Span::raw("  "),
                Span::styled(
                    if *approved { "[Remove]" } else { " Remove " },
                    Style::default().fg(if *approved { ACCENT } else { TEXT }),
                ),
            ])),
            Rect::new(
                right.x,
                bottom.saturating_add(1),
                right.width,
                right.height.min(1),
            ),
        );
    } else {
        let notice = "Skills provide instructions and existing tools. They cannot add executable handlers or bypass permissions. Changes apply to new tasks.";
        f.render_widget(
            Paragraph::new(notice)
                .style(Style::default().fg(MUTED))
                .wrap(ratatui::widgets::Wrap { trim: false }),
            Rect::new(right.x, bottom, right.width, 3.min(right.height)),
        );
    }
}

fn draw_shortcuts(f: &mut Frame, app: &mut App, area: Rect) {
    use crate::shortcuts::OPERATIONS;
    use ratatui::widgets::{Cell, Clear, Row, Table, TableState, Wrap};
    let state = &app.settings.shortcuts;
    let block = panel(
        if state.search.is_some() {
            "/ Filter shortcuts"
        } else {
            "Shortcuts"
        },
        !app.settings.sidebar_focus,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(4.min(inner.height))])
        .split(inner);
    let mut table_area = rows[0];
    if let Some(input) = &state.search
        && table_area.height > 0
    {
        f.render_widget(
            Paragraph::new(format!("/ {}", input.value))
                .style(Style::default().fg(ACCENT).bg(SELECTED)),
            Rect::new(table_area.x, table_area.y, table_area.width, 1),
        );
        let width = unicode_width::UnicodeWidthStr::width(&input.value[..input.cursor]) as u16;
        if table_area.width > 2 {
            f.set_cursor_position((
                table_area.x + 2 + width.min(table_area.width - 3),
                table_area.y,
            ));
        }
        table_area.y += 1;
        table_area.height -= 1;
    }
    let visible = state.visible();
    let items = visible.iter().map(|&i| {
        let op = &OPERATIONS[i];
        let custom = state.keymap.bindings.contains_key(op.id);
        Row::new(vec![
            Cell::from(format!("{} · {}", op.group, op.label)),
            Cell::from(state.keymap.label(op)).style(Style::default().fg(if custom {
                ACCENT
            } else {
                TEXT
            })),
            Cell::from(
                op.defaults
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" / "),
            )
            .style(Style::default().fg(MUTED)),
        ])
    });
    let mut selection =
        TableState::default().with_selected((!visible.is_empty()).then_some(state.selected));
    f.render_stateful_widget(
        Table::new(
            items,
            [
                Constraint::Percentage(52),
                Constraint::Percentage(24),
                Constraint::Percentage(24),
            ],
        )
        .header(
            Row::new(["Operation / scope", "Current", "Default"]).style(Style::default().fg(MUTED)),
        )
        .row_highlight_style(Style::default().bg(SELECTED)),
        table_area,
        &mut selection,
    );
    for (slot, index) in (selection.offset()..visible.len())
        .take(table_area.height.saturating_sub(1) as usize)
        .enumerate()
    {
        app.hits.push((
            Rect::new(
                table_area.x,
                table_area.y + 1 + slot as u16,
                table_area.width,
                1,
            ),
            Action::Settings(Command::Shortcut(shortcuts::Command::Select(index))),
        ));
    }
    f.render_widget(
        Paragraph::new(vec![
            Line::styled(
                &state.message,
                Style::default().fg(if state.error {
                    ratatui::style::Color::Red
                } else {
                    MUTED
                }),
            ),
            Line::styled(
                format!(
                    "{} operations · {}",
                    visible.len(),
                    state.store.path.display()
                ),
                Style::default().fg(MUTED),
            ),
        ])
        .wrap(Wrap { trim: false }),
        rows[1],
    );
    if let Some(capture) = &state.capture {
        let height = 11.min(area.height);
        let popup = Rect::new(
            area.x,
            area.bottom().saturating_sub(height),
            area.width,
            height,
        );
        f.render_widget(Clear, popup);
        let block = panel("Change shortcut", true);
        let content = block.inner(popup);
        f.render_widget(block, popup);
        let op = visible.get(state.selected).map(|&i| &OPERATIONS[i]);
        let lines = vec![
            Line::styled(
                op.map(|o| o.label).unwrap_or("Operation"),
                Style::default().fg(ACCENT),
            ),
            Line::raw("Press a combination, then Enter to save. Esc cancels."),
            Line::raw(format!(
                "New: {}",
                capture
                    .candidate
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "waiting for key…".into())
            )),
            Line::styled(
                capture
                    .error
                    .as_deref()
                    .unwrap_or("Conflicts are checked in every overlapping context."),
                Style::default().fg(if capture.error.is_some() {
                    ratatui::style::Color::Red
                } else {
                    MUTED
                }),
            ),
        ];
        let parts = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(content);
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), parts[0]);
        let buttons = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(parts[1]);
        for (rect, label, command) in [
            (buttons[0], "[ Save ]", shortcuts::Command::Commit),
            (buttons[1], "[ Cancel ]", shortcuts::Command::Cancel),
        ] {
            f.render_widget(
                Paragraph::new(label).style(Style::default().fg(ACCENT)),
                rect,
            );
            app.hits
                .push((rect, Action::Settings(Command::Shortcut(command))));
        }
    } else if let Some(yes) = state.reset_all {
        let height = 5.min(area.height);
        let popup = Rect::new(
            area.x,
            area.bottom().saturating_sub(height),
            area.width,
            height,
        );
        f.render_widget(Clear, popup);
        f.render_widget(
            Paragraph::new(format!(
                "Restore every shortcut to its default?\n\n{}   {}",
                if yes { "[ Yes ]" } else { "  Yes  " },
                if yes { "  No  " } else { "[ No ]" }
            ))
            .block(panel("Reset shortcuts", true)),
            popup,
        );
        let buttons = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(Rect::new(
                popup.x + 1,
                popup.bottom().saturating_sub(2),
                popup.width.saturating_sub(2),
                1,
            ));
        for (rect, label, pick) in [(buttons[0], "[ Yes ]", true), (buttons[1], "[ No ]", false)] {
            f.render_widget(
                Paragraph::new(label).style(
                    Style::default()
                        .fg(if yes == pick { ACCENT } else { MUTED })
                        .bg(if yes == pick { SELECTED } else { crate::ui::BG }),
                ),
                rect,
            );
            app.hits.push((
                rect,
                Action::Settings(Command::Shortcut(shortcuts::Command::ResetChoice(pick))),
            ));
        }
    }
}
