//! Familiar host-navigation commands; filesystem data comes from the library API.
use super::session::Session;
use crate::command::output;
use anyhow::{Context, Result};
use clap::Parser;
use f1tool::filesystem::{self, Entry, Kind};
use std::{
    io::{self, IsTerminal},
    path::PathBuf,
};

pub const NAMES: &[&str] = &["clear", "ls", "pwd", "cd"];
#[derive(Parser)]
struct Plain {}
#[derive(Parser)]
struct Change {
    #[arg(value_name = "DIRECTORY", allow_hyphen_values = true)]
    path: Option<String>,
}
#[derive(Parser)]
#[command(disable_help_flag = true)]
struct List {
    #[arg(short = 'a', long, help = "Include hidden files, . and ..")]
    all: bool,
    #[arg(
        short = 'l',
        long,
        help = "Show permissions, links, numeric owner/group, size and modification time"
    )]
    long: bool,
    #[arg(
        short = 'h',
        long = "human-readable",
        help = "Use readable sizes with -l"
    )]
    human: bool,
    #[arg(short = '1', hide = true)]
    _one: bool,
    #[arg(long, action = clap::ArgAction::Help)]
    help: Option<bool>,
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,
}
fn parse<T: Parser>(session: &Session, words: &[String]) -> Result<Option<T>> {
    let result = T::command()
        .bin_name(&words[0])
        .color(super::theme::choice(session.colors()))
        .styles(super::theme::styles())
        .try_get_matches_from(words)
        .and_then(|m| T::from_arg_matches(&m));
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == clap::error::ErrorKind::DisplayHelp => {
            error.print()?;
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}
pub fn execute(session: &mut Session, words: &[String]) -> Result<()> {
    let options = session.output_options();
    match words[0].as_str() {
        "pwd" => {
            if parse::<Plain>(session, words)?.is_some() {
                output::value(&options, &std::env::current_dir()?.display().to_string())?;
            }
        }
        "clear" => {
            if parse::<Plain>(session, words)?.is_some()
                && !session.json
                && !session.copy
                && io::stdout().is_terminal()
                && std::env::var("TERM").map_or(true, |t| t != "dumb")
            {
                crossterm::execute!(
                    io::stdout(),
                    crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
                    crossterm::cursor::MoveTo(0, 0)
                )?;
            }
        }
        "cd" => {
            let Some(args) = parse::<Change>(session, words)? else {
                return Ok(());
            };
            let previous = args.path.as_deref() == Some("-");
            let destination = if previous {
                session
                    .previous_dir
                    .clone()
                    .context("cd: OLDPWD is not set")?
            } else {
                match args.path {
                    Some(path) => path.into(),
                    None => dirs::home_dir().context("Cannot determine home directory")?,
                }
            };
            let destination = filesystem::directory(&destination)?;
            let before = std::env::current_dir().ok();
            std::env::set_current_dir(&destination)
                .with_context(|| format!("Cannot enter {}", destination.display()))?;
            session.previous_dir = before;
            if previous || session.json {
                output::value(&options, &destination.display().to_string())?;
            }
        }
        "ls" => {
            let Some(args) = parse::<List>(session, words)? else {
                return Ok(());
            };
            let listings = filesystem::list(&args.paths, args.all, &session.workspace.cancel)?;
            if session.json {
                return output::value(&options, &listings);
            }
            let mut lines = vec![];
            for listing in &listings {
                if listings.len() > 1 && listing.directory {
                    if !lines.is_empty() {
                        lines.push(String::new());
                    }
                    lines.push(super::theme::paint(
                        session.colors(),
                        super::theme::ACCENT,
                        &format!("{}:", safe(&listing.path.display().to_string())),
                    ));
                }
                for entry in &listing.entries {
                    lines.push(render(entry, args.long, args.human, session.colors()));
                }
            }
            if !lines.is_empty() {
                output::text(&options, &lines.join("\n"))?;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
fn safe(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}
fn render(entry: &Entry, long: bool, human: bool, colors: bool) -> String {
    use super::theme;
    let executable = entry.mode.is_some_and(|m| m & 0o111 != 0);
    let color = match entry.kind {
        Kind::Directory => theme::ACCENT,
        Kind::Symlink => theme::PURPLE,
        _ if executable => theme::GREEN,
        _ => "",
    };
    let mut name = safe(&entry.name);
    if matches!(entry.kind, Kind::Directory) && !name.ends_with('/') {
        name.push('/');
    }
    if !color.is_empty() {
        name = theme::paint(colors, color, &name);
    }
    if long {
        if let Some(target) = &entry.target {
            name.push_str(&format!(" -> {}", safe(&target.display().to_string())));
        }
        let number = |v: Option<u64>| v.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
        let modified = entry
            .modified
            .map(|d| {
                d.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "-".into());
        format!(
            "{} {:>3} {:>5} {:>5} {:>8} {}  {}",
            permissions(entry),
            number(entry.links),
            number(entry.uid.map(u64::from)),
            number(entry.gid.map(u64::from)),
            size(entry.size, human),
            modified,
            name
        )
    } else {
        name
    }
}
fn size(bytes: u64, human: bool) -> String {
    if !human || bytes < 1024 {
        return bytes.to_string();
    }
    let mut value = bytes as f64;
    let mut suffix = "B";
    for unit in ["K", "M", "G", "T", "P", "E"] {
        value /= 1024.0;
        suffix = unit;
        if value < 1024.0 {
            break;
        }
    }
    format!("{value:.1}{suffix}")
}
fn permissions(entry: &Entry) -> String {
    let kind = match entry.kind {
        Kind::Directory => 'd',
        Kind::Symlink => 'l',
        Kind::File => '-',
        Kind::Other => '?',
    };
    let Some(mode) = entry.mode else {
        return format!("{kind}?????????");
    };
    let mut text = kind.to_string();
    for (shift, special, mark) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = mode >> shift;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(if mode & special != 0 {
            if bits & 1 != 0 {
                mark
            } else {
                mark.to_ascii_uppercase()
            }
        } else if bits & 1 != 0 {
            'x'
        } else {
            '-'
        });
    }
    text
}
