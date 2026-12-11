//! Shared cursor-anchored suggestion list for code editors.
use crate::{
    completion::Suggestions,
    ui::{ACCENT, BG, MUTED, SELECTED, TEXT, panel},
};
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
pub(crate) fn draw(
    f: &mut Frame,
    suggestions: &Suggestions,
    editor: Rect,
    cursor: (u16, u16),
) -> Vec<(Rect, usize)> {
    let editor = editor.intersection(f.area());
    if editor.width < 10 || editor.height < 3 {
        return vec![];
    }
    let width = editor.width.min(64);
    let y = cursor.1.clamp(editor.y, editor.bottom().saturating_sub(1));
    let below = editor.bottom().saturating_sub(y + 1);
    let above = y.saturating_sub(editor.y);
    let height = ((suggestions.items.len() + 2) as u16)
        .min(8)
        .min(below.max(above));
    if height == 0 {
        return vec![];
    }
    let area = Rect::new(
        cursor.0.clamp(editor.x, editor.right() - width),
        if below >= height {
            y + 1
        } else {
            y.saturating_sub(height)
        },
        width,
        height,
    );
    f.render_widget(Clear, area);
    let inner = if height >= 3 {
        f.render_widget(panel("Suggestions", true), area);
        area.inner(Margin::new(1, 1))
    } else {
        f.render_widget(
            ratatui::widgets::Block::default().style(Style::default().bg(BG)),
            area,
        );
        area
    };
    let first = suggestions
        .selected
        .saturating_sub(inner.height.saturating_sub(1) as usize);
    suggestions
        .items
        .iter()
        .enumerate()
        .skip(first)
        .take(inner.height as usize)
        .enumerate()
        .map(|(offset, (index, c))| {
            let row = Rect::new(inner.x, inner.y + offset as u16, inner.width, 1);
            let selected = index == suggestions.selected;
            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(
                        format!("{}  ", c.label),
                        Style::default().fg(if selected { ACCENT } else { TEXT }),
                    ),
                    Span::styled(c.detail.clone(), Style::default().fg(MUTED)),
                ]))
                .style(Style::default().bg(if selected { SELECTED } else { BG })),
                row,
            );
            (row, index)
        })
        .collect()
}
