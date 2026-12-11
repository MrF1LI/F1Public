use super::*;
use crate::code_edit::{Syntax, context};
const GLOBALS: &[(&str, &str)] = &[
    ("print", "print(*values)"),
    ("len", "len(value)"),
    ("range", "range(stop)"),
    ("str", "Convert to string"),
    ("int", "Convert to integer"),
    ("bytes", "Byte sequence"),
    ("dict", "Dictionary"),
    ("list", "List"),
    ("set", "Set"),
    ("open", "open(path, mode)"),
    ("enumerate", "Enumerate values"),
    ("isinstance", "Check type"),
    ("Exception", "Exception type"),
    ("True", "Boolean"),
    ("False", "Boolean"),
    ("None", "No value"),
    ("def", "Define function"),
    ("class", "Define class"),
    ("return", "Return value"),
    ("import", "Import module"),
    ("from", "Import from module"),
    ("as", "Alias"),
    ("if", "Condition"),
    ("elif", "Condition"),
    ("else", "Alternative"),
    ("for", "Loop"),
    ("while", "Loop"),
    ("in", "Membership"),
    ("with", "Context manager"),
    ("try", "Exception handling"),
    ("except", "Handle exception"),
    ("finally", "Cleanup"),
    ("raise", "Raise exception"),
    ("pass", "Empty statement"),
    ("break", "Exit loop"),
    ("continue", "Next iteration"),
    ("lambda", "Anonymous function"),
    ("yield", "Yield value"),
    ("and", "Boolean and"),
    ("or", "Boolean or"),
    ("not", "Boolean not"),
    ("async", "Async function"),
    ("await", "Await result"),
    ("os", "Operating system"),
    ("sys", "Python runtime"),
    ("json", "JSON encoding"),
    ("subprocess", "Host subprocesses"),
    ("pathlib", "Filesystem paths"),
    ("Path", "pathlib.Path"),
    ("time", "Timing"),
    ("re", "Regular expressions"),
    ("base64", "Base64 encoding"),
    ("hashlib", "Hashes"),
    ("frida", "Frida Python bindings"),
];
fn members(receiver: &str) -> &'static [(&'static str, &'static str)] {
    match receiver {
        "os" => &[
            ("environ", "Environment variables"),
            ("getenv", "getenv(name, default=None)"),
            ("getcwd", "getcwd()"),
            ("listdir", "listdir(path)"),
            ("path", "Path utilities"),
        ],
        "os.path" => &[
            ("join", "join(*paths)"),
            ("exists", "exists(path)"),
            ("basename", "basename(path)"),
            ("dirname", "dirname(path)"),
        ],
        "sys" => &[
            ("argv", "Command arguments"),
            ("stdin", "Standard input"),
            ("stdout", "Standard output"),
            ("stderr", "Standard error"),
            ("exit", "exit(status)"),
        ],
        "json" => &[
            ("loads", "loads(text)"),
            ("dumps", "dumps(value)"),
            ("load", "load(file)"),
            ("dump", "dump(value, file)"),
        ],
        "subprocess" => &[
            ("run", "run(args, check=True)"),
            ("Popen", "Popen(args)"),
            ("check_output", "check_output(args)"),
            ("PIPE", "Capture stream"),
            ("STDOUT", "Merge stderr with stdout"),
        ],
        "pathlib" => &[("Path", "Filesystem path")],
        "time" => &[
            ("sleep", "sleep(seconds)"),
            ("time", "time()"),
            ("monotonic", "monotonic()"),
        ],
        "re" => &[
            ("search", "search(pattern, text)"),
            ("findall", "findall(pattern, text)"),
            ("sub", "sub(pattern, replacement, text)"),
            ("compile", "compile(pattern)"),
        ],
        "base64" => &[
            ("b64decode", "b64decode(data)"),
            ("b64encode", "b64encode(data)"),
        ],
        "hashlib" => &[
            ("md5", "MD5 hash"),
            ("sha1", "SHA-1 hash"),
            ("sha256", "SHA-256 hash"),
        ],
        "frida" => &[
            ("get_usb_device", "get_usb_device(timeout=...)"),
            ("get_remote_device", "get_remote_device()"),
            ("get_device_manager", "get_device_manager()"),
            ("attach", "attach(target)"),
            ("spawn", "spawn(program)"),
            ("resume", "resume(pid)"),
        ],
        _ => &[],
    }
}
pub(super) fn suggest(source: &str, cursor: usize, manual: bool) -> Option<Suggestions> {
    if !source.is_char_boundary(cursor) {
        return None;
    }
    let before = &source[..cursor];
    let state = context(before, Syntax::Python);
    if state.quote.is_some() || state.comment {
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
    let receiver = before[..start].strip_suffix('.').map(|s| {
        let at = s
            .char_indices()
            .rev()
            .find(|(_, c)| !identifier(*c) && *c != '.')
            .map_or(0, |(i, c)| i + c.len_utf8());
        &s[at..]
    });
    if prefix.is_empty() && receiver.is_none() && !manual {
        return None;
    }
    let mut entries = BTreeMap::<String, String>::new();
    for (label, detail) in receiver.map_or(GLOBALS, members) {
        entries.insert((*label).into(), (*detail).into());
    }
    if receiver.is_none() {
        static DECLARATIONS: OnceLock<Regex> = OnceLock::new();
        let declarations = DECLARATIONS.get_or_init(|| {
            Regex::new(
                r"(?m)(?:\b(?:def|class|import|as)\s+|^\s*)([\p{L}_][\p{L}\p{N}_]*)\s*(?:=|\(|:|$)",
            )
            .unwrap()
        });
        for capture in declarations.captures_iter(before) {
            let name = capture.get(1).unwrap();
            let context = context(&before[..name.start()], Syntax::Python);
            if context.quote.is_none() && !context.comment {
                entries
                    .entry(name.as_str().into())
                    .or_insert("Local declaration".into());
            }
        }
    }
    finish(start..end, prefix, entries, manual)
}
