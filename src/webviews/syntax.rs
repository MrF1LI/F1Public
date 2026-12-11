//! Type resolution for framework WebViews and project subclasses, without executing code.
use crate::code_syntax::{Token, lex};
use std::collections::{BTreeMap, BTreeSet};
pub(super) const FRAMEWORK: &str = "android.webkit.WebView";
pub(super) fn identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}
pub(super) fn qualified(tokens: &[Token], start: usize) -> (String, usize) {
    let mut end = start;
    if tokens.get(end).is_none_or(|t| !identifier(&t.text)) {
        return (String::new(), start);
    }
    end += 1;
    while end + 1 < tokens.len() && tokens[end].text == "." && identifier(&tokens[end + 1].text) {
        end += 2
    }
    (
        tokens[start..end].iter().map(|t| t.text.as_str()).collect(),
        end,
    )
}
#[derive(Default)]
pub(super) struct Context {
    pub package: String,
    pub imports: BTreeMap<String, String>,
    wildcards: Vec<String>,
    pub classes: Vec<Class>,
}
pub(super) struct Class {
    pub name: String,
    pub parent: Option<String>,
    pub start: usize,
    pub end: usize,
}
impl Context {
    pub fn parse(tokens: &[Token]) -> Self {
        let mut context = Self::default();
        let mut i = 0;
        while i < tokens.len() {
            if tokens[i].text == "package" {
                let (name, end) = qualified(tokens, i + 1);
                context.package = name;
                i = end;
                continue;
            }
            if tokens[i].text == "import" {
                let start =
                    i + 1 + usize::from(tokens.get(i + 1).is_some_and(|t| t.text == "static"));
                let (name, mut end) = qualified(tokens, start);
                if tokens.get(end).is_some_and(|t| t.text == ".")
                    && tokens.get(end + 1).is_some_and(|t| t.text == "*")
                {
                    context.wildcards.push(name);
                    end += 2;
                } else {
                    let alias = if tokens.get(end).is_some_and(|t| t.text == "as") {
                        end += 2;
                        tokens
                            .get(end - 1)
                            .map(|t| t.text.clone())
                            .unwrap_or_default()
                    } else {
                        name.rsplit('.').next().unwrap_or("").into()
                    };
                    context.imports.insert(alias, name);
                }
                i = end;
                continue;
            }
            i += 1;
        }
        for i in 0..tokens.len().saturating_sub(1) {
            if !matches!(tokens[i].text.as_str(), "class" | "interface" | "object")
                || !identifier(&tokens[i + 1].text)
                || i > 0 && tokens[i - 1].text == "."
            {
                continue;
            }
            let end_header = (i + 2..tokens.len())
                .find(|&j| tokens[j].text == "{")
                .unwrap_or(tokens.len());
            let end = matching(tokens, end_header, "{", "}").unwrap_or(tokens.len());
            let parent = (i + 2..end_header)
                .find(|&j| {
                    tokens[j].text == "extends"
                        || tokens[j].text == ":" && paren_depth(&tokens[i + 2..j]) == 0
                })
                .map(|j| qualified(tokens, j + 1).0)
                .filter(|s| !s.is_empty());
            let short = &tokens[i + 1].text;
            let outer = context
                .classes
                .iter()
                .rev()
                .find(|c| c.start < i && c.end > i);
            let name = if let Some(outer) = outer {
                format!("{}.{}", outer.name, short)
            } else if context.package.is_empty() {
                short.clone()
            } else {
                format!("{}.{}", context.package, short)
            };
            context.classes.push(Class {
                name,
                parent,
                start: i,
                end,
            });
        }
        context
    }
    pub fn resolve(&self, name: &str, classes: &BTreeSet<String>) -> String {
        if let Some(c) = self
            .classes
            .iter()
            .find(|c| c.name.rsplit('.').next() == Some(name))
        {
            return c.name.clone();
        }
        let (first, tail) = name
            .split_once('.')
            .map(|(a, b)| (a, format!(".{b}")))
            .unwrap_or((name, String::new()));
        if let Some(import) = self.imports.get(first) {
            return format!("{import}{tail}");
        }
        let local = if self.package.is_empty() {
            name.into()
        } else {
            format!("{}.{name}", self.package)
        };
        if classes.contains(&local) {
            return local;
        }
        if name.contains('.') {
            return name.into();
        }
        if self.package == "android.webkit" && name == "WebView" {
            return FRAMEWORK.into();
        }
        let candidates = self
            .wildcards
            .iter()
            .map(|p| format!("{p}.{name}"))
            .filter(|s| classes.contains(s) || s == FRAMEWORK)
            .collect::<Vec<_>>();
        if candidates.len() == 1 {
            return candidates[0].clone();
        }
        local
    }
    pub fn owner(&self, at: usize) -> String {
        self.classes
            .iter()
            .rev()
            .find(|c| c.start <= at && c.end >= at)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| self.package.clone())
    }
}
fn paren_depth(tokens: &[Token]) -> isize {
    tokens.iter().fold(0, |d, t| {
        d + match t.text.as_str() {
            "(" => 1,
            ")" => -1,
            _ => 0,
        }
    })
}
pub(super) fn matching(tokens: &[Token], start: usize, open: &str, close: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        if t.text == open {
            depth += 1
        }
        if t.text == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}
pub(super) fn parse(code: &str) -> (Vec<Token>, Context) {
    let tokens = lex(code);
    let context = Context::parse(&tokens);
    (tokens, context)
}
