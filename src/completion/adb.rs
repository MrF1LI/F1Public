use super::*;
use crate::code_edit::{Syntax, context};
fn children(words: &[&str]) -> &'static [(&'static str, &'static str)] {
    match words {
        [] => &[
            ("adb", "Android Debug Bridge"),
            ("devices", "List devices"),
            ("shell", "Run device command"),
            ("install", "Install APK"),
            ("uninstall", "Uninstall package"),
            ("push", "Copy host file to device"),
            ("pull", "Copy device file to host"),
            ("logcat", "Device logs"),
            ("forward", "Forward port"),
            ("reverse", "Reverse port"),
            ("get-state", "Connection state"),
            ("get-serialno", "Device serial"),
            ("connect", "Connect to device"),
            ("disconnect", "Disconnect device"),
            ("reboot", "Reboot device"),
            ("root", "Restart adbd as root"),
            ("wait-for-device", "Wait for a device"),
            ("-s", "Select device serial"),
            ("-d", "Select USB device"),
            ("-e", "Select emulator"),
        ],
        ["shell"] => &[
            ("am", "Activity manager"),
            ("pm", "Package manager"),
            ("cmd", "Android services"),
            ("run-as", "Run as debuggable package"),
            ("ls", "List files"),
            ("cat", "Read file"),
            ("getprop", "System properties"),
            ("settings", "System settings"),
            ("dumpsys", "Service diagnostics"),
            ("input", "Input events"),
            ("su", "Root shell"),
            ("logcat", "Device logs"),
        ],
        ["shell", "am"] => &[
            ("start", "Launch activity"),
            ("startservice", "Start service"),
            ("start-foreground-service", "Start foreground service"),
            ("broadcast", "Send broadcast"),
            ("force-stop", "Stop application"),
            ("kill", "Kill background processes"),
        ],
        ["shell", "pm"] => &[
            ("list", "List packages or permissions"),
            ("path", "APK paths for package"),
            ("clear", "Clear application data"),
            ("grant", "Grant permission"),
            ("revoke", "Revoke permission"),
            ("install", "Install device APK"),
            ("uninstall", "Remove package"),
        ],
        ["shell", "pm", "list"] => &[
            ("packages", "Installed packages"),
            ("permissions", "Permissions"),
            ("features", "Device features"),
            ("libraries", "Shared libraries"),
        ],
        ["shell", "settings"] => &[
            ("get", "Read setting"),
            ("put", "Write setting"),
            ("delete", "Remove setting"),
            ("list", "List settings"),
        ],
        ["shell", "input"] => &[
            ("tap", "Tap x y"),
            ("swipe", "Swipe x1 y1 x2 y2"),
            ("text", "Type text"),
            ("keyevent", "Send key code"),
        ],
        ["install", ..] => &[
            ("-r", "Reinstall keeping data"),
            ("-t", "Allow test APK"),
            ("-g", "Grant runtime permissions"),
            ("--user", "Install for user"),
        ],
        ["uninstall", ..] => &[("-k", "Keep data and cache"), ("--user", "Remove for user")],
        ["logcat", ..] => &[
            ("-c", "Clear logs"),
            ("-d", "Dump and exit"),
            ("-v", "Output format"),
            ("-s", "Filter tags"),
            ("--pid", "Filter process ID"),
        ],
        [
            "shell",
            "am",
            "start" | "startservice" | "start-foreground-service" | "broadcast",
            ..,
        ] => &[
            ("-n", "package/component"),
            ("-a", "Intent action"),
            ("-d", "Data URI"),
            ("-c", "Category"),
            ("-f", "Intent flags"),
            ("--es", "String extra: key value"),
            ("--ei", "Integer extra: key value"),
            ("--ez", "Boolean extra: key value"),
            ("--user", "Target user"),
        ],
        _ => &[],
    }
}
pub(super) fn suggest(source: &str, cursor: usize, manual: bool) -> Option<Suggestions> {
    if !source.is_char_boundary(cursor) {
        return None;
    }
    let line = source[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let before = &source[line..cursor];
    let state = context(before, Syntax::Shell);
    if state.quote.is_some() || state.comment || state.escaped {
        return None;
    }
    let start = source[..cursor]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8())
        .max(line);
    let end = source[cursor..]
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map_or(source.len(), |(i, _)| cursor + i);
    let prefix = &source[start..cursor];
    let tokens = shell_words::split(&source[line..start]).ok()?;
    let mut words = tokens.iter().map(String::as_str).collect::<Vec<_>>();
    let explicit_adb = words.first() == Some(&"adb");
    if explicit_adb {
        words.remove(0);
    }
    while let Some(first) = words.first() {
        match *first {
            "-s" | "-t" if words.len() >= 2 => {
                words.drain(..2);
            }
            "-d" | "-e" => {
                words.remove(0);
            }
            _ => break,
        }
    }
    if words.last().is_some_and(|w| {
        [
            "-s", "-t", "-n", "-a", "-d", "-c", "-f", "--es", "--ei", "--ez", "--user", "--pid",
            "-v",
        ]
        .contains(w)
    }) {
        return None;
    }
    if prefix.is_empty() && words.is_empty() && !manual && !explicit_adb {
        return None;
    }
    let entries = children(&words)
        .iter()
        .filter(|(label, _)| !explicit_adb || *label != "adb")
        .map(|(l, d)| ((*l).to_owned(), (*d).to_owned()))
        .collect();
    finish(start..end, prefix, entries, manual)
}
