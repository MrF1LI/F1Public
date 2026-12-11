//! Offline, deterministic Frida, Python and ADB completions. No device or code execution.
use regex::Regex;
use std::{collections::BTreeMap, ops::Range, sync::OnceLock};
#[derive(Clone, Debug)]
pub struct Candidate {
    pub label: String,
    pub detail: String,
}
#[derive(Clone, Debug)]
pub struct Suggestions {
    pub range: Range<usize>,
    pub items: Vec<Candidate>,
    pub selected: usize,
}
const GLOBALS: &[(&str, &str)] = &[
    ("Java", "Android Java bridge"),
    ("Interceptor", "Native function interception"),
    ("Memory", "Native memory access"),
    ("Process", "Target process"),
    ("Module", "Native modules"),
    ("Thread", "Threads and backtraces"),
    ("NativeFunction", "Native function wrapper"),
    ("NativeCallback", "Native callback"),
    ("DebugSymbol", "Debug symbols"),
    ("Stalker", "Native tracing"),
    ("console", "Script logging"),
    ("send", "send(payload, data?)"),
    ("recv", "recv(type?, callback)"),
    ("ptr", "ptr(address)"),
    ("hexdump", "hexdump(address, options?)"),
    ("rpc", "RPC exports"),
    ("setTimeout", "setTimeout(callback, delay)"),
    ("setInterval", "setInterval(callback, delay)"),
    ("clearInterval", "clearInterval(id)"),
    ("JSON", "JSON encoding"),
    ("Object", "JavaScript object"),
    ("Array", "JavaScript array"),
    ("String", "String conversion"),
    ("const", "Declare constant"),
    ("let", "Declare variable"),
    ("function", "Function declaration"),
    ("return", "Return a value"),
    ("this", "Current receiver"),
    ("true", "Boolean"),
    ("false", "Boolean"),
    ("null", "Null value"),
];
fn members(receiver: &str) -> &'static [(&'static str, &'static str)] {
    match receiver {
        "Java" => &[
            ("perform", "perform(callback)"),
            ("performNow", "performNow(callback)"),
            ("use", "use(className)"),
            ("choose", "choose(className, callbacks)"),
            ("cast", "cast(handle, klass)"),
            ("array", "array(type, elements)"),
            ("retain", "retain(object)"),
            ("backtrace", "backtrace(options?)"),
            (
                "enumerateLoadedClasses",
                "enumerateLoadedClasses(callbacks)",
            ),
            ("enumerateClassLoaders", "enumerateClassLoaders(callbacks)"),
            ("enumerateMethods", "enumerateMethods(query)"),
            ("registerClass", "registerClass(spec)"),
            ("scheduleOnMainThread", "scheduleOnMainThread(callback)"),
            ("available", "Java runtime availability"),
            ("classFactory", "Default class factory"),
            ("ClassFactory", "Class factory API"),
            ("vm", "Java VM"),
        ],
        "console" => &[
            ("log", "log(...values)"),
            ("warn", "warn(...values)"),
            ("error", "error(...values)"),
            ("info", "info(...values)"),
        ],
        "Interceptor" => &[
            ("attach", "attach(address, callbacks)"),
            ("replace", "replace(address, replacement)"),
            ("revert", "revert(address)"),
            ("flush", "Flush pending changes"),
            ("detachAll", "Detach all callbacks"),
        ],
        "Memory" => &[
            ("alloc", "alloc(size)"),
            ("allocUtf8String", "allocUtf8String(text)"),
            ("allocUtf16String", "allocUtf16String(text)"),
            ("scan", "scan(address, size, pattern, callbacks)"),
            ("scanSync", "scanSync(address, size, pattern)"),
            ("protect", "protect(address, size, protection)"),
            ("copy", "copy(destination, source, size)"),
            ("patchCode", "patchCode(address, size, callback)"),
        ],
        "Process" => &[
            ("id", "Process ID"),
            ("arch", "Target architecture"),
            ("platform", "Target platform"),
            ("pointerSize", "Pointer size"),
            ("getModuleByName", "getModuleByName(name)"),
            ("findModuleByName", "findModuleByName(name)"),
            ("enumerateModules", "enumerateModules()"),
            ("enumerateThreads", "enumerateThreads()"),
            ("enumerateRanges", "enumerateRanges(protection)"),
            ("getCurrentThreadId", "getCurrentThreadId()"),
        ],
        "Module" => &[
            ("getGlobalExportByName", "getGlobalExportByName(name)"),
            ("findGlobalExportByName", "findGlobalExportByName(name)"),
        ],
        "Thread" => &[
            ("backtrace", "backtrace(context?, backtracer?)"),
            ("sleep", "sleep(seconds)"),
        ],
        "DebugSymbol" => &[
            ("fromAddress", "fromAddress(address)"),
            ("fromName", "fromName(name)"),
        ],
        "rpc" => &[("exports", "Export RPC functions")],
        "Java.classFactory" => &[
            ("use", "use(className)"),
            ("loader", "Java class loader"),
            ("choose", "choose(className, callbacks)"),
        ],
        "JSON" => &[("stringify", "stringify(value)"), ("parse", "parse(text)")],
        _ => &[],
    }
}
// A small lexical pass suppresses suggestions inside comments and strings. Templates
// are conservatively treated as strings; this is not a JavaScript type checker.
fn code_prefix(source: &str) -> (String, bool) {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut quote = None;
    let mut line = false;
    let mut block = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if line {
            if c == '\n' {
                line = false;
                out.push('\n');
            } else {
                out.extend(std::iter::repeat_n(' ', c.len_utf8()));
            }
            continue;
        }
        if block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                out.push_str("  ");
                block = false;
            } else if c == '\n' {
                out.push('\n');
            } else {
                out.extend(std::iter::repeat_n(' ', c.len_utf8()));
            }
            continue;
        }
        if let Some(q) = quote {
            out.extend(std::iter::repeat_n(' ', c.len_utf8()));
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        if matches!(c, '\'' | '"' | '`') {
            quote = Some(c);
            out.extend(std::iter::repeat_n(' ', c.len_utf8()));
        } else if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            line = true;
            out.push_str("  ");
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            block = true;
            out.push_str("  ");
        } else {
            out.push(c);
        }
    }
    (out, quote.is_none() && !line && !block)
}
fn identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}
pub fn suggest(
    source: &str,
    cursor: usize,
    methods: &[String],
    class: Option<&str>,
    manual: bool,
) -> Option<Suggestions> {
    if !source.is_char_boundary(cursor) {
        return None;
    }
    let before = &source[..cursor];
    let (mask, code) = code_prefix(before);
    if !code {
        return None;
    }
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !identifier(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let prefix = &source[start..cursor];
    let end = source[cursor..]
        .char_indices()
        .find(|(_, c)| !identifier(*c))
        .map_or(source.len(), |(i, _)| cursor + i);
    let receiver_end = before[..start].strip_suffix('.');
    let receiver = receiver_end.map(|s| {
        let start = s
            .char_indices()
            .rev()
            .find(|(_, c)| !identifier(*c) && *c != '.')
            .map_or(0, |(i, c)| i + c.len_utf8());
        &s[start..]
    });
    if prefix.is_empty() && receiver.is_none() && !manual {
        return None;
    }
    let mut entries = BTreeMap::<String, String>::new();
    if let Some(receiver) = receiver {
        for (label, detail) in members(receiver) {
            entries.insert((*label).into(), (*detail).into());
        }
        static BINDINGS: OnceLock<Regex> = OnceLock::new();
        let bindings=BINDINGS.get_or_init(||Regex::new(r#"(?:const|let|var)\s+([\p{L}_$][\p{L}\p{N}_$]*)\s*=\s*Java\.use\(\s*['"]([^'"]+)['"]"#).unwrap());
        for captures in bindings.captures_iter(before) {
            let capture = captures.get(1).unwrap();
            if mask
                .get(capture.range())
                .is_none_or(|text| text.trim().is_empty())
            {
                continue;
            }
            let variable = &captures[1];
            if receiver == variable {
                for name in ["$new", "$init", "$dispose", "$className", "class"] {
                    entries.insert(name.into(), "Java class wrapper".into());
                }
                if class == Some(&captures[2]) {
                    for method in methods {
                        entries.insert(method.clone(), "Enumerated component method".into());
                    }
                }
            } else if receiver
                .strip_prefix(variable)
                .is_some_and(|tail| tail.starts_with('.') && !tail[1..].contains('.'))
            {
                for name in [
                    "implementation",
                    "overload",
                    "overloads",
                    "call",
                    "apply",
                    "argumentTypes",
                    "returnType",
                ] {
                    entries.insert(name.into(), "Java method wrapper".into());
                }
            }
        }
    } else {
        for (label, detail) in GLOBALS {
            entries.insert((*label).into(), (*detail).into());
        }
        static DECLARATIONS: OnceLock<Regex> = OnceLock::new();
        let declarations = DECLARATIONS.get_or_init(|| {
            Regex::new(r"\b(?:const|let|var|function|class)\s+([\p{L}_$][\p{L}\p{N}_$]*)").unwrap()
        });
        for captures in declarations.captures_iter(&mask) {
            entries
                .entry(captures[1].into())
                .or_insert("Local declaration".into());
        }
    }
    let mut ranked = entries.into_iter().collect::<Vec<_>>();
    ranked.sort_by_key(|(label, _)| (usize::from(label != "Java"), label.clone()));
    let items = ranked
        .into_iter()
        .filter(|(label, _)| label.starts_with(prefix) && (manual || label != prefix))
        .take(80)
        .map(|(label, detail)| Candidate { label, detail })
        .collect::<Vec<_>>();
    if items.is_empty() {
        None
    } else {
        Some(Suggestions {
            range: start..end,
            items,
            selected: 0,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contexts_and_unicode_ranges() {
        let s = "// Java\nconst café = 1;\nca";
        let hits = suggest(s, s.len(), &[], None, false).unwrap();
        assert!(hits.items.iter().any(|c| c.label == "café"));
        for s in ["// Java", "/* Java", "'Java", "`Java"] {
            assert!(suggest(s, s.len(), &[], None, true).is_none());
        }
        let s = "Java.pexxx";
        let hits = suggest(s, 7, &[], None, false).unwrap();
        assert_eq!(&s[hits.range], "pexxx");
        assert_eq!(hits.items[0].label, "perform");
    }
    #[test]
    fn frida_and_local_members() {
        for receiver in ["Java.", "console.", "Interceptor.", "Memory.", "Process."] {
            assert!(suggest(receiver, receiver.len(), &[], None, false).is_some());
        }
        let s = "const Target = Java.use('com.test.Main'); Target.on";
        let hits = suggest(
            s,
            s.len(),
            &["onCreate".into()],
            Some("com.test.Main"),
            false,
        )
        .unwrap();
        assert_eq!(hits.items[0].label, "onCreate");
        let s = "const Target = Java.use('com.test.Main'); Target.onCreate.im";
        assert_eq!(
            suggest(s, s.len(), &[], None, false).unwrap().items[0].label,
            "implementation"
        );
    }
}

mod adb;
mod python;
#[derive(Clone, Copy)]
pub enum Language {
    Frida,
    Python,
    Adb,
}
pub fn suggest_for(
    language: Language,
    source: &str,
    cursor: usize,
    manual: bool,
) -> Option<Suggestions> {
    match language {
        Language::Frida => suggest(source, cursor, &[], None, manual),
        Language::Python => python::suggest(source, cursor, manual),
        Language::Adb => adb::suggest(source, cursor, manual),
    }
}
fn finish(
    range: Range<usize>,
    prefix: &str,
    entries: BTreeMap<String, String>,
    manual: bool,
) -> Option<Suggestions> {
    let items = entries
        .into_iter()
        .filter(|(label, _)| label.starts_with(prefix) && (manual || label != prefix))
        .take(80)
        .map(|(label, detail)| Candidate { label, detail })
        .collect::<Vec<_>>();
    (!items.is_empty()).then_some(Suggestions {
        range,
        items,
        selected: 0,
    })
}

#[cfg(test)]
mod language_tests {
    use super::*;
    #[test]
    fn python_members_locals_and_noncode_contexts() {
        let hits = suggest_for(Language::Python, "json.lo", 7, false).unwrap();
        assert!(hits.items.iter().any(|c| c.label == "loads"));
        let source = "café = 1\nca";
        let hits = suggest_for(Language::Python, source, source.len(), false).unwrap();
        assert!(hits.items.iter().any(|c| c.label == "café"));
        for source in ["# print", "'print", "\"\"\"print", "print('pr"] {
            assert!(suggest_for(Language::Python, source, source.len(), true).is_none());
        }
    }
    #[test]
    fn adb_context_device_selectors_flags_and_quoted_arguments() {
        for (source, expected) in [
            ("adb ", "shell"),
            ("adb sh", "shell"),
            ("adb shell am st", "start"),
            ("adb -s emulator-5554 shell pm li", "list"),
            ("shell am start --e", "--es"),
            ("adb install -", "-r"),
        ] {
            let hits = suggest_for(Language::Adb, source, source.len(), false).unwrap();
            assert!(hits.items.iter().any(|c| c.label == expected), "{source}");
            assert!(source.is_char_boundary(hits.range.start));
        }
        for source in [
            "adb shell am start -n ",
            "adb shell am start -d 'scheme://host",
            "# adb sh",
        ] {
            assert!(
                suggest_for(Language::Adb, source, source.len(), true).is_none(),
                "{source}"
            );
        }
        let source = "adb shell pm lxxx tail";
        let hits = suggest_for(Language::Adb, source, 14, false).unwrap();
        assert_eq!(&source[hits.range], "lxxx");
    }
}
