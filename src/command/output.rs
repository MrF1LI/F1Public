mod render;
mod style;
use super::Invocation;
use anyhow::Result;
use serde::Serialize;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
static ERROR_COLORS: AtomicBool = AtomicBool::new(false);
pub const ACCENT: &str = "38;2;87;218;209";
pub fn paint(enabled: bool, color: &str, value: &str) -> String {
    if enabled {
        format!("\x1b[{color}m{value}\x1b[0m")
    } else {
        value.into()
    }
}
pub fn colors(cli: &Invocation) -> bool {
    !cli.no_color
        && !cli.json
        && !cli.copy
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").map_or(true, |t| t != "dumb")
        && io::stdout().is_terminal()
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}
pub fn text(cli: &Invocation, text: &str) -> Result<()> {
    if cli.copy {
        f1tool::item_actions::copy(text)?;
        if !cli.quiet {
            eprintln!("Copied to clipboard");
        }
        return Ok(());
    }
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        out.write_all(b"\n")?;
    }
    Ok(())
}
pub fn value<T: Serialize>(cli: &Invocation, value: &T) -> Result<()> {
    let value = serde_json::to_value(value)?;
    if cli.json {
        return text(cli, &serde_json::to_string_pretty(&value)?);
    }
    let hint = match &cli.command {
        Some(super::Command::Show(
            super::ShowCommand::App(args) | super::ShowCommand::File(args),
        )) => args.field.as_deref(),
        _ => None,
    };
    text(cli, &render::human(&value, colors(cli), hint))
}
pub fn event<T: Serialize>(value: &T) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
pub fn stderr_colors(cli: &Invocation) -> bool {
    !cli.no_color
        && !cli.json
        && !cli.copy
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").map_or(true, |t| t != "dumb")
        && io::stderr().is_terminal()
}
/// Frontend presentation policy for errors raised before/after command dispatch.
pub fn configure(cli: &Invocation) {
    ERROR_COLORS.store(stderr_colors(cli), Ordering::Relaxed);
}
pub fn error_colors() -> bool {
    ERROR_COLORS.load(Ordering::Relaxed)
}
pub fn progress(cli: &Invocation, text: &str) {
    if !cli.quiet {
        let color = if text.to_ascii_lowercase().starts_with("warning:") {
            style::AMBER
        } else {
            ACCENT
        };
        eprintln!("{}", paint(stderr_colors(cli), color, &clean(text)));
    }
}
pub fn success(cli: &Invocation, message: &str) -> Result<()> {
    text(cli, &paint(colors(cli), style::GREEN, message))
}
pub fn source(
    cli: &Invocation,
    file: &f1tool::source::File,
    root: &std::path::Path,
    number: bool,
    start: usize,
    end: usize,
) -> Result<()> {
    let highlighted = f1tool::highlight::lines(&file.path, &file.code);
    let annotations = f1tool::annotations::Annotations::load(root, &file.path, &file.code);
    let mut out = String::new();
    for (i, line) in highlighted.iter().enumerate().take(end).skip(start) {
        if number {
            out.push_str(&format!("{:>6}  ", i + 1));
        }
        let painted = f1tool::annotations::paint(line, i, &annotations, None);
        append_line(&mut out, painted, colors(cli));
        out.push('\n');
    }
    text(cli, &out)
}

fn append_line(out: &mut String, line: ratatui::text::Line<'_>, colored: bool) {
    for span in line.spans {
        if colored {
            use ratatui::style::Color;
            if let Some(Color::Rgb(r, g, b)) = span.style.fg {
                out.push_str(&format!("\x1b[38;2;{r};{g};{b}m"));
            }
            if let Some(Color::Rgb(r, g, b)) = span.style.bg {
                out.push_str(&format!("\x1b[48;2;{r};{g};{b}m"));
            }
            if span
                .style
                .add_modifier
                .contains(ratatui::style::Modifier::UNDERLINED)
            {
                out.push_str("\x1b[4m");
            }
        }
        out.push_str(&span.content);
        if colored {
            out.push_str("\x1b[0m");
        }
    }
}
pub fn code(cli: &Invocation, path: &std::path::Path, code: &[String]) -> Result<()> {
    let mut out = String::new();
    for line in f1tool::highlight::lines(path, code) {
        append_line(&mut out, line, colors(cli));
        out.push('\n');
    }
    text(cli, &out)
}
