//! Shared comment-aware Java/Kotlin tokenization; strings remain opaque tokens.
#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub text: String,
    pub value: Option<String>,
    pub start: usize,
    pub end: usize,
    pub line: usize,
}
pub(crate) fn lex(code: &str) -> Vec<Token> {
    let mut out = vec![];
    let mut i = 0;
    let mut line = 1;
    let bytes = code.as_bytes();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            if bytes[i] == b'\n' {
                line += 1
            }
            i += 1;
            continue;
        }
        if code[i..].starts_with("//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1
            }
            continue;
        }
        if code[i..].starts_with("/*") {
            i += 2;
            while i < bytes.len() && !code[i..].starts_with("*/") {
                if bytes[i] == b'\n' {
                    line += 1
                }
                i += code[i..].chars().next().unwrap().len_utf8()
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let start = i;
        let first_line = line;
        let mut value = None;
        if bytes[i] == b'"' {
            let triple = code[i..].starts_with("\"\"\"");
            let width = if triple { 3 } else { 1 };
            i += width;
            let content = i;
            while i < bytes.len() {
                if triple && code[i..].starts_with("\"\"\"") || !triple && bytes[i] == b'"' {
                    break;
                }
                if !triple && bytes[i] == b'\\' {
                    i += 1;
                    if i < bytes.len() {
                        i += code[i..].chars().next().unwrap().len_utf8()
                    }
                    continue;
                }
                if bytes[i] == b'\n' {
                    line += 1
                }
                i += code[i..].chars().next().unwrap().len_utf8()
            }
            let end = i;
            i = (i + width).min(bytes.len());
            value = if triple {
                Some(code[content..end].into())
            } else {
                decode_literal(&code[start + 1..end])
            };
        } else if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'\'' {
                if bytes[i] == b'\\' {
                    i += 1
                }
                if i < bytes.len() {
                    i += code[i..].chars().next().unwrap().len_utf8()
                }
            }
            i = (i + 1).min(bytes.len());
        } else if bytes[i].is_ascii_alphanumeric()
            || b"_$".contains(&bytes[i])
            || !bytes[i].is_ascii()
        {
            i += code[i..].chars().next().unwrap().len_utf8();
            while i < bytes.len() {
                let c = code[i..].chars().next().unwrap();
                if !c.is_alphanumeric() && c != '_' && c != '$' {
                    break;
                }
                i += c.len_utf8()
            }
        } else {
            i += 1
        }
        out.push(Token {
            text: code[start..i].into(),
            value,
            start,
            end: i,
            line: first_line,
        });
    }
    out
}
fn decode_literal(text: &str) -> Option<String> {
    let mut chars = text.chars().peekable();
    let mut output = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            output.push(c);
            continue;
        }
        let next = chars.next()?;
        match next {
            'n' => output.push('\n'),
            'r' => output.push('\r'),
            't' => output.push('\t'),
            'b' => output.push('\u{8}'),
            'f' => output.push('\u{c}'),
            's' => output.push(' '),
            '\\' | '"' | '\'' | '$' => output.push(next),
            'u' => {
                while chars.peek() == Some(&'u') {
                    chars.next();
                }
                let digits = chars.by_ref().take(4).collect::<String>();
                if digits.len() != 4 {
                    return None;
                }
                let value = u32::from_str_radix(&digits, 16).ok()?;
                output.push(char::from_u32(value)?);
            }
            '0'..='7' => {
                let mut value = next.to_digit(8)?;
                let limit = if next <= '3' { 2 } else { 1 };
                for _ in 0..limit {
                    if let Some(c) = chars.peek().copied().filter(|c| matches!(c, '0'..='7')) {
                        chars.next();
                        value = value * 8 + c.to_digit(8)?;
                    } else {
                        break;
                    }
                }
                output.push(char::from_u32(value)?);
            }
            _ => return None,
        }
    }
    Some(output)
}
