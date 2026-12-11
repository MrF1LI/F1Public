use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
const PREVIEW_LIMIT: usize = 2 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Directory,
    File,
    Link,
    Other,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub kind: Kind,
}
#[derive(Clone, Debug)]
pub enum Access {
    Shell,
    RunAs,
    Su,
}
impl Access {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Shell => "adbd root",
            Self::RunAs => "run-as",
            Self::Su => "su root",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Client {
    pub adb: PathBuf,
    pub serial: String,
    pub package: String,
    pub root: String,
    pub access: Access,
}
pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
pub fn adb_path() -> PathBuf {
    if let Some(path) = std::env::var_os("F1_ADB") {
        return path.into();
    }
    let mut roots: Vec<PathBuf> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(std::env::var_os)
        .map(Into::into)
        .collect();
    if let Some(home) = dirs::home_dir() {
        roots.extend([home.join("Library/Android/sdk"), home.join("Android/Sdk")]);
    }
    roots
        .into_iter()
        .map(|p| p.join("platform-tools/adb"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| "adb".into())
}
pub fn output(adb: &Path, args: &[String], cancel: &AtomicBool) -> Result<Vec<u8>> {
    timed_output(adb, args, cancel, Duration::from_secs(15))
}
pub fn timed_output(
    adb: &Path,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<Vec<u8>> {
    process_output(adb, args, cancel, timeout, 8 * 1024 * 1024, "ADB")
}
pub(crate) fn process_output(
    adb: &Path,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Duration,
    limit: usize,
    label: &str,
) -> Result<Vec<u8>> {
    ensure!(
        !cancel.load(Ordering::Relaxed),
        "Device operation cancelled"
    );
    let mut child = Command::new(adb)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!(
                "Cannot start {label} ({}); check its installation or executable setting",
                adb.display()
            )
        })?;
    let oversized = Arc::new(AtomicBool::new(false));
    fn reader(
        mut input: impl Read + Send + 'static,
        limit: usize,
        oversized: Arc<AtomicBool>,
    ) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut out = vec![];
            let mut buf = [0; 8192];
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                let available = limit.saturating_sub(out.len());
                out.extend_from_slice(&buf[..n.min(available)]);
                if n > available {
                    oversized.store(true, Ordering::Relaxed);
                }
            }
            Ok(out)
        })
    }
    let stdout = reader(
        child.stdout.take().context("ADB stdout unavailable")?,
        limit,
        oversized.clone(),
    );
    let stderr = reader(
        child.stderr.take().context("ADB stderr unavailable")?,
        64 * 1024,
        oversized.clone(),
    );
    let deadline = Instant::now() + timeout;
    let mut reason = None;
    let status = loop {
        if cancel.load(Ordering::Relaxed)
            || Instant::now() > deadline
            || oversized.load(Ordering::Relaxed)
        {
            reason = Some(if cancel.load(Ordering::Relaxed) {
                "Device operation cancelled"
            } else if oversized.load(Ordering::Relaxed) {
                "ADB output exceeded safe preview limit"
            } else {
                "ADB timed out; check the device connection or root authorization"
            });
            let _ = child.kill();
            break child.wait()?;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let out = stdout
        .join()
        .map_err(|_| anyhow::anyhow!("ADB reader stopped"))??;
    let error = stderr
        .join()
        .map_err(|_| anyhow::anyhow!("ADB reader stopped"))??;
    if let Some(reason) = reason {
        bail!(reason);
    }
    ensure!(
        status.success(),
        "{label}: {}",
        String::from_utf8_lossy(if error.is_empty() { &out } else { &error }).trim()
    );
    Ok(out)
}
pub fn select_serial(text: &str, requested: Option<&str>) -> Result<String> {
    let devices: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let serial = words.next()?;
            let state = words.next()?;
            (!line.starts_with("List ")).then_some((serial, state))
        })
        .collect();
    if let Some(requested) = requested {
        ensure!(
            devices
                .iter()
                .any(|(s, state)| *s == requested && *state == "device"),
            "Requested Android device is unavailable or unauthorized: {requested}"
        );
        return Ok(requested.into());
    }
    let ready: Vec<_> = devices
        .iter()
        .filter(|(_, state)| *state == "device")
        .collect();
    ensure!(
        !ready.is_empty(),
        "No authorized Android device. Connect/unlock it and check adb devices (offline/unauthorized devices cannot be browsed)"
    );
    ensure!(
        ready.len() == 1,
        "Multiple Android devices connected. Set ANDROID_SERIAL to choose one"
    );
    Ok(ready[0].0.into())
}
pub fn connected_serial(cancel: &AtomicBool) -> Result<String> {
    connected_serial_for(None, cancel)
}
pub fn connected_serial_for(requested: Option<&str>, cancel: &AtomicBool) -> Result<String> {
    let out = output(&adb_path(), &["devices".into()], cancel)?;
    select_serial(
        &String::from_utf8_lossy(&out),
        requested.or(std::env::var("ANDROID_SERIAL").ok().as_deref()),
    )
}
impl Client {
    pub fn connect(package: &str, cancel: &AtomicBool) -> Result<Self> {
        Self::connect_with(
            adb_path(),
            package,
            std::env::var("ANDROID_SERIAL").ok().as_deref(),
            cancel,
        )
    }
    pub fn connect_with(
        adb: PathBuf,
        package: &str,
        requested: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        ensure!(
            !package.is_empty()
                && package
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._".contains(&b))
                && !package.split('.').any(|p| p.is_empty()),
            "Invalid Android package"
        );
        let devices = output(&adb, &["devices".into()], cancel)?;
        let serial = select_serial(&String::from_utf8_lossy(&devices), requested)?;
        let mut client = Self {
            adb,
            serial,
            package: package.into(),
            root: format!("/data/data/{package}"),
            access: Access::Shell,
        };
        if client
            .run("id -u", cancel)
            .is_ok_and(|out| String::from_utf8_lossy(&out).trim() == "0")
        {
            return Ok(client);
        }
        client.access = Access::RunAs;
        if client.run("id -u", cancel).is_ok() {
            return Ok(client);
        }
        client.access = Access::Shell;
        if client.run("command -v su", cancel).is_ok() {
            client.access = Access::Su;
            if client
                .run("id -u", cancel)
                .is_ok_and(|out| String::from_utf8_lossy(&out).trim() == "0")
            {
                return Ok(client);
            }
        }
        bail!(
            "App data is inaccessible. {package} must be installed and debuggable for run-as, or the device must provide authorized root access. F1 does not root/restart adbd"
        )
    }
    pub fn valid_path(&self, path: &str) -> bool {
        (path == self.root
            || path
                .strip_prefix(&self.root)
                .is_some_and(|s| s.starts_with('/')))
            && !path.split('/').any(|p| p == ".." || p == ".")
            && !path.contains('\0')
    }
    pub fn run(&self, script: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
        self.run_limited(script, cancel, 8 * 1024 * 1024)
    }
    fn run_limited(&self, script: &str, cancel: &AtomicBool, limit: usize) -> Result<Vec<u8>> {
        let shell = format!("sh -c {}", quote(script));
        let command = match self.access {
            Access::Shell => shell,
            Access::RunAs => format!("run-as {} {shell}", quote(&self.package)),
            Access::Su => format!("su -c {}", quote(&shell)),
        };
        process_output(
            &self.adb,
            &[
                "-s".into(),
                self.serial.clone(),
                "shell".into(),
                "-T".into(),
                command,
            ],
            cancel,
            Duration::from_secs(30),
            limit,
            "ADB",
        )
    }
    pub fn list(&self, path: &str, cancel: &AtomicBool) -> Result<Vec<Entry>> {
        ensure!(
            self.valid_path(path),
            "Path is outside the selected application's data directory"
        );
        let script = format!(
            "cd {} || exit 1; for item in .[!.]* ..?* *; do [ -e \"$item\" ] || [ -L \"$item\" ] || continue; if [ -L \"$item\" ]; then kind=l; elif [ -d \"$item\" ]; then kind=d; elif [ -f \"$item\" ]; then kind=f; else kind=o; fi; printf '%s\\000%s\\000' \"$kind\" \"$item\"; done",
            quote(path)
        );
        parse_entries(path, &self.run(&script, cancel)?)
    }
    pub fn preview(&self, path: &str, cancel: &AtomicBool) -> Result<Preview> {
        let data = self.read(path, cancel)?;
        let highlighted = crate::highlight::lines(
            Path::new(if data.binary {
                "binary.txt"
            } else {
                &data.path
            }),
            &data.code,
        );
        Ok(Preview {
            path: data.path,
            code: data.code,
            highlighted,
            binary: data.binary,
            truncated: data.truncated,
            jump: None,
            sqlite: data.snapshot,
        })
    }
    pub fn read(&self, path: &str, cancel: &AtomicBool) -> Result<PreviewData> {
        ensure!(
            self.valid_path(path) && path != self.root,
            "Path is outside app data"
        );
        let script = format!(
            "[ ! -L {p} ] && [ -f {p} ] || exit 1; head -c {limit} {p}",
            p = quote(path),
            limit = PREVIEW_LIMIT + 1
        );
        let mut bytes = self.run(&script, cancel)?;
        if bytes.starts_with(b"SQLite format 3\0") {
            let snapshot = self.sqlite_snapshot(path, cancel)?;
            let page = snapshot.page.clone();
            return Ok(PreviewData {
                path: path.into(),
                code: page.lines(),
                binary: false,
                truncated: page.preview_limited(),
                sqlite: Some(page),
                snapshot: Some(snapshot),
            });
        }
        let truncated = bytes.len() > PREVIEW_LIMIT;
        bytes.truncate(PREVIEW_LIMIT);
        let text = match std::str::from_utf8(&bytes) {
            Ok(text) => Some(text.to_owned()),
            Err(error) if truncated && error.error_len().is_none() => {
                Some(String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned())
            }
            _ => None,
        }
        .filter(|text| !text.contains('\0'));
        let binary = text.is_none();
        let code = if let Some(text) = text {
            text.lines()
                .map(|line| {
                    line.replace('\t', "    ")
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect()
                })
                .collect()
        } else {
            let mut code = vec![if bytes.starts_with(b"SQLite format 3") {
                "SQLite database · hexadecimal preview (up to 64 KiB)".into()
            } else {
                "Binary file · hexadecimal preview (up to 64 KiB)".into()
            }];
            for (offset, chunk) in bytes
                .iter()
                .take(64 * 1024)
                .copied()
                .collect::<Vec<_>>()
                .chunks(16)
                .enumerate()
            {
                code.push(format!(
                    "{:08x}  {:<48}  {}",
                    offset * 16,
                    chunk
                        .iter()
                        .map(|b| format!("{b:02x} "))
                        .collect::<String>(),
                    chunk
                        .iter()
                        .map(|b| if b.is_ascii_graphic() || *b == b' ' {
                            *b as char
                        } else {
                            '.'
                        })
                        .collect::<String>()
                ));
            }
            code
        };
        Ok(PreviewData {
            path: path.into(),
            code,
            binary,
            truncated,
            sqlite: None,
            snapshot: None,
        })
    }
}
pub fn parse_entries(parent: &str, bytes: &[u8]) -> Result<Vec<Entry>> {
    let parts: Vec<_> = bytes.split(|b| *b == 0).collect();
    ensure!(
        parts.last().is_some_and(|p| p.is_empty()),
        "Unexpected ADB directory response"
    );
    let mut entries = vec![];
    for pair in parts[..parts.len() - 1].chunks(2) {
        ensure!(pair.len() == 2, "Truncated ADB listing");
        let name = String::from_utf8(pair[1].to_vec())
            .context("Non-UTF-8 device filename cannot be opened")?;
        ensure!(
            !name.is_empty() && !name.contains('/') && name != "." && name != "..",
            "Invalid device filename"
        );
        let kind = match pair[0] {
            b"d" => Kind::Directory,
            b"f" => Kind::File,
            b"l" => Kind::Link,
            b"o" => Kind::Other,
            _ => bail!("Invalid ADB file type"),
        };
        entries.push(Entry {
            path: format!("{parent}/{name}"),
            name,
            kind,
        });
    }
    entries.sort_by_key(|e| (e.kind != Kind::Directory, e.name.to_lowercase()));
    Ok(entries)
}
#[derive(Debug, serde::Serialize)]
pub struct PreviewData {
    pub path: String,
    pub code: Vec<String>,
    pub binary: bool,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sqlite: Option<crate::sqlite::Page>,
    #[serde(skip)]
    pub snapshot: Option<crate::sqlite::Snapshot>,
}
#[derive(Default)]
pub struct Preview {
    pub path: String,
    pub code: Vec<String>,
    pub highlighted: Vec<ratatui::text::Line<'static>>,
    pub binary: bool,
    pub truncated: bool,
    pub jump: Option<(usize, usize)>,
    pub sqlite: Option<crate::sqlite::Snapshot>,
}
pub enum Reply {
    Connected(Client, Vec<Entry>),
    Listed(String, Vec<Entry>),
    Read(Preview),
    Revealed(Vec<(String, Vec<Entry>)>, String, Option<Preview>),
}
#[derive(Default)]
pub struct Device {
    pub requested: Option<String>,
    pub package: String,
    pub client: Option<Client>,
    pub children: HashMap<String, Vec<Entry>>,
    pub expanded: HashSet<String>,
    pub nodes: Vec<(Entry, usize)>,
    pub selected: usize,
    pub preview: Preview,
    pub scroll: usize,
    pub column: usize,
    pub busy: bool,
    pub error: Option<String>,
    pub status: String,
    receiver: Option<mpsc::Receiver<Result<Reply, String>>>,
    cancel: Arc<AtomicBool>,
}
impl Device {
    pub fn start(&mut self, work: impl FnOnce(Arc<AtomicBool>) -> Result<Reply> + Send + 'static) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.busy = true;
        self.error = None;
        thread::spawn(move || {
            let _ = tx.send(work(cancel).map_err(|e| format!("{e:#}")));
        });
    }
    pub fn connect(&mut self, package: String) {
        let requested = self.requested.clone();
        *self = Self::default();
        self.requested = requested.clone();
        self.package = package.clone();
        self.status = "Connecting to Android…".into();
        self.start(move |cancel| {
            let client = Client::connect_with(
                adb_path(),
                &package,
                requested
                    .as_deref()
                    .or(std::env::var("ANDROID_SERIAL").ok().as_deref()),
                &cancel,
            )?;
            let entries = client.list(&client.root, &cancel)?;
            Ok(Reply::Connected(client, entries))
        });
    }
    pub fn list(&mut self, path: String) {
        if let Some(client) = self.client.clone() {
            self.status = format!("Listing {path}…");
            self.start(move |cancel| Ok(Reply::Listed(path.clone(), client.list(&path, &cancel)?)));
        }
    }
    pub fn read(&mut self, path: String) {
        if let Some(client) = self.client.clone() {
            self.status = "Loading device file…".into();
            self.preview = Preview::default();
            self.scroll = 0;
            self.column = 0;
            self.start(move |cancel| Ok(Reply::Read(client.preview(&path, &cancel)?)));
        }
    }
    pub fn reveal(&mut self, path: String, kind: Kind, line: Option<usize>, column: usize) {
        if let Some(client) = self.client.clone() {
            self.status = "Opening device search result…".into();
            self.start(move |cancel| {
                ensure!(client.valid_path(&path), "Path is outside app data");
                let mut directories = vec![];
                let mut current = client.root.clone();
                directories.push((current.clone(), client.list(&current, &cancel)?));
                let relative = path
                    .strip_prefix(&client.root)
                    .context("Invalid app path")?
                    .trim_start_matches('/');
                let parts: Vec<_> = relative.split('/').collect();
                let count = parts
                    .len()
                    .saturating_sub(usize::from(kind != Kind::Directory));
                for part in parts.into_iter().take(count) {
                    current.push('/');
                    current.push_str(part);
                    directories.push((current.clone(), client.list(&current, &cancel)?));
                }
                let preview = if kind == Kind::File {
                    let mut preview = client.preview(&path, &cancel)?;
                    preview.jump = line.map(|l| (l, column));
                    Some(preview)
                } else {
                    None
                };
                Ok(Reply::Revealed(directories, path, preview))
            });
        }
    }
    fn apply_preview(&mut self, preview: Preview) {
        self.status = if let Some(snapshot) = &preview.sqlite {
            format!(
                "SQLite · {} · {} rows on this page",
                snapshot.page.table,
                snapshot.page.rows.len()
            )
        } else {
            format!(
                "{}{}",
                if preview.binary {
                    "Binary/hex preview"
                } else {
                    "Device file loaded"
                },
                if preview.truncated {
                    " · first 2 MiB"
                } else {
                    ""
                }
            )
        };
        let jump = preview.jump;
        self.preview = preview;
        self.scroll = jump
            .map(|(line, _)| line)
            .unwrap_or(0)
            .min(self.preview.code.len().saturating_sub(1));
        self.column = jump
            .map(|(_, column)| column.saturating_sub(8))
            .unwrap_or(0);
    }
    pub fn poll(&mut self) -> Option<String> {
        let reply = match self.receiver.as_ref()?.try_recv() {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Disconnected) => Err("Device worker stopped".into()),
            Err(_) => return None,
        };
        self.receiver = None;
        self.busy = false;
        match reply {
            Ok(Reply::Connected(client, entries)) => {
                self.status = format!(
                    "{} · {} · {}",
                    client.serial,
                    client.access.label(),
                    client.root
                );
                self.expanded.insert(client.root.clone());
                self.children.insert(client.root.clone(), entries);
                self.client = Some(client);
                self.rebuild();
            }
            Ok(Reply::Listed(path, entries)) => {
                self.children.insert(path.clone(), entries);
                self.expanded.insert(path);
                self.rebuild();
                self.status = "Directory loaded".into();
            }
            Ok(Reply::Read(preview)) => self.apply_preview(preview),
            Ok(Reply::Revealed(directories, path, preview)) => {
                for (dir, entries) in directories {
                    self.expanded.insert(dir.clone());
                    self.children.insert(dir, entries);
                }
                self.rebuild();
                if let Some(index) = self.nodes.iter().position(|(entry, _)| entry.path == path) {
                    self.selected = index;
                }
                if let Some(preview) = preview {
                    self.apply_preview(preview);
                } else {
                    self.status = "Directory loaded".into();
                }
            }
            Err(error) => {
                self.error = Some(error.clone());
                self.status = error;
            }
        }
        Some(self.status.clone())
    }
    pub fn rebuild(&mut self) {
        self.nodes.clear();
        fn visit(path: &str, depth: usize, device: &Device, out: &mut Vec<(Entry, usize)>) {
            if depth > 64 {
                return;
            }
            if let Some(entries) = device.children.get(path) {
                for e in entries {
                    out.push((e.clone(), depth));
                    if e.kind == Kind::Directory && device.expanded.contains(&e.path) {
                        visit(&e.path, depth + 1, device, out);
                    }
                }
            }
        }
        let mut nodes = vec![];
        if let Some(client) = &self.client {
            visit(&client.root, 0, self, &mut nodes);
        }
        self.nodes = nodes;
        self.selected = self.selected.min(self.nodes.len().saturating_sub(1));
    }
    pub fn activate(&mut self) {
        if self.busy {
            return;
        }
        if let Some((entry, _)) = self.nodes.get(self.selected).cloned() {
            match entry.kind {
                Kind::Directory => {
                    if self.expanded.remove(&entry.path) {
                        self.rebuild();
                    } else if self.children.contains_key(&entry.path) {
                        self.expanded.insert(entry.path);
                        self.rebuild();
                    } else {
                        self.list(entry.path);
                    }
                }
                Kind::File => self.read(entry.path),
                Kind::Other => {
                    self.status = "Special filesystem entries cannot be previewed".into();
                }
                Kind::Link => {
                    self.status = "Symbolic links are listed but not followed".into();
                }
            }
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
pub fn search_files(
    client: &Client,
    query: &str,
    contents: bool,
    cancel: &AtomicBool,
) -> crate::search::Batch {
    use crate::search::{self, Batch, Target};
    let mut batch = Batch::default();
    let mut queue = vec![client.root.clone()];
    let mut visited = 0;
    while let Some(dir) = queue.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let entries = match client.list(&dir, cancel) {
            Ok(entries) => entries,
            Err(_) => {
                batch.skipped += 1;
                continue;
            }
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            visited += 1;
            if visited > 5000 {
                batch.limited = true;
                return batch;
            }
            if contents && matches!(entry.kind, Kind::Link | Kind::Other) {
                continue;
            }
            let relative = entry
                .path
                .strip_prefix(&client.root)
                .unwrap_or(&entry.path)
                .trim_start_matches('/');
            if !contents && search::column(relative, query).is_some() {
                batch.hits.push(search::hit(
                    relative.into(),
                    if entry.kind == Kind::Directory {
                        "Directory".into()
                    } else {
                        "File".into()
                    },
                    Target::Device(entry.path.clone(), entry.kind, None, 0),
                ));
            }
            if entry.kind == Kind::Directory {
                if entry.path.matches('/').count() < 68 {
                    queue.push(entry.path);
                }
                continue;
            }
            if contents {
                match client.preview(&entry.path, cancel) {
                    Ok(preview) if !preview.binary => {
                        for (line, text) in preview.code.iter().enumerate() {
                            if let Some(column) = search::column(text, query) {
                                batch.hits.push(search::hit(
                                    format!("{relative}:{}", line + 1),
                                    text.clone(),
                                    Target::Device(
                                        entry.path.clone(),
                                        Kind::File,
                                        Some(line),
                                        column,
                                    ),
                                ));
                                if batch.hits.len() >= 1000 {
                                    batch.limited = true;
                                    return batch;
                                }
                            }
                        }
                        if preview.truncated {
                            batch.skipped += 1;
                        }
                    }
                    _ => batch.skipped += 1,
                }
            }
            if batch.hits.len() >= 1000 {
                batch.limited = true;
                return batch;
            }
        }
    }
    batch
}

impl Client {
    pub fn sqlite_snapshot(
        &self,
        path: &str,
        cancel: &AtomicBool,
    ) -> Result<crate::sqlite::Snapshot> {
        ensure!(
            self.valid_path(path) && path != self.root,
            "Path is outside app data"
        );
        crate::sqlite::Snapshot::capture(
            |wal| {
                let file = if wal {
                    format!("{path}-wal")
                } else {
                    path.into()
                };
                let script = format!(
                    "[ ! -L {p} ] || exit 1; if [ -f {p} ]; then head -c {n} {p}; fi",
                    p = quote(&file),
                    n = crate::sqlite::MAX_SNAPSHOT + 1
                );
                let data = self.run_limited(&script, cancel, crate::sqlite::MAX_SNAPSHOT + 1)?;
                ensure!(
                    data.len() <= crate::sqlite::MAX_SNAPSHOT,
                    "SQLite snapshot exceeds 64 MiB"
                );
                Ok(data)
            },
            cancel,
        )
    }
}
impl Device {
    pub fn sqlite_page(&mut self, table_delta: isize, page_delta: isize) {
        let Some(mut snapshot) = self.preview.sqlite.clone() else {
            return;
        };
        let path = self.preview.path.clone();
        self.start(move |cancel| {
            snapshot.navigate(table_delta, page_delta, &cancel)?;
            let code = snapshot.page.lines();
            let highlighted = crate::highlight::lines(Path::new("sqlite.txt"), &code);
            Ok(Reply::Read(Preview {
                path,
                code,
                highlighted,
                binary: false,
                truncated: snapshot.page.preview_limited(),
                jump: None,
                sqlite: Some(snapshot),
            }))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn selection_nul_listing_and_path_boundaries() {
        assert_eq!(
            select_serial("List of devices attached\na\tdevice\n", None).unwrap(),
            "a"
        );
        assert!(select_serial("a\tdevice\nb\tdevice\n", None).is_err());
        assert!(select_serial("a\tunauthorized\n", None).is_err());
        assert_eq!(
            select_serial("a\tdevice\nb\tdevice\n", Some("b")).unwrap(),
            "b"
        );
        let entries = parse_entries(
            "/data/data/com.test",
            b"d\0shared_prefs\0f\0odd ' $;name.xml\0l\0link\0o\0socket\0",
        )
        .unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].kind, Kind::Directory);
        assert!(entries.iter().any(|e| e.name == "odd ' $;name.xml"));
        assert!(parse_entries("/root", b"f\0../escape\0").is_err());
        let client = Client {
            adb: "adb".into(),
            serial: "a".into(),
            package: "com.test".into(),
            root: "/data/data/com.test".into(),
            access: Access::Shell,
        };
        assert!(client.valid_path("/data/data/com.test/files/odd ' ; $(echo bad).xml"));
        assert!(!client.valid_path("/data/data/com.test2/file"));
        assert!(!client.valid_path("/data/data/com.test/../secret"));
    }
    #[test]
    #[cfg(unix)]
    fn mock_adb_lists_reads_searches_and_reveals_without_writes() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("app data");
        fs::create_dir_all(root.join("shared_prefs")).unwrap();
        fs::create_dir_all(root.join("cache")).unwrap();
        let filename = "odd ' ; $(echo bad).xml";
        fs::write(
            root.join("shared_prefs").join(filename),
            "<map>\n<string name=\"sample\">DeviceNeedle</string>\n</map>\n",
        )
        .unwrap();
        fs::write(root.join("cache/binary.db"), b"\0binary").unwrap();
        fs::write(root.join(".hidden"), b"hidden").unwrap();
        std::os::unix::fs::symlink("/private/outside", root.join("external-link")).unwrap();
        let adb = temp.path().join("mock-adb");
        let program = format!(
            r#"#!/usr/bin/env python3
import sys,os,shlex
if sys.argv[1:]==['devices']:
 print('List of devices attached\nfixture\tdevice');sys.exit(0)
assert sys.argv[1:5]==['-s','fixture','shell','-T']
command=sys.argv[5]
if 'id -u' in command: print('10001' if command.startswith('run-as ') else '2000');sys.exit(0)
parts=shlex.split(command)
if parts[0]=='run-as':command=shlex.join(parts[2:])
if parts[0]=='su':command=parts[2]
command=command.replace('/data/data/com.test',{})
os.execv('/bin/sh',['sh','-c',command])
"#,
            serde_json::to_string(&root.display().to_string()).unwrap()
        );
        fs::write(&adb, program).unwrap();
        fs::set_permissions(&adb, fs::Permissions::from_mode(0o755)).unwrap();
        let cancel = AtomicBool::new(false);
        let client = Client::connect_with(adb, "com.test", None, &cancel).unwrap();
        assert!(matches!(client.access, Access::RunAs));
        let entries = client.list(&client.root, &cancel).unwrap();
        let mut root_client = client.clone();
        root_client.access = Access::Su;
        assert_eq!(
            root_client.list(&root_client.root, &cancel).unwrap().len(),
            4
        );
        assert_eq!(entries.len(), 4);
        assert!(entries.iter().any(|e| e.name == ".hidden"));
        assert!(entries.iter().any(|e| e.kind == Kind::Link));
        let path = format!("{}/shared_prefs/{filename}", client.root);
        let preview = client.preview(&path, &cancel).unwrap();
        assert!(!preview.binary);
        assert!(preview.code[1].contains("DeviceNeedle"));
        assert!(
            client
                .preview(&format!("{}/cache/binary.db", client.root), &cancel)
                .unwrap()
                .binary
        );
        let found = search_files(&client, "odd", false, &cancel);
        assert_eq!(found.hits.len(), 1);
        let found = search_files(&client, "deviceneedle", true, &cancel);
        assert_eq!(found.hits.len(), 1);
        assert!(matches!(
            &found.hits[0].target,
            crate::search::Target::Device(_, _, Some(1), _)
        ));
        let mut device = Device::default();
        device.client.replace(client);
        device.package.push_str("com.test");
        device.reveal(path.clone(), Kind::File, Some(1), 0);
        let until = Instant::now() + Duration::from_secs(5);
        while device.busy && Instant::now() < until {
            device.poll();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!device.busy);
        assert!(device.error.is_none(), "{:?}", device.error);
        assert_eq!(device.preview.path, path);
        assert_eq!(device.scroll, 1);
        assert!(device.nodes.iter().any(|(e, _)| e.name == filename));
        assert_eq!(
            fs::read_to_string(root.join("shared_prefs").join(filename)).unwrap(),
            "<map>\n<string name=\"sample\">DeviceNeedle</string>\n</map>\n"
        );
    }
}
