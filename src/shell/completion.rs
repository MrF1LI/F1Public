use super::session::Session;
use crate::command::Invocation;
use clap::CommandFactory;
use rustyline::{
    Context,
    completion::{Completer, FilenameCompleter, Pair},
    highlight::Highlighter,
    hint::Hinter,
    validate::Validator,
};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

pub struct Helper {
    files: FilenameCompleter,
    projects: Vec<String>,
    packages: Vec<String>,
    source: Option<PathBuf>,
    colored: bool,
    commands: Vec<String>,
}
impl Helper {
    pub fn new() -> Self {
        Self {
            files: FilenameCompleter::new(),
            projects: vec![],
            packages: vec![],
            source: None,
            colored: false,
            commands: Invocation::command()
                .get_subcommands()
                .map(|c| c.get_name().to_owned())
                .chain(
                    ["f1", "help", "?", "context", "back", "exit", "quit", "q"].map(str::to_owned),
                )
                .chain(super::local::NAMES.iter().map(|s| (*s).to_owned()))
                .collect(),
        }
    }
    pub fn update(&mut self, session: &Session) {
        self.colored = session.colors();
        self.projects = session
            .workspace
            .list()
            .map(|(p, _)| p.into_iter().map(|p| p.name).collect())
            .unwrap_or_default();
        let selected = session.selected().ok().flatten();
        self.packages = selected
            .as_ref()
            .map(|p| p.apks.iter().map(|a| a.package.clone()).collect())
            .unwrap_or_default();
        self.source = selected
            .as_ref()
            .and_then(|p| {
                session
                    .workspace
                    .application(p, session.package.as_deref())
                    .ok()
            })
            .map(|a| a.decompiler());
    }
    fn candidates(&self, words: &[String], fragment: &str) -> Vec<String> {
        if words
            .first()
            .is_some_and(|s| super::local::NAMES.contains(&s.as_str()))
        {
            return if fragment.starts_with('-') && words[0] == "ls" {
                ["--all", "--long", "--human-readable", "--help"]
                    .map(str::to_owned)
                    .into()
            } else {
                vec![]
            };
        }
        let mut root = Invocation::command();
        root.build();
        let mut node = &root;
        let mut pending = None;
        let mut args = words.iter().peekable();
        while let Some(word) = args.next() {
            if word == "f1" && node.get_name() == "f1" {
                continue;
            }
            if word.starts_with('-') {
                let key = word.split('=').next().unwrap_or(word);
                let arg = node.get_arguments().chain(root.get_arguments()).find(|a| {
                    a.get_long().is_some_and(|s| key == format!("--{s}"))
                        || a.get_short().is_some_and(|s| key == format!("-{s}"))
                });
                if let Some(arg) = arg
                    && arg.get_num_args().is_some_and(|n| n.takes_values())
                    && !word.contains('=')
                {
                    if args.peek().is_none() {
                        pending = Some(arg);
                        break;
                    }
                    args.next();
                }
                continue;
            }
            if let Some(child) = node.find_subcommand(word) {
                node = child;
            }
        }
        if let Some(arg) = pending {
            return match arg.get_id().as_str() {
                "project" => self.projects.clone(),
                "package" => self.packages.clone(),
                _ => arg
                    .get_possible_values()
                    .iter()
                    .filter(|v| !v.is_hide_set())
                    .map(|v| v.get_name().to_owned())
                    .collect(),
            };
        }
        if fragment.starts_with('-') {
            return node
                .get_arguments()
                .chain(root.get_arguments())
                .filter_map(|a| a.get_long().map(|s| format!("--{s}")))
                .collect();
        }
        let path: Vec<_> = words
            .iter()
            .map(String::as_str)
            .filter(|s| *s != "f1")
            .collect();
        if matches!(
            path.as_slice(),
            [
                "project",
                "open" | "use" | "show" | "rename" | "remove" | "upgrade"
            ]
        ) {
            return self.projects.clone();
        }
        if path == ["apk", "use"] {
            return self.packages.clone();
        }
        let mut values: Vec<_> = node
            .get_subcommands()
            .filter(|c| !c.is_hide_set())
            .map(|c| c.get_name().to_owned())
            .collect();
        if node.get_name() == "f1" {
            values.extend(["help", "?", "context", "back", "exit", "quit", "q"].map(str::to_owned));
            values.extend(super::local::NAMES.iter().map(|s| (*s).to_owned()));
        }
        values
    }
}
impl Completer for Helper {
    type Candidate = Pair;
    fn complete(
        &self,
        line: &str,
        pos: usize,
        ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let prefix = &line[..pos];
        let start = prefix
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace() || *c == ';')
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        let fragment = &prefix[start..];
        let words = super::split(prefix[..start].trim())
            .ok()
            .and_then(|mut parts| parts.pop());
        if let Some(words) = words {
            let mut values = self.candidates(&words, fragment);
            let source_command = words.iter().any(|w| w == "decompile" || w == "annotation");
            if source_command && let Some(root) = &self.source {
                let input = Path::new(fragment);
                let parent = input.parent().unwrap_or_else(|| Path::new(""));
                if !input.is_absolute()
                    && let Ok(entries) = f1tool::source::entries(root, &root.join(parent))
                {
                    values.extend(entries.into_iter().filter_map(|entry| {
                        entry.path.strip_prefix(root).ok().map(|p| {
                            format!("{}{}", p.display(), if entry.directory { "/" } else { "" })
                        })
                    }));
                }
            }
            values.retain(|v| v.starts_with(fragment));
            values.sort();
            values.dedup();
            if !values.is_empty() {
                return Ok((
                    start,
                    values
                        .into_iter()
                        .map(|v| Pair {
                            display: v.clone(),
                            replacement: shell_words::quote(&v).into_owned(),
                        })
                        .collect(),
                ));
            }
        }
        self.files.complete(line, pos, ctx)
    }
}
impl Hinter for Helper {
    type Hint = String;
}
impl Highlighter for Helper {
    fn highlight_prompt<'b, 's: 'b, 'p: 'b>(
        &'s self,
        prompt: &'p str,
        default: bool,
    ) -> Cow<'b, str> {
        if self.colored && default {
            Cow::Owned(super::theme::paint(true, "1;38;2;87;218;209", prompt))
        } else {
            Cow::Borrowed(prompt)
        }
    }
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if !self.colored {
            return Cow::Borrowed(line);
        }
        let start = line
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(line.len());
        let end = line[start..]
            .find(char::is_whitespace)
            .map(|i| start + i)
            .unwrap_or(line.len());
        let word = &line[start..end];
        if word.is_empty() {
            return Cow::Borrowed(line);
        }
        let color = if word.starts_with('-') {
            super::theme::BLUE
        } else if self.commands.iter().any(|s| s.starts_with(word)) {
            super::theme::ACCENT
        } else {
            super::theme::RED
        };
        Cow::Owned(format!(
            "{}{}{}",
            &line[..start],
            super::theme::paint(true, color, word),
            &line[end..]
        ))
    }
    fn highlight_char(
        &self,
        _line: &str,
        _pos: usize,
        _kind: rustyline::highlight::CmdKind,
    ) -> bool {
        self.colored
    }
}
impl Validator for Helper {}
impl rustyline::Helper for Helper {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_uses_the_shared_tree_and_quotes_project_names() {
        let mut helper = Helper::new();
        helper.projects = vec!["First Project".into()];
        assert!(helper.candidates(&[], "").contains(&"project".into()));
        assert!(
            helper
                .candidates(&["project".into()], "")
                .contains(&"create".into())
        );
        assert_eq!(
            helper.candidates(&["project".into(), "open".into()], ""),
            vec!["First Project"]
        );
        assert!(
            helper
                .candidates(
                    &["annotation".into(), "add".into(), "--category".into()],
                    ""
                )
                .contains(&"vulnerability".into())
        );
    }
}
