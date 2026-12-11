//! Width-aware table layout, preserving styled cells and all values in narrow panes.
use super::*;
use pulldown_cmark::Alignment;
use unicode_width::UnicodeWidthStr;

pub(super) struct Table {
    align: Vec<Alignment>,
    rows: Vec<Vec<Line<'static>>>,
    row: Vec<Line<'static>>,
}
impl Table {
    pub fn new(align: Vec<Alignment>) -> Self {
        Self {
            align,
            rows: vec![],
            row: vec![],
        }
    }
    pub fn cell(&mut self, spans: Vec<Span<'static>>) {
        self.row.push(Line::from(spans));
    }
    pub fn finish_row(&mut self) {
        if !self.row.is_empty() {
            self.rows.push(std::mem::take(&mut self.row));
        }
    }
    pub fn render(mut self, width: u16) -> Vec<Line<'static>> {
        self.finish_row();
        let count = self.align.len();
        if count == 0 || width == 0 {
            return vec![];
        }
        if usize::from(width) < count.saturating_mul(5) + 1 {
            return self.stacked(width);
        }
        let available = usize::from(width) - (count * 3 + 1);
        let mut sizes = (0..count)
            .map(|column| {
                self.rows
                    .iter()
                    .filter_map(|r| r.get(column))
                    .map(|line| {
                        let text = line
                            .spans
                            .iter()
                            .map(|s| s.content.as_ref())
                            .collect::<String>()
                            .replace('\t', "    ");
                        text.split('\n')
                            .map(UnicodeWidthStr::width)
                            .max()
                            .unwrap_or(0)
                    })
                    .max()
                    .unwrap_or(0)
                    .max(2)
                    .min(available)
            })
            .collect::<Vec<_>>();
        while sizes.iter().sum::<usize>() > available {
            let Some(index) = (0..count)
                .filter(|&i| sizes[i] > 2)
                .max_by_key(|&i| sizes[i])
            else {
                break;
            };
            sizes[index] -= 1;
        }
        let mut result = vec![rule(&sizes, '┌', '┬', '┐')];
        for (row_index, row) in self.rows.iter().enumerate() {
            let cells = (0..count)
                .map(|i| {
                    wrap(
                        vec![row.get(i).cloned().unwrap_or_default()],
                        sizes[i] as u16,
                    )
                })
                .collect::<Vec<_>>();
            for height in 0..cells.iter().map(Vec::len).max().unwrap_or(1) {
                let mut spans = vec![border("│")];
                for column in 0..count {
                    let line = cells[column].get(height).cloned().unwrap_or_default();
                    let padding = sizes[column].saturating_sub(line.width());
                    let left = match self.align[column] {
                        Alignment::Right => padding,
                        Alignment::Center => padding / 2,
                        _ => 0,
                    };
                    spans.push(Span::raw(" ".repeat(left + 1)));
                    spans.extend(line.spans);
                    spans.push(Span::raw(" ".repeat(padding - left + 1)));
                    spans.push(border("│"));
                }
                result.push(Line::from(spans));
            }
            if row_index + 1 < self.rows.len() {
                result.push(rule(&sizes, '├', '┼', '┤'));
            }
        }
        result.push(rule(&sizes, '└', '┴', '┘'));
        result
    }
    fn stacked(self, width: u16) -> Vec<Line<'static>> {
        let mut result = vec![];
        let Some(header) = self.rows.first() else {
            return result;
        };
        if self.rows.len() == 1 {
            return wrap(header.clone(), width);
        }
        for (index, row) in self.rows.iter().skip(1).enumerate() {
            result.extend(wrap(
                vec![Line::styled(
                    format!("Row {}", index + 1),
                    Style::default().fg(MUTED),
                )],
                width,
            ));
            for column in 0..self.align.len() {
                let mut spans = header.get(column).cloned().unwrap_or_default().spans;
                spans.push(Span::styled(": ", Style::default().fg(MUTED)));
                spans.extend(row.get(column).cloned().unwrap_or_default().spans);
                result.extend(wrap(vec![Line::from(spans)], width));
            }
            result.push(Line::default());
        }
        result
    }
}
fn border(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::default().fg(MUTED))
}
fn rule(sizes: &[usize], left: char, middle: char, right: char) -> Line<'static> {
    Line::from(border(format!(
        "{left}{}{right}",
        sizes
            .iter()
            .map(|s| "─".repeat(s + 2))
            .collect::<Vec<_>>()
            .join(&middle.to_string())
    )))
}
