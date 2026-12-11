//! Presentation only: CommonMark is rendered as terminal spans, never interpreted as commands.
mod tables;
use crate::ui::{ACCENT, MUTED, TEXT};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use std::{
    hash::{Hash, Hasher},
    path::Path,
};

#[derive(Default)]
pub(crate) struct Cache {
    key: Option<(u64, u16)>,
    pub lines: Vec<Line<'static>>,
}
impl Cache {
    pub fn update(&mut self, source: &str, width: u16) {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut hash);
        let key = (hash.finish(), width);
        if self.key != Some(key) {
            self.lines = render(source, width);
            self.key = Some(key);
        }
    }
}
struct Renderer {
    lines: Vec<Line<'static>>,
    spans: Vec<Span<'static>>,
    styles: Vec<Style>,
    lists: Vec<Option<u64>>,
    code: Option<(String, String)>,
    table: Option<tables::Table>,
}
impl Renderer {
    fn style(&self) -> Style {
        self.styles
            .last()
            .copied()
            .unwrap_or_else(|| Style::default().fg(TEXT))
    }
    fn text(&mut self, text: impl Into<String>) {
        self.spans.push(Span::styled(text.into(), self.style()));
    }
    fn line(&mut self) {
        self.lines.push(Line::from(std::mem::take(&mut self.spans)));
    }
    fn gap(&mut self) {
        if !self.spans.is_empty() {
            self.line();
        }
        if self.lines.last().is_some_and(|l| !l.spans.is_empty()) {
            self.line();
        }
    }
    fn code(&mut self) {
        if let Some((language, text)) = self.code.take() {
            let extension = match language.as_str() {
                "java" | "kotlin" | "kt" => "java",
                "js" | "javascript" | "frida" => "js",
                "python" | "py" => "py",
                "bash" | "sh" | "shell" | "adb" => "sh",
                "xml" | "html" => "xml",
                "json" => "json",
                "rust" | "rs" => "rs",
                _ => "txt",
            };
            let code = text
                .trim_end_matches('\n')
                .split('\n')
                .map(|s| s.replace('\t', "    "))
                .collect::<Vec<_>>();
            self.lines.extend(crate::highlight::lines(
                Path::new(&format!("code.{extension}")),
                &code,
            ));
            self.gap();
        }
    }
}
pub(crate) fn render(source: &str, width: u16) -> Vec<Line<'static>> {
    let mut out = Renderer {
        lines: vec![],
        spans: vec![],
        styles: vec![],
        lists: vec![],
        code: None,
        table: None,
    };
    for event in Parser::new_ext(
        source,
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES,
    ) {
        if let Some((_, text)) = &mut out.code {
            if let Event::Text(value) = &event {
                text.push_str(value);
                continue;
            }
            if matches!(event, Event::End(TagEnd::CodeBlock)) {
                out.code();
                continue;
            }
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { .. } => {
                    out.gap();
                    out.styles
                        .push(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
                }
                Tag::Strong => out.styles.push(out.style().add_modifier(Modifier::BOLD)),
                Tag::Emphasis => out.styles.push(out.style().add_modifier(Modifier::ITALIC)),
                Tag::Strikethrough => out
                    .styles
                    .push(out.style().add_modifier(Modifier::CROSSED_OUT)),
                Tag::Link { .. } => out.styles.push(
                    out.style()
                        .fg(Color::Rgb(125, 175, 245))
                        .add_modifier(Modifier::UNDERLINED),
                ),
                Tag::CodeBlock(kind) => {
                    out.gap();
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => {
                            info.split_whitespace().next().unwrap_or("").to_owned()
                        }
                        _ => String::new(),
                    };
                    out.lines.push(Line::styled(
                        format!(
                            "┄ {}",
                            if language.is_empty() {
                                "code"
                            } else {
                                &language
                            }
                        ),
                        Style::default().fg(MUTED),
                    ));
                    out.code = Some((language, String::new()));
                }
                Tag::List(start) => {
                    if !out.spans.is_empty() {
                        out.line();
                    }
                    out.lists.push(start);
                }
                Tag::Item => {
                    if !out.spans.is_empty() {
                        out.line();
                    }
                    let indent = "  ".repeat(out.lists.len().saturating_sub(1));
                    let prefix = if let Some(Some(number)) = out.lists.last_mut() {
                        let prefix = format!("{number}. ");
                        *number += 1;
                        prefix
                    } else {
                        "• ".into()
                    };
                    out.text(format!("{indent}{prefix}"));
                }
                Tag::BlockQuote(_) => {
                    out.gap();
                    out.text("│ ");
                }
                Tag::Table(align) => {
                    out.gap();
                    out.table = Some(tables::Table::new(align));
                }
                Tag::TableHead => out
                    .styles
                    .push(out.style().fg(ACCENT).add_modifier(Modifier::BOLD)),
                _ => (),
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    out.line();
                    out.styles.pop();
                    out.gap();
                }
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    out.styles.pop();
                }
                TagEnd::Paragraph => {
                    if out.lists.is_empty() {
                        out.gap();
                    } else {
                        out.line();
                    }
                }
                TagEnd::Item => {
                    if !out.spans.is_empty() {
                        out.line();
                    }
                }
                TagEnd::List(_) => {
                    out.lists.pop();
                    if out.lists.is_empty() {
                        out.gap();
                    }
                }
                TagEnd::TableCell => {
                    if let Some(table) = &mut out.table {
                        table.cell(std::mem::take(&mut out.spans));
                    }
                }
                TagEnd::TableRow => {
                    if let Some(table) = &mut out.table {
                        table.finish_row();
                    }
                }
                TagEnd::TableHead => {
                    if let Some(table) = &mut out.table {
                        table.finish_row();
                    }
                    out.styles.pop();
                }
                TagEnd::Table => {
                    if let Some(table) = out.table.take() {
                        out.lines.extend(table.render(width));
                    }
                    out.gap();
                }
                TagEnd::BlockQuote(_) => out.gap(),
                _ => (),
            },
            Event::Text(text) => out.text(text.into_string()),
            Event::Code(text) => out.spans.push(Span::styled(
                text.into_string(),
                out.style().fg(Color::Rgb(222, 180, 120)),
            )),
            Event::InlineHtml(text)
                if out.table.is_some()
                    && matches!(
                        text.trim().to_ascii_lowercase().as_str(),
                        "<br>" | "<br/>" | "<br />"
                    ) =>
            {
                out.text("\n")
            }
            Event::Html(text) | Event::InlineHtml(text) => out.text(text.into_string()),
            Event::SoftBreak => out.text(" "),
            Event::HardBreak => out.line(),
            Event::Rule => {
                out.gap();
                out.lines.push(Line::styled(
                    "─".repeat(width.min(40) as usize),
                    Style::default().fg(MUTED),
                ));
            }
            Event::TaskListMarker(done) => out.text(if done { "☑ " } else { "☐ " }),
            _ => (),
        }
    }
    out.code();
    if !out.spans.is_empty() {
        out.line();
    }
    wrap(out.lines, width)
}
pub(crate) fn wrap(lines: Vec<Line<'static>>, width: u16) -> Vec<Line<'static>> {
    let mut result = vec![];
    for line in lines {
        let mut spans = vec![];
        let mut used = 0;
        for span in line.spans {
            let clean = span
                .content
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .collect::<String>()
                .replace('\t', "    ");
            let mut text = String::new();
            for (index, part) in clean.split('\n').enumerate() {
                if index > 0 {
                    if !text.is_empty() {
                        spans.push(Span::styled(std::mem::take(&mut text), span.style));
                    }
                    result.push(Line::from(std::mem::take(&mut spans)));
                    used = 0;
                }
                for grapheme in Span::raw(part).styled_graphemes(span.style) {
                    let cells = unicode_width::UnicodeWidthStr::width(grapheme.symbol);
                    if used + cells > width.max(1) as usize && used > 0 {
                        if !text.is_empty() {
                            spans.push(Span::styled(std::mem::take(&mut text), span.style));
                        }
                        result.push(Line::from(std::mem::take(&mut spans)));
                        used = 0;
                    }
                    text.push_str(grapheme.symbol);
                    used += cells;
                }
            }
            if !text.is_empty() {
                spans.push(Span::styled(text, span.style));
            }
        }
        result.push(Line::from(spans));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(lines: &[Line<'_>]) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    #[test]
    fn markdown_formats_text_and_streaming_code_without_executing_html_or_escapes() {
        let source = "# Findings\n\nA **bold** issue with `Cipher`.\n\n- first\n- second\n\n```java\npublic class Main {\n  String key = \"value\";\n";
        let lines = render(source, 80);
        let plain = text(&lines);
        assert!(plain.contains("Findings") && !plain.contains("# Findings"));
        assert!(plain.contains("bold") && !plain.contains("**"));
        assert!(plain.contains("• first") && plain.contains("• second"));
        assert!(plain.contains("public class Main") && !plain.contains("```"));
        assert!(
            lines.iter().flat_map(|l| &l.spans).any(
                |s| s.content.contains("bold") && s.style.add_modifier.contains(Modifier::BOLD)
            )
        );
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .any(|s| s.content.contains("public") && s.style.fg != Some(TEXT))
        );
        let unsafe_text = render("<script>alert('hi')</script>\n\n\u{1b}[31mhello", 80);
        assert!(text(&unsafe_text).contains("<script>"));
        assert!(!text(&unsafe_text).contains('\u{1b}'));
    }
    #[test]
    fn cache_reflows_unicode_and_preserves_table_and_task_content() {
        let mut cache = Cache::default();
        let source = "| Name | Value |\n|---|---|\n| API | /test |\n\n- [x] Done\n\n宽度 e\u{301} repeated words repeated words";
        cache.update(source, 20);
        assert!(text(&cache.lines).contains("API") && text(&cache.lines).contains("☑"));
        let narrow = cache.lines.len();
        assert!(cache.lines.iter().all(|l| l.width() <= 20));
        cache.update(source, 80);
        assert!(cache.lines.len() < narrow);
        cache.update("replacement", 80);
        assert_eq!(text(&cache.lines), "replacement\n");
    }
    #[test]
    fn tables_align_wrap_and_preserve_styles_and_unicode() {
        let source = "| Name | Count | State |\n|:---|---:|:---:|\n| **API** | 7 | `safe` |\n| e\u{301}宽 | 120 | testing 👩‍💻 |\n";
        let lines = render(source, 42);
        let plain = text(&lines);
        assert!(plain.contains('┬') && plain.contains('┼') && plain.contains('┴'));
        let rows = plain
            .lines()
            .filter(|l| l.starts_with('│'))
            .collect::<Vec<_>>();
        assert!(
            rows.iter()
                .all(|r| unicode_width::UnicodeWidthStr::width(*r) == lines[0].width())
        );
        assert!(plain.contains("  7 │") && plain.contains("120 │"));
        assert!(plain.contains("e\u{301}宽") && plain.contains("👩‍💻"));
        assert!(lines.iter().flat_map(|l| &l.spans).any(|s| s.content.contains("API") && s.style.add_modifier.contains(Modifier::BOLD)));
        let long = render(
            "| Key | Value |\n|---|---|\n| A | abcdefghijklmnopqrstuvwxyz |\n",
            18,
        );
        assert!(long.iter().all(|l| l.width() <= 18));
        for part in ["abcde", "fghij", "klmno", "pqrst", "uvwxy"] {
            // Read the value column through wrapped rows, without border padding.
            let values = text(&long)
                .lines()
                .filter(|l| l.starts_with('│'))
                .skip(1)
                .filter_map(|l| l.split('│').nth(2))
                .map(str::trim)
                .collect::<String>();
            assert!(values.contains(part), "{values}");
        }
    }
    #[test]
    fn tables_reflow_as_labeled_values_in_narrow_panels_and_stream_updates() {
        let source =
            "| Key | Value |\n|---|---|\n| API | **confirmed** |\n| B | first<br>second |\n";
        let mut cache = Cache::default();
        cache.update(source, 80);
        assert!(text(&cache.lines).contains("│ API"));
        cache.update(source, 10);
        assert!(text(&cache.lines).contains("Row 1"));
        assert!(cache.lines.iter().all(|l| l.width() <= 10));
        let compact = text(&cache.lines).replace('\n', "");
        assert!(compact.contains("confirmed") && compact.contains("firstsecond"));
        cache.update(&format!("{source}| C | streaming"), 80);
        assert!(text(&cache.lines).contains("streaming"));
        let emoji = wrap(vec![Line::raw("👩‍💻👩‍💻e\u{301}e\u{301}")], 2);
        assert_eq!(text(&emoji), "👩‍💻\n👩‍💻\ne\u{301}e\u{301}");
    }
}
