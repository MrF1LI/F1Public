//! Interactive frontend. It shares the command language, never invokes the CLI adapter.
mod banner;
mod completion;
mod local;
mod session;
mod theme;
use crate::command::{self, Command, Invocation};
use anyhow::{Result, ensure};
use rustyline::{
    ColorMode, CompletionType, Config, Editor, error::ReadlineError, history::DefaultHistory,
};
use session::{Flow, Session};
use std::io::{self, IsTerminal};

pub fn launch(options: Invocation) -> Result<()> {
    let (history, commands) = match &options.command {
        Some(Command::Shell(args)) => (args.history, args.commands.clone()),
        _ => (false, vec![]),
    };
    let interactive =
        commands.is_empty() && io::stdin().is_terminal() && io::stdout().is_terminal();
    let mut session = Session::new(&options)?;
    if !commands.is_empty() {
        for line in commands {
            if run_line(&mut session, &line)? {
                break;
            }
        }
        return Ok(());
    }
    if !interactive {
        loop {
            let mut line = String::new();
            if io::stdin().read_line(&mut line)? == 0 {
                break;
            }
            if run_line(&mut session, &line)? {
                break;
            }
        }
        return Ok(());
    }
    let config = Config::builder()
        .max_history_size(1000)?
        .history_ignore_dups(true)?
        .history_ignore_space(true)
        .completion_type(CompletionType::List)
        .color_mode(if !session.colors() {
            ColorMode::Disabled
        } else {
            ColorMode::Enabled
        })
        .build();
    let mut editor = Editor::<completion::Helper, DefaultHistory>::with_config(config.clone())?;
    editor.set_helper(Some(completion::Helper::new()));
    let history_path = session
        .workspace
        .store
        .index
        .with_file_name("shell-history");
    if history
        && history_path.exists()
        && let Err(error) = editor.load_history(&history_path)
    {
        eprintln!("warning: history could not be loaded: {error}");
    }
    if !options.quiet && !options.json && !options.copy {
        banner::show(session.colors())?;
    }
    if !options.quiet {
        eprintln!(
            "F1 command shell. Type help or ?; project open NAME selects a project; exit leaves."
        );
    }
    loop {
        command::run::reset(&session.workspace.cancel);
        let prompt = session.prompt();
        if let Some(helper) = editor.helper_mut() {
            helper.update(&session);
        }
        match editor.readline(&prompt) {
            Ok(line) => {
                editor.add_history_entry(line.as_str())?;
                // Rustyline owns SIGINT while its Editor exists. Drop it between
                // reads so running API operations (and a nested TUI) use the host's
                // cancellation handler. Preserve history across editor instances.
                let history_state = std::mem::take(editor.history_mut());
                drop(editor);
                let result = run_line(&mut session, &line);
                editor = Editor::with_history(config.clone(), history_state)?;
                editor.set_helper(Some(completion::Helper::new()));
                if history {
                    // Append under a process lock; concurrent shells keep each other's entries.
                    let saved = (|| -> Result<()> {
                        let _lock =
                            f1tool::locking::Guard::acquire(&history_path.with_extension("lock"))?;
                        editor.append_history(&history_path)?;
                        Ok(())
                    })();
                    if let Err(error) = saved {
                        eprintln!("warning: history could not be saved: {error:#}");
                    }
                }
                match result {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) if command::broken_pipe(&error) => return Ok(()),
                    Err(error) => {
                        command::report_error(&error);
                    }
                }
            }
            Err(ReadlineError::Interrupted) => {
                command::run::reset(&session.workspace.cancel);
            }
            Err(ReadlineError::Eof) => break,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
fn run_line(session: &mut Session, line: &str) -> Result<bool> {
    for mut words in split(line)? {
        if words.first().is_some_and(|w| w == "f1") {
            words.remove(0);
        }
        if matches!(session.execute(words)?, Flow::Exit) {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Split unquoted semicolons; shell-words handles arguments/quotes without shell execution.
fn split(line: &str) -> Result<Vec<Vec<String>>> {
    let mut quote = None;
    let mut escape = false;
    let mut start = 0;
    let mut parts = vec![];
    for (i, ch) in line.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '#' && (i == 0 || line[..i].ends_with(char::is_whitespace)) {
            break;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            continue;
        }
        ensure!(
            ch != '|' && ch != '&' && ch != '>' && ch != '<',
            "Shell operators/pipes run in your host terminal; quote literal characters in F1 commands"
        );
        if ch == ';' {
            parts.push(shell_words::split(&line[start..i])?);
            start = i + 1;
        }
    }
    parts.push(shell_words::split(&line[start..])?);
    Ok(parts)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arguments_and_chains_preserve_literals() {
        assert_eq!(
            split("search 'a;b'; search \"a b\"").unwrap(),
            vec![vec!["search", "a;b"], vec!["search", "a b"]]
        );
        assert_eq!(split(r"search a\;b").unwrap(), vec![vec!["search", "a;b"]]);
        assert_eq!(
            split("search '$(touch /tmp/never)'").unwrap()[0][1],
            "$(touch /tmp/never)"
        );
        assert!(split("project list; search 'unterminated").is_err());
        assert!(split("project list | sh").is_err());
    }
}
