//! Typed delimiter edits shared by script editors. Paste and ordinary fields stay literal.
use crossterm::event::KeyCode;
use std::ops::Range;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    JavaScript,
    Python,
    Shell,
}
#[derive(Default)]
pub(crate) struct Context {
    pub quote: Option<char>,
    pub comment: bool,
    pub escaped: bool,
}
pub(crate) fn context(source: &str, syntax: Syntax) -> Context {
    scan(source, syntax, |_, _| {})
}
fn scan(source: &str, syntax: Syntax, mut code: impl FnMut(usize, char)) -> Context {
    let chars: Vec<_> = source.char_indices().collect();
    let mut state = Context::default();
    let (mut block, mut triple, mut i) = (false, false, 0);
    while i < chars.len() {
        let (offset, c) = chars[i];
        let next = chars.get(i + 1).map(|(_, c)| *c);
        if block {
            if c == '*' && next == Some('/') {
                block = false;
                state.comment = false;
                i += 1;
            }
        } else if state.comment {
            if c == '\n' {
                state.comment = false;
            }
        } else if let Some(q) = state.quote {
            if state.escaped {
                state.escaped = false;
            } else if c == '\\' && !(syntax == Syntax::Shell && q == '\'') {
                state.escaped = true;
            } else if c == q
                && (!triple || (next == Some(q) && chars.get(i + 2).is_some_and(|(_, c)| *c == q)))
            {
                state.quote = None;
                if triple {
                    i += 2;
                    triple = false;
                }
            }
        } else if state.escaped {
            state.escaped = false;
        } else if c == '\\' {
            state.escaped = true;
        } else if syntax == Syntax::JavaScript && c == '/' && next == Some('*') {
            state.comment = true;
            block = true;
            i += 1;
        } else if (syntax == Syntax::JavaScript && c == '/' && next == Some('/'))
            || (syntax != Syntax::JavaScript
                && c == '#'
                && (syntax == Syntax::Python || i == 0 || chars[i - 1].1.is_whitespace()))
        {
            state.comment = true;
        } else if matches!(c, '\'' | '"') || (syntax == Syntax::JavaScript && c == '`') {
            state.quote = Some(c);
            triple = syntax == Syntax::Python
                && next == Some(c)
                && chars.get(i + 2).is_some_and(|(_, next)| *next == c);
            if triple {
                i += 2;
            }
        } else {
            code(offset, c);
        }
        i += 1;
    }
    state
}
/// Find the balanced code brackets at the cursor, or immediately before an insertion
/// cursor. Offsets are UTF-8 byte positions; quoted and commented brackets are ignored.
pub fn matching_pair(source: &str, cursor: usize, syntax: Syntax) -> Option<[usize; 2]> {
    if !source.is_char_boundary(cursor) {
        return None;
    }
    let bracket = |c| matches!(c, '(' | ')' | '[' | ']' | '{' | '}');
    let anchor = source[cursor..]
        .chars()
        .next()
        .filter(|c| bracket(*c))
        .map(|_| cursor)
        .or_else(|| {
            source[..cursor]
                .char_indices()
                .next_back()
                .filter(|(_, c)| bracket(*c))
                .map(|(at, _)| at)
        })?;
    let mut stack = Vec::new();
    let mut pair = None;
    scan(source, syntax, |offset, c| {
        if matches!(c, '(' | '[' | '{') {
            stack.push((c, offset));
        } else if matches!(c, ')' | ']' | '}') {
            if let Some((open, start)) = stack.pop()
                && closing(open, syntax) == Some(c)
            {
                if start == anchor || offset == anchor {
                    pair = Some([start, offset]);
                }
            } else {
                // In incomplete/malformed code, do not pair across a mismatched delimiter.
                stack.clear();
            }
        }
    });
    pair
}
pub struct Change {
    pub range: Range<usize>,
    pub text: String,
    pub cursor: usize,
}
impl Change {
    pub fn modifies_text(&self) -> bool {
        !self.range.is_empty() || !self.text.is_empty()
    }
    pub fn apply(self, source: &mut String, cursor: &mut usize) {
        source.replace_range(self.range, &self.text);
        *cursor = self.cursor;
    }
}
fn closing(c: char, syntax: Syntax) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '\'' | '"' => Some(c),
        '`' if syntax == Syntax::JavaScript => Some(c),
        _ => None,
    }
}
pub fn paired_edit(source: &str, cursor: usize, key: KeyCode, syntax: Syntax) -> Option<Change> {
    if !source.is_char_boundary(cursor) {
        return None;
    }
    let before = &source[..cursor];
    let next = source[cursor..].chars().next();
    let state = context(before, syntax);
    match key {
        KeyCode::Backspace => {
            let (start, open) = before.char_indices().next_back()?;
            if closing(open, syntax) != next {
                return None;
            }
            let prior = context(&before[..start], syntax);
            if prior.quote.is_some() || prior.comment || prior.escaped {
                return None;
            }
            Some(Change {
                range: start..cursor + next?.len_utf8(),
                text: String::new(),
                cursor: start,
            })
        }
        KeyCode::Char(c) => {
            if !state.comment
                && !state.escaped
                && next == Some(c)
                && (matches!(c, ')' | ']' | '}') && state.quote.is_none() || state.quote == Some(c))
            {
                return Some(Change {
                    range: cursor..cursor,
                    text: String::new(),
                    cursor: cursor + c.len_utf8(),
                });
            }
            let close = closing(c, syntax)?;
            if state.quote.is_some() || state.comment || state.escaped {
                return None;
            }
            if next.is_some_and(|c| {
                !c.is_whitespace() && !matches!(c, ')' | ']' | '}' | ',' | ';' | ':')
            }) {
                return None;
            }
            // Three typed Python quotes create an empty triple-quoted string.
            let text = if syntax == Syntax::Python
                && matches!(c, '\'' | '"')
                && before.ends_with(&format!("{c}{c}"))
            {
                c.to_string().repeat(4)
            } else {
                format!("{c}{close}")
            };
            Some(Change {
                range: cursor..cursor,
                text,
                cursor: cursor + c.len_utf8(),
            })
        }
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn type_key(source: &mut String, cursor: &mut usize, c: char, syntax: Syntax) {
        if let Some(edit) = paired_edit(source, *cursor, KeyCode::Char(c), syntax) {
            edit.apply(source, cursor);
        } else {
            source.insert(*cursor, c);
            *cursor += c.len_utf8();
        }
    }
    #[test]
    fn nested_pairs_skip_closers_delete_together_and_keep_unicode_boundaries() {
        let mut s = "λ".to_owned();
        let mut at = s.len();
        for c in "({['x']})".chars() {
            type_key(&mut s, &mut at, c, Syntax::JavaScript);
        }
        assert_eq!(s, "λ({['x']})");
        assert_eq!(at, s.len());
        type_key(&mut s, &mut at, '(', Syntax::Python);
        assert_eq!(&s[at..], ")");
        paired_edit(&s, at, KeyCode::Backspace, Syntax::Python)
            .unwrap()
            .apply(&mut s, &mut at);
        assert_eq!(s, "λ({['x']})");
    }
    #[test]
    fn strings_comments_escaped_quotes_and_python_triples() {
        for (source, syntax) in [
            ("// comment ", Syntax::JavaScript),
            ("/* comment ", Syntax::JavaScript),
            ("# comment ", Syntax::Python),
            ("\"a", Syntax::JavaScript),
            ("'a", Syntax::Shell),
        ] {
            assert!(paired_edit(source, source.len(), KeyCode::Char('{'), syntax).is_none());
        }
        let source = "\"a\\";
        assert!(paired_edit(source, source.len(), KeyCode::Char('"'), Syntax::Python).is_none());
        let mut s = String::new();
        let mut at = 0;
        for c in "\"\"\"abc\"\"\"".chars() {
            type_key(&mut s, &mut at, c, Syntax::Python);
        }
        assert_eq!(s, "\"\"\"abc\"\"\"");
        assert_eq!(at, s.len());
    }
}

#[cfg(test)]
mod bracket_tests {
    use super::*;
    #[test]
    fn nested_multiline_pairs_match_in_both_directions_and_next_to_caret() {
        let source = "λ {\n\tcall([1, 2]);\n}";
        let open = source.find('{').unwrap();
        let close = source.rfind('}').unwrap();
        for cursor in [open, open + 1, close, close + 1] {
            assert_eq!(
                matching_pair(source, cursor, Syntax::JavaScript),
                Some([open, close])
            );
        }
        let open = source.find('[').unwrap();
        let close = source.find(']').unwrap();
        assert_eq!(
            matching_pair(source, open, Syntax::JavaScript),
            Some([open, close])
        );
        assert!(matching_pair("([)]", 0, Syntax::JavaScript).is_none());
        assert!(matching_pair("{", 0, Syntax::Python).is_none());
        assert!(matching_pair("λ{}", 1, Syntax::Python).is_none());
    }
    #[test]
    fn strings_comments_and_python_triples_do_not_supply_false_closers() {
        for (source, syntax) in [
            ("{ const a = '}'; /* } */ // }\n}", Syntax::JavaScript),
            ("{ 'key': \"\"\"}\"\"\", # }\n}", Syntax::Python),
            ("{ echo '}'; # }\n}", Syntax::Shell),
        ] {
            assert_eq!(
                matching_pair(source, 0, syntax),
                Some([0, source.len() - 1])
            );
        }
        for (source, syntax) in [
            ("'{}'", Syntax::Python),
            ("// {}", Syntax::JavaScript),
            ("# {}", Syntax::Shell),
            ("`{}`", Syntax::JavaScript),
        ] {
            assert!(matching_pair(source, source.find('{').unwrap(), syntax).is_none());
        }
    }
}
