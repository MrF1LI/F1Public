//! Deterministic, source-backed WebView discovery. No AI or runtime execution.
mod syntax;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use syntax::{Context, FRAMEWORK, identifier, qualified};
const MAX_FILE: u64 = 2 * 1024 * 1024;
const MAX_ITEMS: usize = 20_000;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub owner: String,
    pub view_type: String,
    pub kind: String,
    pub symbol: Option<String>,
    pub snippet: String,
    pub source_hash: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub version: u32,
    pub entries: Vec<Entry>,
    pub scanned_files: usize,
    pub skipped_files: usize,
    pub complete: bool,
    pub notes: Vec<String>,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "WebView scan cancelled");
    Ok(())
}
fn read(root: &Path, file: &Path) -> Result<String> {
    let path = crate::source::path(root, file)?;
    ensure!(
        fs::metadata(&path)?.is_file() && fs::metadata(&path)?.len() <= MAX_FILE,
        "Source exceeds 2 MiB"
    );
    let mut data = String::new();
    fs::File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_string(&mut data)?;
    ensure!(data.len() as u64 <= MAX_FILE, "Source grew beyond 2 MiB");
    ensure!(!data.contains('\0'), "Binary source");
    Ok(data)
}
fn hash(code: &str) -> String {
    crate::annotations::source_hash(&crate::annotations::normalize(code))
}
struct Location {
    offset: usize,
    line: usize,
}
fn entry(
    file: &Path,
    code: &str,
    location: Location,
    owner: String,
    view_type: String,
    kind: &str,
    symbol: Option<String>,
) -> Entry {
    let at = location.offset;
    let start = code[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = code[at..].find('\n').map(|i| at + i).unwrap_or(code.len());
    Entry {
        file: file.into(),
        line: location.line,
        column: code[start..at]
            .replace('\t', "    ")
            .chars()
            .filter(|c| !c.is_control())
            .count()
            + 1,
        owner,
        view_type,
        kind: kind.into(),
        symbol,
        snippet: code[start..end].trim().chars().take(512).collect(),
        source_hash: String::new(),
    }
}
fn code_entries(
    file: &Path,
    code: &str,
    context: &Context,
    tokens: &[crate::code_syntax::Token],
    classes: &BTreeSet<String>,
    known: &BTreeSet<String>,
) -> Vec<Entry> {
    let mut entries = vec![];
    let mut i = 0;
    while i < tokens.len() && entries.len() <= MAX_ITEMS {
        if matches!(tokens[i].text.as_str(), "import" | "package") {
            let line = tokens[i].line;
            i += 1;
            while i < tokens.len() && tokens[i].line == line && tokens[i].text != ";" {
                i += 1;
            }
            i += 1;
            continue;
        }
        if !identifier(&tokens[i].text) || i > 0 && tokens[i - 1].text == "." {
            i += 1;
            continue;
        }
        if i > 0
            && matches!(
                tokens[i - 1].text.as_str(),
                "class" | "interface" | "object"
            )
        {
            i += 1;
            continue;
        }
        let (name, mut end) = qualified(tokens, i);
        let mut resolved = context.resolve(&name, classes);
        if !known.contains(&resolved) {
            for candidate in (i + 1..end.min(i + 128))
                .rev()
                .filter(|j| tokens[*j].text == ".")
            {
                let prefix = tokens[i..candidate]
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<String>();
                let target = context.resolve(&prefix, classes);
                if known.contains(&target) {
                    resolved = target;
                    end = candidate;
                    break;
                }
            }
        }
        if known.contains(&resolved)
            && !(tokens.get(end).is_some_and(|t| t.text == ".")
                && tokens.get(end + 1).is_some_and(|t| t.text == "class"))
        {
            let constructed = tokens.get(end).is_some_and(|t| t.text == "(")
                && (i > 0 && tokens[i - 1].text == "new"
                    || file.extension().is_some_and(|e| e == "kt"));
            let kind = if constructed {
                "construction"
            } else if i > 0
                && matches!(tokens[i - 1].text.as_str(), "extends" | ":")
                && context.classes.iter().any(|c| c.start < i && i < c.end)
            {
                "type / inheritance"
            } else {
                "type reference"
            };
            let symbol = if tokens.get(end).is_some_and(|t| identifier(&t.text)) {
                Some(tokens[end].text.clone())
            } else if constructed {
                tokens[..i]
                    .iter()
                    .rposition(|t| matches!(t.text.as_str(), "=" | ";" | "{" | "}"))
                    .filter(|&j| tokens[j].text == "=" && j > 0)
                    .and_then(|j| tokens.get(j - 1))
                    .filter(|t| identifier(&t.text))
                    .map(|t| t.text.clone())
            } else {
                None
            };
            entries.push(entry(
                file,
                code,
                Location {
                    offset: tokens[i].start,
                    line: tokens[i].line,
                },
                context.owner(i),
                resolved,
                kind,
                symbol,
            ));
        }
        i = end.max(i + 1);
    }
    entries
}
fn xml_entries(file: &Path, code: &str, known: &BTreeSet<String>) -> Result<Vec<Entry>> {
    let doc = roxmltree::Document::parse(code)?;
    let mut entries = vec![];
    for node in doc.descendants().filter(|n| n.is_element()) {
        if entries.len() > MAX_ITEMS {
            break;
        }
        let name = if node.has_tag_name("view") {
            node.attribute("class").unwrap_or("")
        } else {
            node.tag_name().name()
        };
        let resolved = if name == "WebView" { FRAMEWORK } else { name };
        if known.contains(resolved) {
            let id = node
                .attribute(("http://schemas.android.com/apk/res/android", "id"))
                .map(str::to_owned);
            entries.push(entry(
                file,
                code,
                Location {
                    offset: node.range().start,
                    line: doc.text_pos_at(node.range().start).row as usize,
                },
                String::new(),
                resolved.into(),
                "XML layout",
                id,
            ));
        }
    }
    Ok(entries)
}
/// Streaming passes retain only class inheritance, not all source text/constants.
pub fn scan(base: &Path, cancel: &AtomicBool) -> Result<Report> {
    check(cancel)?;
    let root = base.join("Decompiler");
    if root.exists() {
        ensure!(
            fs::symlink_metadata(&root)?.is_dir()
                && fs::canonicalize(&root)?.starts_with(fs::canonicalize(base)?),
            "Decompiler must be a real directory inside the application"
        );
    }
    let mut report = Report {
        version: 1,
        complete: true,
        ..Default::default()
    };
    let mut parents = BTreeMap::new();
    let mut classes = BTreeSet::new();
    let mut failed = BTreeSet::new();
    let mut available = false;
    let source = root.join("sources");
    if source.is_dir() {
        available = true;
        crate::code_tree::visit(&root, cancel, |file| {
            check(cancel)?;
            match read(&root, &file) {
                Ok(code) => {
                    let (_, ctx) = syntax::parse(&code);
                    for c in ctx.classes {
                        classes.insert(c.name);
                    }
                }
                Err(_) => {
                    failed.insert(file);
                }
            }
            Ok(())
        })?;
    } else {
        report.complete = false;
        report.notes.push(
            "Decompiled sources are unavailable; decompile the APK to detect code references."
                .into(),
        );
    }
    if source.is_dir() {
        crate::code_tree::visit(&root, cancel, |file| {
            check(cancel)?;
            if let Ok(code) = read(&root, &file) {
                let (_, ctx) = syntax::parse(&code);
                for c in &ctx.classes {
                    if let Some(parent) = &c.parent {
                        parents.insert(c.name.clone(), ctx.resolve(parent, &classes));
                    }
                }
            }
            Ok(())
        })?;
    }
    let mut reverse: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (child, parent) in parents {
        reverse.entry(parent).or_default().push(child)
    }
    let mut known = BTreeSet::from([FRAMEWORK.into()]);
    let mut queue = VecDeque::from([FRAMEWORK.to_owned()]);
    while let Some(parent) = queue.pop_front() {
        check(cancel)?;
        for child in reverse.get(&parent).into_iter().flatten() {
            if known.insert(child.clone()) {
                queue.push_back(child.clone());
            }
        }
    }
    let mut scan_file = |file: PathBuf, xml: bool| -> Result<()> {
        check(cancel)?;
        match read(&root, &file) {
            Ok(code) => {
                let parsed = if xml {
                    xml_entries(&file, &code, &known)
                } else {
                    let (tokens, context) = syntax::parse(&code);
                    Ok(code_entries(
                        &file, &code, &context, &tokens, &classes, &known,
                    ))
                };
                match parsed {
                    Ok(mut found) => {
                        report.scanned_files += 1;
                        if !found.is_empty() {
                            let source_hash = hash(&code);
                            for item in &mut found {
                                item.source_hash = source_hash.clone();
                            }
                            if report.entries.len() + found.len() > MAX_ITEMS {
                                report.complete = false;
                                found.truncate(MAX_ITEMS.saturating_sub(report.entries.len()));
                            }
                            report.entries.extend(found);
                        }
                    }
                    Err(_) => {
                        failed.insert(file);
                    }
                }
            }
            Err(_) => {
                failed.insert(file);
            }
        }
        Ok(())
    };
    if source.is_dir() {
        crate::code_tree::visit(&root, cancel, |file| scan_file(file, false))?;
    }
    if root.join("resources").is_dir() {
        available = true;
        crate::code_tree::visit_under(&root, "resources", &["xml"], cancel, |file| {
            scan_file(file, true)
        })?;
    }
    report.skipped_files = failed.len();
    report.complete &= available && failed.is_empty();
    if report.skipped_files > 0 {
        report.notes.push(format!(
            "{} files were unreadable, invalid or larger than 2 MiB; coverage is partial.",
            report.skipped_files
        ));
    }
    if report.entries.len() == MAX_ITEMS {
        report.notes.push(
            "Result limit reached (20,000 source references); coverage may be partial.".into(),
        );
    }
    report.entries.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then(a.line.cmp(&b.line))
            .then(a.column.cmp(&b.column))
    });
    check(cancel)?;
    Ok(report)
}
pub fn analyze(base: &Path, cancel: &AtomicBool) -> Result<Report> {
    let report = scan(base, cancel)?;
    check(cancel)?;
    let folder = base.join("Static");
    fs::create_dir_all(&folder)?;
    ensure!(
        fs::canonicalize(&folder)?.starts_with(fs::canonicalize(base)?)
            && fs::symlink_metadata(&folder)?.is_dir(),
        "Static directory is outside application"
    );
    ensure!(
        serde_json::to_vec_pretty(&report)?.len() <= 16 * 1024 * 1024,
        "WebView inventory exceeds 16 MiB"
    );
    crate::api::write_json(&folder.join("webviews.json"), &report)?;
    Ok(report)
}
pub fn load(base: &Path) -> Result<Option<Report>> {
    let path = base.join("Static/webviews.json");
    if !path.exists() {
        return Ok(None);
    }
    ensure!(
        fs::symlink_metadata(&path)?.is_file()
            && fs::metadata(&path)?.len() <= 16 * 1024 * 1024
            && fs::canonicalize(&path)?.starts_with(fs::canonicalize(base)?),
        "Invalid WebView inventory"
    );
    let report: Report = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        report.version == 1 && report.entries.len() <= MAX_ITEMS,
        "Unsupported WebView inventory"
    );
    for entry in &report.entries {
        ensure!(
            !entry.file.is_absolute()
                && entry
                    .file
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                && entry.line > 0
                && entry.column > 0,
            "Invalid WebView source reference"
        );
    }
    Ok(Some(report))
}
#[cfg(test)]
mod tests;
