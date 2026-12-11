use super::*;
use crate::ui::{SELECTED, panel};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::Modifier,
    widgets::{List, ListItem, ListState, Paragraph, Wrap},
};
pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    app.ai.area = area;
    let block = panel(&app.ai.label, app.ai.focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width < 2 || inner.height == 0 {
        return;
    }
    if app.ai.pending_question.is_some() {
        super::questions::draw(f, app, inner);
        return;
    }
    if inner.height < 5 {
        return;
    }
    let tasks = app.ai.task_lines();
    let task_height = if inner.height >= 12 {
        tasks.len().min(6) as u16
    } else {
        0
    };
    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(task_height),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    let badge = app
        .ai
        .selection
        .as_ref()
        .map(|s| {
            format!(
                "{}:{}–{}",
                s.file.display(),
                s.start.line + 1,
                s.end.line + 1
            )
        })
        .unwrap_or_else(|| "Project context".into());
    f.render_widget(
        Paragraph::new(vec![
            Line::styled(app.ai.model_label.clone(), Style::default().fg(ACCENT)),
            Line::styled(
                format!(
                    "{} · {} · tools {}",
                    app.ai.execution_mode(&app.settings.settings).label(),
                    clean(&badge),
                    if app.ai.tools { "on" } else { "off" }
                ),
                Style::default().fg(MUTED),
            ),
        ]),
        rows[0],
    );
    f.render_widget(Paragraph::new(tasks).wrap(Wrap { trim: false }), rows[1]);
    let transcript = if app.ai.transcript.is_empty() {
        "## Project assistant\n\nAnalyze code, follow related classes, save annotations and prepare PoCs.\n\nType `/` for commands, `/models` to choose a configured model, or ask a question.\n\nSelect source code in Decompiler to attach context. `F8` hides/shows the panel; `F9` changes focus."
    } else {
        &app.ai.transcript
    };
    app.ai.markdown.update(transcript, rows[2].width);
    let suggestions = app.ai.suggestions();
    let menu_height = if app.ai.focused && !suggestions.is_empty() {
        ((suggestions.len().min(5) as u16 * 2) + 2).min(rows[2].height)
    } else {
        0
    };
    let body =
        Layout::vertical([Constraint::Min(0), Constraint::Length(menu_height)]).split(rows[2]);
    let max = app
        .ai
        .markdown
        .lines
        .len()
        .saturating_sub(body[0].height as usize);
    app.ai.scroll = if app.ai.follow {
        max
    } else {
        app.ai.scroll.min(max)
    };
    let shown = app
        .ai
        .markdown
        .lines
        .iter()
        .skip(app.ai.scroll)
        .take(body[0].height as usize)
        .cloned()
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(shown), body[0]);
    app.hits.push((body[0], Action::Ai(Command::History)));
    if menu_height > 0 {
        let block = panel(
            if app.ai.input.value.starts_with("/model ") {
                "Configured models"
            } else if app.ai.input.value.starts_with("/run-poc ") {
                "PoCs to run"
            } else {
                "AI commands"
            },
            true,
        );
        let inner = if menu_height >= 3 {
            let inner = block.inner(body[1]);
            f.render_widget(block, body[1]);
            inner
        } else {
            body[1]
        };
        let row_height = if menu_height < 6 { 1 } else { 2 };
        let items = suggestions
            .iter()
            .map(|s| {
                if row_height == 1 {
                    ListItem::new(Line::styled(s.label.clone(), Style::default().fg(ACCENT)))
                } else {
                    ListItem::new(vec![
                        Line::styled(s.label.clone(), Style::default().fg(ACCENT)),
                        Line::styled(s.hint.clone(), Style::default().fg(MUTED)),
                    ])
                }
            })
            .collect::<Vec<_>>();
        app.ai.command_selected = app.ai.command_selected.min(suggestions.len() - 1);
        let mut state = ListState::default().with_selected(Some(app.ai.command_selected));
        f.render_stateful_widget(
            List::new(items)
                .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD)),
            inner,
            &mut state,
        );
        for row in 0..inner.height as usize / row_height {
            let index = state.offset() + row;
            if index < suggestions.len() {
                app.hits.push((
                    Rect::new(
                        inner.x,
                        inner.y + (row * row_height) as u16,
                        inner.width,
                        row_height as u16,
                    ),
                    Action::Ai(Command::Complete(index)),
                ));
            }
        }
    }
    let clock = app.ai.clock();
    let timer_width = clock.as_ref().map_or(0, |text| {
        (text.len() as u16 + 1).min(rows[3].width.saturating_sub(1))
    });
    let status =
        Layout::horizontal([Constraint::Min(1), Constraint::Length(timer_width)]).split(rows[3]);
    f.render_widget(
        Paragraph::new(clean(&app.ai.status)).style(Style::default().fg(ACCENT)),
        status[0],
    );
    if let Some(clock) = clock {
        f.render_widget(
            Paragraph::new(clock)
                .alignment(ratatui::layout::Alignment::Right)
                .style(Style::default().fg(MUTED)),
            status[1],
        );
    }
    let prefix = "› ";
    let width = rows[4].width.saturating_sub(2) as usize;
    let before = &app.ai.input.value[..app.ai.input.cursor];
    let mut offset = 0;
    let mut remaining = unicode_width::UnicodeWidthStr::width(before);
    for (byte, c) in before.char_indices() {
        if remaining <= width.saturating_sub(1) {
            break;
        }
        remaining =
            remaining.saturating_sub(unicode_width::UnicodeWidthChar::width(c).unwrap_or(0));
        offset = byte + c.len_utf8();
    }
    let shown = &app.ai.input.value[offset..];
    f.render_widget(
        Paragraph::new(format!("{prefix}{shown}")).style(Style::default().fg(
            if app.ai.focused && !app.ai.history_focus {
                ACCENT
            } else {
                MUTED
            },
        )),
        rows[4],
    );
    app.hits.push((rows[4], Action::Ai(Command::Prompt)));
    if app.ai.focused
        && !app.ai.history_focus
        && app.menu.is_none()
        && app.project_menu.is_none()
        && app.item_menu.is_none()
    {
        let x = unicode_width::UnicodeWidthStr::width(&before[offset..]);
        f.set_cursor_position((
            rows[4].x + 2 + (x as u16).min(rows[4].width.saturating_sub(3)),
            rows[4].y,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    #[test]
    fn streamed_markdown_tables_render_inside_the_ai_panel() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        store.create("Table", &store.default_root, &[]).unwrap();
        let mut app = App::new(store);
        app.ai.visible = true;
        app.ai.transcript = "| Finding | Status |\n|---|---|\n| Deep link | Confirmed |\n".into();
        for (width, height) in [(120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let buffer = terminal.backend().buffer();
            let area = app.ai.area;
            let text = (area.y..area.bottom())
                .map(|y| {
                    (area.x..area.right())
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                text.contains("Finding") && text.contains("Confirmed"),
                "{text}"
            );
            assert!(
                text.contains('┬') && text.contains('┼') && text.contains('┴'),
                "{text}"
            );
            assert!(!text.contains("|---|"));
        }
    }
    #[test]
    fn command_picker_and_markdown_fit_small_panels_and_keep_navigation_clickable() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut app = App::new(store);
        app.current = Some(
            app.store
                .create("Panel", &app.store.default_root, &[])
                .unwrap(),
        );
        app.screen = crate::app::Screen::Workspace;
        app.ai.visible = true;
        app.ai.focused = true;
        app.ai.input = Input::new("/".into());
        app.ai.transcript =
            "# Finding\n\nA **confirmed** example.\n\n```java\nclass Main {}\n```".into();
        app.ai.model_label = "Local AI · model".into();
        for (width, height) in [(64, 23), (80, 24), (120, 35), (180, 45)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
            let buffer = terminal.backend().buffer();
            let text = buffer
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(text.contains("AI commands"));
            assert!(text.contains("/help"), "{width}x{height}: {text}");
            assert!(!text.contains("# Finding") && !text.contains("**confirmed**"));
            assert!(
                app.hits
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Ai(Command::Complete(_))))
            );
            assert!(app.hits.iter().any(|(_, a)| matches!(a, Action::Page(_))));
            let cursor = terminal.get_cursor_position().unwrap();
            assert!(app.ai.area.contains((cursor.x, cursor.y).into()));
        }
        app.ai.input = Input::new("宽".repeat(200));
        let mut terminal = Terminal::new(TestBackend::new(64, 23)).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &mut app)).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        assert!(app.ai.area.contains((cursor.x, cursor.y).into()));
    }
}
