use crate::input::Input;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Projects,
    Picker,
    AppInfo,
    FileInfo,
    Components,
    Permissions,
    Details,
    Files,
    Code,
    DynamicCode,
    Global,
    FileGlobal,
    DeviceFiles,
    DeviceCode,
    DeviceGlobal,
    Memory,
}
impl Scope {
    /// Lists/tables filter while editing; content searches remain explicitly submitted.
    pub fn live_filter(self) -> bool {
        !matches!(
            self,
            Self::Code | Self::DynamicCode | Self::Global | Self::DeviceCode | Self::DeviceGlobal
        )
    }
    pub fn background_filter(self) -> bool {
        matches!(self, Self::Files | Self::FileGlobal | Self::DeviceFiles)
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Picker => "APK browser",
            Self::AppInfo => "Application Info",
            Self::FileInfo => "File Info",
            Self::Components => "Main Components",
            Self::Permissions => "Permissions",
            Self::Details => "Component details",
            Self::Files => "Decompiled files",
            Self::Code => "Current file",
            Self::DynamicCode => "Current Frida script",
            Self::FileGlobal => "Decompiled files · project search",
            Self::Global => "All decompiled files",
            Self::DeviceFiles => "Device files",
            Self::DeviceCode => "Device preview",
            Self::DeviceGlobal => "Search app data",
            Self::Memory => "Memory Scanner",
        }
    }
}
#[derive(Clone, Debug)]
pub enum Target {
    Project(usize),
    Picker(usize),
    Field(usize, usize),
    Component(usize),
    Permission(usize),
    Detail(usize),
    File(PathBuf, Option<usize>, usize),
    Device(String, crate::device::Kind, Option<usize>, usize),
    Memory(usize),
    Dynamic {
        tab: u64,
        script: String,
        hash: String,
        line: usize,
        byte: usize,
        column: usize,
    },
    Annotation(PathBuf, u64),
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub label: String,
    pub preview: String,
    pub target: Target,
    pub annotation: Option<crate::annotations::Category>,
}
#[derive(Default)]
pub struct Batch {
    pub hits: Vec<Hit>,
    pub skipped: usize,
    pub limited: bool,
}
pub struct Search {
    pub scope: Scope,
    pub input: Input,
    pub editing: bool,
    pub selected: usize,
    pub batch: Batch,
    pub receiver: Option<mpsc::Receiver<Batch>>,
    pub cancel: Arc<AtomicBool>,
    pub running: bool,
    pub pending: Option<Instant>,
    pub context_width: u16,
    pub submitted: bool,
    pub origin: Option<(usize, usize)>,
    pub previewed: Option<usize>,
}
impl Search {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            input: Input::default(),
            editing: true,
            selected: 0,
            batch: Batch::default(),
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
            running: false,
            pending: None,
            context_width: 40,
            submitted: false,
            origin: None,
            previewed: None,
        }
    }
    pub fn schedule_filter(&mut self) {
        self.stop();
        self.editing = true;
        self.submitted = true;
        self.running = true;
        self.pending = Some(Instant::now() + Duration::from_millis(100));
    }
    pub fn filter_due(&self) -> bool {
        self.pending
            .is_some_and(|deadline| Instant::now() >= deadline)
    }
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.receiver = None;
        self.pending = None;
        self.running = false;
        self.batch = Batch::default();
        self.selected = 0;
        self.previewed = None;
        self.submitted = false;
    }
    pub fn scan(&mut self, roots: Vec<PathBuf>) {
        self.stop();
        self.batch = Batch::default();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let query = self.input.value.clone();
        let scope = self.scope;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.running = true;
        self.submitted = true;
        thread::spawn(move || {
            let _ = tx.send(
                if scope == Scope::FileGlobal && annotation_query(&query).is_some() {
                    crate::annotations::search_all(
                        &roots,
                        annotation_query(&query).unwrap(),
                        &cancel,
                    )
                } else {
                    scan(
                        &roots,
                        &query,
                        matches!(scope, Scope::Global | Scope::FileGlobal),
                        &cancel,
                    )
                },
            );
        });
    }
    pub fn scan_device(&mut self, client: crate::device::Client) {
        self.stop();
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let query = self.input.value.clone();
        let contents = self.scope == Scope::DeviceGlobal;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.running = true;
        self.submitted = true;
        thread::spawn(move || {
            let _ = tx.send(crate::device::search_files(
                &client, &query, contents, &cancel,
            ));
        });
    }
    pub fn poll(&mut self) {
        if let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(batch) => {
                    self.batch = batch;
                    self.receiver = None;
                    self.running = false;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.receiver = None;
                    self.running = false;
                }
                _ => {}
            }
        }
    }
}
impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
pub fn ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    let mut lower = String::new();
    let mut map = vec![];
    for (index, c) in text.char_indices() {
        for lowered in c.to_lowercase() {
            for _ in 0..lowered.len_utf8() {
                map.push(index);
            }
            lower.push(lowered);
        }
    }
    let query = query.to_lowercase();
    lower
        .match_indices(&query)
        .map(|(start, _)| {
            let from = map[start];
            let last = map[start + query.len() - 1];
            let end = last + text[last..].chars().next().unwrap().len_utf8();
            from..end
        })
        .collect()
}
pub fn column(text: &str, query: &str) -> Option<usize> {
    let range = ranges(text, query).into_iter().next()?;
    Some(unicode_width::UnicodeWidthStr::width(&text[..range.start]))
}
pub fn hit(label: String, preview: String, target: Target) -> Hit {
    Hit {
        label,
        preview: preview
            .chars()
            .filter(|c| !c.is_control())
            .take(180)
            .collect(),
        target,
        annotation: None,
    }
}
pub fn scan(roots: &[PathBuf], query: &str, contents: bool, cancel: &AtomicBool) -> Batch {
    let mut batch = Batch::default();
    if query.is_empty() {
        return batch;
    }
    let mut visited = 0;
    fn walk(
        path: &Path,
        root: &Path,
        query: &str,
        contents: bool,
        cancel: &AtomicBool,
        visited: &mut usize,
        batch: &mut Batch,
    ) {
        if cancel.load(Ordering::Relaxed) || batch.limited {
            return;
        }
        if path
            .strip_prefix(root)
            .is_ok_and(|p| p.components().count() > 64)
        {
            batch.skipped += 1;
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            batch.skipped += 1;
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if cancel.load(Ordering::Relaxed) || batch.limited {
                return;
            }
            *visited += 1;
            if *visited > 50000 {
                batch.limited = true;
                return;
            }
            let Ok(kind) = entry.file_type() else {
                batch.skipped += 1;
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if entry.file_name() == "Annotations" && path.parent() == Some(root) {
                    continue;
                }
                walk(&path, root, query, contents, cancel, visited, batch);
                continue;
            }
            if entry.file_name().to_string_lossy().starts_with(".f1-") {
                continue;
            }
            if !kind.is_file()
                || entry.file_name() == "jadx.log"
                || entry.file_name() == "status.txt"
                || entry.file_name() == "editor-state.json"
            {
                continue;
            }
            let label = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            let label = if contents {
                format!(
                    "{}/{}",
                    root.parent()
                        .and_then(|p| p.file_name())
                        .unwrap_or_default()
                        .to_string_lossy(),
                    label
                )
            } else {
                label
            };
            if !contents {
                if column(&label, query).is_some() {
                    batch
                        .hits
                        .push(hit(label, String::new(), Target::File(path, None, 0)));
                }
            } else {
                if entry
                    .metadata()
                    .map(|m| m.len() > 2 * 1024 * 1024)
                    .unwrap_or(true)
                {
                    batch.skipped += 1;
                    continue;
                }
                let Ok(bytes) = fs::read(&path) else {
                    batch.skipped += 1;
                    continue;
                };
                if bytes.contains(&0) {
                    batch.skipped += 1;
                    continue;
                }
                let Ok(text) = String::from_utf8(bytes) else {
                    batch.skipped += 1;
                    continue;
                };
                for (line, text) in text.lines().enumerate() {
                    let text = text.replace('\t', "    ");
                    if let Some(column) = column(&text, query) {
                        batch.hits.push(hit(
                            format!("{}:{}", label, line + 1),
                            text.to_owned(),
                            Target::File(path.clone(), Some(line), column),
                        ));
                        if batch.hits.len() >= 1000 {
                            batch.limited = true;
                            return;
                        }
                    }
                }
            }
            if batch.hits.len() >= 1000 {
                batch.limited = true;
                return;
            }
        }
    }
    for root in roots {
        walk(
            root,
            root,
            query,
            contents,
            cancel,
            &mut visited,
            &mut batch,
        );
        if batch.limited {
            break;
        }
    }
    batch
}
pub fn annotation_query(query: &str) -> Option<&str> {
    let query = query.trim();
    [
        "-highlights",
        "-annotations",
        "--highlights",
        "--annotations",
    ]
    .iter()
    .find_map(|keyword| {
        query
            .strip_prefix(keyword)
            .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            .map(str::trim)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recursive_names_and_literal_content_search() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("nested")).unwrap();
        fs::write(
            temp.path().join("nested/Main.java"),
            "class Main {\n String value = \"BaNkApp\";\n}",
        )
        .unwrap();
        fs::write(temp.path().join("binary.png"), [0, 1, 2]).unwrap();
        let roots = vec![temp.path().to_path_buf()];
        let cancel = AtomicBool::new(false);
        assert_eq!(scan(&roots, "main.java", false, &cancel).hits.len(), 1);
        let batch = scan(&roots, "bankapp", true, &cancel);
        assert_eq!(batch.hits.len(), 1);
        assert_eq!(batch.skipped, 1);
        assert!(matches!(batch.hits[0].target, Target::File(_, Some(1), _)));
        assert!(scan(&roots, "[regex]", true, &cancel).hits.is_empty());
        cancel.store(true, Ordering::Relaxed);
        assert!(scan(&roots, "Main", true, &cancel).hits.is_empty());
    }
}
