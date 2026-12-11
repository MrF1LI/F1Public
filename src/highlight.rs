use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use std::{path::Path, sync::OnceLock};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, ThemeSet},
    parsing::SyntaxSet,
};
use unicode_width::UnicodeWidthChar;

pub fn lines(path: &Path, code: &[String]) -> Vec<Line<'static>> {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let syntaxes = SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines);
    let themes = THEMES.get_or_init(ThemeSet::load_defaults);
    let syntax = syntaxes
        .find_syntax_for_file(path)
        .ok()
        .flatten()
        .unwrap_or_else(|| syntaxes.find_syntax_plain_text());
    let mut highlighter = HighlightLines::new(syntax, &themes.themes["base16-ocean.dark"]);
    code.iter()
        .map(|line| {
            let text = format!("{line}\n");
            match highlighter.highlight_line(&text, syntaxes) {
                Ok(tokens) => Line::from(
                    tokens
                        .into_iter()
                        .filter_map(|(token, text)| {
                            let text = text.trim_end_matches('\n');
                            if text.is_empty() {
                                return None;
                            }
                            let c = token.foreground;
                            let mut style = Style::default().fg(Color::Rgb(c.r, c.g, c.b));
                            if token.font_style.contains(FontStyle::BOLD) {
                                style = style.add_modifier(Modifier::BOLD);
                            }
                            if token.font_style.contains(FontStyle::ITALIC) {
                                style = style.add_modifier(Modifier::ITALIC);
                            }
                            if token.font_style.contains(FontStyle::UNDERLINE) {
                                style = style.add_modifier(Modifier::UNDERLINED);
                            }
                            Some(Span::styled(text.to_owned(), style))
                        })
                        .collect::<Vec<_>>(),
                ),
                Err(_) => Line::from(line.clone()),
            }
        })
        .collect()
}
pub fn clip(line: &Line<'_>, mut columns: usize) -> Vec<Span<'static>> {
    let mut output = vec![];
    for span in &line.spans {
        let mut text = String::new();
        for c in span.content.chars() {
            let width = c.width().unwrap_or(0);
            if columns > 0 {
                columns = columns.saturating_sub(width);
            } else {
                text.push(c);
            }
        }
        if !text.is_empty() {
            output.push(Span::styled(text, span.style));
        }
    }
    output
}
pub fn mark(line: &Line<'_>, query: &str) -> Line<'static> {
    let text = line
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<String>();
    let matches = crate::search::ranges(&text, query);
    let mut offset = 0;
    let mut spans = vec![];
    for span in &line.spans {
        let end = offset + span.content.len();
        let mut cuts = vec![0, span.content.len()];
        for range in &matches {
            if range.start < end && range.end > offset {
                cuts.push(range.start.max(offset) - offset);
                cuts.push(range.end.min(end) - offset);
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let start = offset + pair[0];
            let style = if matches.iter().any(|range| range.contains(&start)) {
                span.style
                    .fg(Color::Rgb(15, 19, 27))
                    .bg(Color::Rgb(87, 218, 209))
            } else {
                span.style
            };
            spans.push(Span::styled(
                span.content[pair[0]..pair[1]].to_owned(),
                style,
            ));
        }
        offset = end;
    }
    Line::from(spans)
}
/// Overlay a character range without discarding syntax or annotation styles.
pub fn range(line: &Line<'_>, start: usize, end: usize, overlay: Style) -> Line<'static> {
    let mut offset = 0;
    let mut spans = Vec::new();
    for span in &line.spans {
        let mut text = String::new();
        let mut previous = None;
        for c in span.content.chars() {
            let style = if (start..end).contains(&offset) {
                span.style.patch(overlay)
            } else {
                span.style
            };
            if previous.is_some_and(|p| p != style) {
                spans.push(Span::styled(std::mem::take(&mut text), previous.unwrap()));
            }
            previous = Some(style);
            text.push(c);
            offset += 1;
        }
        if let Some(style) = previous {
            spans.push(Span::styled(text, style));
        }
    }
    Line::from(spans)
}
/// A small style overlay shared by script editors. Matching uses the original source;
/// rendering columns account for the editors' four-space tab expansion.
pub struct BracketHighlight {
    positions: [(usize, usize); 2],
}
impl BracketHighlight {
    pub fn new(source: &str, cursor: usize, syntax: crate::code_edit::Syntax) -> Option<Self> {
        let pair = crate::code_edit::matching_pair(source, cursor, syntax)?;
        let positions = pair.map(|offset| {
            let before = &source[..offset];
            let line = before.bytes().filter(|c| *c == b'\n').count();
            let column = before
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            (line, column)
        });
        Some(Self { positions })
    }
    pub fn paint(&self, line: &Line<'_>, number: usize) -> Line<'static> {
        let mut painted = Line::from(
            line.spans
                .iter()
                .map(|span| Span::styled(span.content.to_string(), line.style.patch(span.style)))
                .collect::<Vec<_>>(),
        );
        for (row, column) in self.positions {
            if row == number {
                painted = range(
                    &painted,
                    column,
                    column + 1,
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                );
            }
        }
        painted.alignment = line.alignment;
        painted
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_highlights_cross_syntax_spans_and_unicode() {
        let line = Line::from(vec![
            Span::raw("Bank"),
            Span::styled("App İ", Style::default().fg(Color::Red)),
        ]);
        let marked = mark(&line, "bankapp");
        assert_eq!(
            marked
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>(),
            "BankApp İ"
        );
        assert!(marked.spans[0].style.bg.is_some());
        assert!(marked.spans[1].style.bg.is_some());
        assert_eq!(crate::search::column("中BankApp", "bank"), Some(2));
        let marked = mark(&line, "i");
        assert!(
            marked
                .spans
                .iter()
                .any(|s| s.content == "İ" && s.style.bg.is_some())
        );
    }
    #[test]
    fn java_and_xml_have_cached_colors_and_preserve_text() {
        for (name, text) in [
            (
                "MainActivity.java",
                "public class MainActivity { String name = \"BankApp\"; // comment\n}",
            ),
            (
                "AndroidManifest.xml",
                "<manifest package=\"com.example\"><application /></manifest>",
            ),
        ] {
            let code: Vec<_> = text.lines().map(str::to_owned).collect();
            let highlighted = lines(Path::new(name), &code);
            assert_eq!(highlighted.len(), code.len());
            assert_eq!(
                highlighted[0]
                    .spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>(),
                code[0]
            );
            let colors: std::collections::HashSet<_> =
                highlighted[0].spans.iter().map(|s| s.style.fg).collect();
            assert!(colors.len() > 1, "No highlighting for {name}");
            let visible = clip(&highlighted[0], 4)
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>();
            assert_eq!(visible, code[0].chars().skip(4).collect::<String>());
            assert!(highlighted[0].spans.iter().all(|s| s.style.bg.is_none()));
        }
    }
}

#[cfg(test)]
mod bracket_tests {
    use super::*;
    #[test]
    fn yellow_pair_overlay_accounts_for_tabs_and_unicode_preserves_other_styles() {
        let source = "λ\t{\n\t中}";
        let pair = BracketHighlight::new(
            source,
            source.find('{').unwrap(),
            crate::code_edit::Syntax::JavaScript,
        )
        .unwrap();
        let background = Color::Rgb(20, 40, 60);
        for (number, text, column) in [(0, "λ    {", 5), (1, "    中}", 5)] {
            let line = Line::styled(text, Style::default().fg(Color::Blue).bg(background));
            let painted = pair.paint(&line, number);
            let chars: Vec<_> = painted
                .spans
                .iter()
                .flat_map(|span| span.content.chars().map(move |c| (c, span.style)))
                .collect();
            assert_eq!(chars[column].1.fg, Some(Color::Yellow));
            assert_eq!(chars[column].1.bg, Some(background));
            assert!(chars[column].1.add_modifier.contains(Modifier::BOLD));
            assert!(
                chars
                    .iter()
                    .enumerate()
                    .all(|(index, (_, style))| index == column || style.fg == Some(Color::Blue))
            );
        }
    }
}
