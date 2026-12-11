use crate::{device, input::Input};
use anyhow::{Result, ensure};
use regex::{Regex, RegexBuilder};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub const CAPACITY: usize = 50_000;
pub const LEVELS: [&str; 6] = ["Verbose", "Debug", "Info", "Warn", "Error", "Assert"];
pub fn rank(level: char) -> usize {
    match level {
        'D' => 1,
        'I' => 2,
        'W' => 3,
        'E' => 4,
        'F' | 'A' => 5,
        _ => 0,
    }
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct Entry {
    pub time: String,
    pub pid: u32,
    pub tid: u32,
    pub level: char,
    pub tag: String,
    pub message: String,
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .take(16_384)
        .collect()
}
pub fn parse(line: &str) -> Option<Entry> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"^(\d\d-\d\d \d\d:\d\d:\d\d\.\d+)\s+(\d+)\s+(\d+)\s+([VDIWEFA])\s+(.*?):\s?(.*)$",
        )
        .unwrap()
    });
    let c = re.captures(line)?;
    Some(Entry {
        time: c[1].into(),
        pid: c[2].parse().ok()?,
        tid: c[3].parse().ok()?,
        level: c[4].chars().next()?,
        tag: clean(c[5].trim()),
        message: clean(&c[6]),
    })
}
#[derive(Clone)]
enum Pattern {
    Text(String),
    Regex(Regex),
}
impl Pattern {
    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Text(s) => text.to_lowercase().contains(s),
            Self::Regex(re) => re.is_match(text),
        }
    }
}
#[derive(Clone)]
struct Term {
    key: String,
    negative: bool,
    pattern: Pattern,
    minimum: Option<usize>,
}
#[derive(Clone, Default)]
pub struct Filter {
    groups: Vec<Vec<Term>>,
}
impl Filter {
    pub fn compile(query: &str) -> Result<Self> {
        let mut words = vec![];
        let mut word = String::new();
        let mut quote = None;
        let mut escape = false;
        for c in query.chars() {
            if escape {
                if c != '"' && c != '\'' && c != '\\' {
                    word.push('\\');
                }
                word.push(c);
                escape = false;
                continue;
            }
            if c == '\\' {
                escape = true;
                continue;
            }
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                } else {
                    word.push(c);
                }
            } else if c == '"' || c == '\'' {
                quote = Some(c);
            } else if c.is_whitespace() {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            } else {
                word.push(c);
            }
        }
        if escape {
            word.push('\\');
        }
        ensure!(quote.is_none(), "Unclosed quote in Logcat filter");
        if !word.is_empty() {
            words.push(word);
        }
        let mut groups: Vec<Vec<Term>> = vec![];
        for word in words {
            let (negative, word) = word
                .strip_prefix('-')
                .map_or((false, word.as_str()), |w| (true, w));
            let (key, value, regex) = if let Some((key, value)) = word.split_once(':') {
                (key.trim_end_matches('~'), value, key.ends_with('~'))
            } else if let Some(value) = word.strip_prefix('~') {
                ("line", value, true)
            } else {
                ("line", word, false)
            };
            let key = match key {
                "msg" => "message",
                other => other,
            };
            ensure!(
                [
                    "line", "tag", "pid", "tid", "package", "process", "message", "level"
                ]
                .contains(&key),
                "Unknown Logcat filter: {key}"
            );
            ensure!(!value.is_empty(), "Missing value for {key}");
            let minimum = if key == "level" {
                Some(
                    LEVELS
                        .iter()
                        .position(|l| l.eq_ignore_ascii_case(value))
                        .or_else(|| match value.to_ascii_uppercase().as_str() {
                            "V" => Some(0),
                            "D" => Some(1),
                            "I" => Some(2),
                            "W" | "WARNING" => Some(3),
                            "E" => Some(4),
                            "F" | "A" | "FATAL" => Some(5),
                            _ => None,
                        })
                        .ok_or_else(|| anyhow::anyhow!("Unknown log level: {value}"))?,
                )
            } else {
                None
            };
            let pattern = if regex {
                Pattern::Regex(
                    RegexBuilder::new(value)
                        .case_insensitive(true)
                        .size_limit(256 * 1024)
                        .build()?,
                )
            } else {
                Pattern::Text(value.to_lowercase())
            };
            let term = Term {
                key: key.into(),
                negative,
                pattern,
                minimum,
            };
            // Repeated positive keys are alternatives, as in Android Studio. Other terms intersect.
            if !negative
                && key != "line"
                && let Some(group) = groups
                    .iter_mut()
                    .find(|g| !g[0].negative && g[0].key == key)
            {
                group.push(term);
            } else {
                groups.push(vec![term]);
            }
        }
        Ok(Self { groups })
    }
    pub fn matches(&self, e: &Entry, process: &str, packages: &[String]) -> bool {
        self.groups.iter().all(|group| {
            group.iter().any(|t| {
                let matched = match t.key.as_str() {
                    "level" => rank(e.level) >= t.minimum.unwrap_or(0),
                    "pid" => {
                        t.pattern.matches(&e.pid.to_string())
                            && match &t.pattern {
                                Pattern::Text(s) => s == &e.pid.to_string(),
                                _ => true,
                            }
                    }
                    "tid" => {
                        t.pattern.matches(&e.tid.to_string())
                            && match &t.pattern {
                                Pattern::Text(s) => s == &e.tid.to_string(),
                                _ => true,
                            }
                    }
                    "tag" => t.pattern.matches(&e.tag),
                    "message" => t.pattern.matches(&e.message),
                    "package" => match &t.pattern {
                        Pattern::Text(s) if s == "mine" => packages
                            .iter()
                            .any(|p| process == p || process.starts_with(&format!("{p}:"))),
                        _ => t
                            .pattern
                            .matches(process.split(':').next().unwrap_or(process)),
                    },
                    "process" => t.pattern.matches(process),
                    _ => t.pattern.matches(&format!(
                        "{} {}-{} {} {} {} {}",
                        e.time, e.pid, e.tid, e.level, e.tag, process, e.message
                    )),
                };
                matched != t.negative
            })
        })
    }
}
pub enum Event {
    Line(String),
    Processes(HashMap<u32, String>),
    Status(String),
    End(String),
}
pub struct Logcat {
    pub requested: Option<String>,
    pub visible: bool,
    pub focused: bool,
    pub editing: bool,
    pub input: Input,
    pub level: usize,
    pub level_menu: Option<usize>,
    pub paused: bool,
    pub follow: bool,
    pub entries: VecDeque<Entry>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub column: usize,
    pub status: String,
    pub running: bool,
    pub dropped: Arc<AtomicUsize>,
    pub evicted: usize,
    pub processes: HashMap<u32, String>,
    pub packages: Vec<String>,
    pub filter_error: Option<String>,
    filter: Filter,
    dirty: bool,
    receiver: Option<mpsc::Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    workers: Vec<thread::JoinHandle<()>>,
}
impl Default for Logcat {
    fn default() -> Self {
        Self {
            requested: None,
            visible: false,
            focused: false,
            editing: false,
            input: Input::default(),
            level: 0,
            level_menu: None,
            paused: false,
            follow: true,
            entries: VecDeque::new(),
            filtered: vec![],
            selected: 0,
            column: 0,
            status: "Disconnected".into(),
            running: false,
            dropped: Arc::new(AtomicUsize::new(0)),
            evicted: 0,
            processes: HashMap::new(),
            packages: vec![],
            filter_error: None,
            filter: Filter::default(),
            dirty: false,
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
            workers: vec![],
        }
    }
}
impl Logcat {
    pub fn start(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.dropped = Arc::new(AtomicUsize::new(0));
        self.running = true;
        self.status = "Connecting to ADB…".into();
        self.processes.clear();
        self.entries.clear();
        self.filtered.clear();
        self.selected = 0;
        self.evicted = 0;
        self.dirty = true;
        let (tx, rx) = mpsc::sync_channel(2048);
        self.receiver = Some(rx);
        let cancel = self.cancel.clone();
        let dropped = self.dropped.clone();
        self.workers.retain(|worker| !worker.is_finished());
        let requested = self.requested.clone();
        self.workers.push(thread::spawn(move || {
            if let Err(e) = capture_device(requested.as_deref(), false, 500, &cancel, &tx, &dropped)
            {
                let _ = tx.try_send(Event::End(format!("{e:#}")));
            }
        }));
    }
    pub fn shutdown(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        // Closing the receiving side also releases a worker finishing a full stream.
        self.receiver = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
    pub fn close(&mut self) {
        self.visible = false;
        self.focused = false;
        self.editing = false;
        self.level_menu = None;
        self.cancel.store(true, Ordering::Relaxed);
    }
    /// End project-owned capture without waiting for its cancelling worker on the UI thread.
    pub fn reset_project(&mut self) {
        self.close();
        self.receiver = None;
        self.running = false;
        self.clear();
        self.input = Input::default();
        self.filter = Filter::default();
        self.filter_error = None;
        self.level = 0;
        self.paused = false;
        self.follow = true;
        self.column = 0;
        self.processes.clear();
        self.packages.clear();
        self.status = "Logcat closed".into();
        self.dirty = false;
    }
    pub fn apply(&mut self) {
        match Filter::compile(&self.input.value) {
            Ok(f) => {
                self.filter = f;
                self.filter_error = None;
                self.dirty = true;
                self.rebuild();
            }
            Err(e) => self.filter_error = Some(e.to_string()),
        }
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.filtered.clear();
        self.selected = 0;
        self.evicted = 0;
        self.dropped.store(0, Ordering::Relaxed);
    }
    pub fn change_level(&mut self, level: usize) {
        self.level = level.min(5);
        self.dirty = true;
        self.rebuild();
    }
    pub fn resume(&mut self) {
        self.paused = !self.paused;
        if !self.paused {
            self.dirty = true;
            self.rebuild();
        }
    }
    pub fn process(&self, e: &Entry) -> &str {
        self.processes.get(&e.pid).map(String::as_str).unwrap_or("")
    }
    pub fn rebuild(&mut self) {
        if self.paused || !self.dirty {
            return;
        }
        self.filtered = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                rank(e.level) >= self.level
                    && self.filter.matches(e, self.process(e), &self.packages)
            })
            .map(|(i, _)| i)
            .collect();
        if self.follow {
            self.selected = self.filtered.len().saturating_sub(1);
        } else {
            self.selected = self.selected.min(self.filtered.len().saturating_sub(1));
        }
        self.dirty = false;
    }
    pub fn poll(&mut self) {
        if let Some(rx) = &self.receiver {
            for _ in 0..4000 {
                match rx.try_recv() {
                    Ok(Event::Line(line)) => {
                        if let Some(e) = parse(&line) {
                            if self.entries.len() == CAPACITY {
                                self.entries.pop_front();
                                if self.paused {
                                    let first = self.filtered.first() == Some(&0);
                                    self.filtered.retain(|i| *i > 0);
                                    for i in &mut self.filtered {
                                        *i -= 1;
                                    }
                                    if first {
                                        self.selected = self.selected.saturating_sub(1);
                                    }
                                }
                                self.evicted += 1;
                            }
                            self.entries.push_back(e);
                            self.dirty = true;
                        } else if !line.starts_with("---------")
                            && !line.trim().is_empty()
                            && let Some(last) = self.entries.back().cloned()
                        {
                            let mut e = last;
                            e.message = clean(&line);
                            if self.entries.len() == CAPACITY {
                                self.entries.pop_front();
                                if self.paused {
                                    let first = self.filtered.first() == Some(&0);
                                    self.filtered.retain(|i| *i > 0);
                                    for i in &mut self.filtered {
                                        *i -= 1;
                                    }
                                    if first {
                                        self.selected = self.selected.saturating_sub(1);
                                    }
                                }
                                self.evicted += 1;
                            }
                            self.entries.push_back(e);
                            self.dirty = true;
                        }
                    }
                    Ok(Event::Processes(map)) => {
                        self.processes = map;
                        self.dirty = true;
                    }
                    Ok(Event::Status(status)) => self.status = status,
                    Ok(Event::End(status)) => {
                        self.status = status;
                        self.running = false;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.running = false;
                        if self.status.ends_with(" · live") {
                            self.status = "Logcat stream ended · r reconnect".into();
                        }
                        self.receiver = None;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        self.rebuild();
    }
    pub fn move_selection(&mut self, delta: isize) {
        self.follow = false;
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.filtered.len().saturating_sub(1));
    }
    pub fn end(&mut self) {
        self.follow = true;
        self.selected = self.filtered.len().saturating_sub(1);
    }
}
impl Drop for Logcat {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
fn process_map(adb: &std::path::Path, serial: &str, cancel: &AtomicBool) -> HashMap<u32, String> {
    let args = ["-s", serial, "shell", "ps", "-A", "-o", "PID,NAME"].map(str::to_owned);
    device::timed_output(adb, &args, cancel, Duration::from_secs(3))
        .ok()
        .map(|out| {
            String::from_utf8_lossy(&out)
                .lines()
                .filter_map(|l| {
                    let mut p = l.split_whitespace();
                    Some((p.next()?.parse().ok()?, p.next()?.into()))
                })
                .collect()
        })
        .unwrap_or_default()
}
pub fn capture_device(
    requested: Option<&str>,
    dump: bool,
    tail: usize,
    cancel: &AtomicBool,
    tx: &mpsc::SyncSender<Event>,
    dropped: &Arc<AtomicUsize>,
) -> Result<()> {
    let serial = device::connected_serial_for(requested, cancel)?;
    capture_options(
        &device::adb_path(),
        &serial,
        dump,
        tail,
        cancel,
        tx,
        dropped,
    )
}

#[cfg(test)]
fn capture_with(
    adb: &std::path::Path,
    serial: &str,
    cancel: &AtomicBool,
    tx: &mpsc::SyncSender<Event>,
    dropped: &Arc<AtomicUsize>,
) -> Result<()> {
    capture_options(adb, serial, false, 500, cancel, tx, dropped)
}
fn capture_options(
    adb: &std::path::Path,
    serial: &str,
    dump: bool,
    tail: usize,
    cancel: &AtomicBool,
    tx: &mpsc::SyncSender<Event>,
    dropped: &Arc<AtomicUsize>,
) -> Result<()> {
    let _ = tx.send(Event::Processes(process_map(adb, serial, cancel)));
    ensure!(!cancel.load(Ordering::Relaxed), "Logcat stopped");
    let mut command = Command::new(adb);
    command.args(["-s", serial, "logcat", "-v", "threadtime"]);
    if dump {
        command.args(["-d", "-t"]);
    } else {
        command.arg("-T");
    }
    command.arg(tail.to_string()).arg("*:V");
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let send = tx.clone();
    let drops = dropped.clone();
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = vec![];
            let n = reader
                .by_ref()
                .take(16_385)
                .read_until(b'\n', &mut line)
                .unwrap_or(0);
            if n == 0 {
                break;
            }
            let complete = line.ends_with(b"\n");
            if !complete {
                let mut sink = vec![];
                while reader
                    .by_ref()
                    .take(16_385)
                    .read_until(b'\n', &mut sink)
                    .unwrap_or(0)
                    > 0
                {
                    if sink.ends_with(b"\n") {
                        break;
                    }
                    sink.clear();
                }
            }
            let event = Event::Line(String::from_utf8_lossy(&line).trim_end().to_owned());
            match send.try_send(event) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    drops.fetch_add(1, Ordering::Relaxed);
                }
                Err(_) => break,
            }
        }
    });
    let error_reader = thread::spawn(move || {
        let mut out = vec![];
        let mut input = stderr;
        let mut buf = [0; 4096];
        while let Ok(n) = input.read(&mut buf) {
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n.min(65536usize.saturating_sub(out.len()))]);
        }
        out
    });
    let _ = tx.send(Event::Status(format!("{serial} · live")));
    let mut refresh = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            break child.wait()?;
        }
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if refresh.elapsed() > Duration::from_secs(3) {
            let _ = tx.try_send(Event::Processes(process_map(adb, serial, cancel)));
            refresh = Instant::now();
        }
        thread::sleep(Duration::from_millis(40));
    };
    let _ = reader.join();
    let error = error_reader.join().unwrap_or_default();
    let message = if dump && status.success() {
        "Logcat snapshot complete".into()
    } else if cancel.load(Ordering::Relaxed) {
        "Logcat stopped".into()
    } else {
        format!(
            "Logcat disconnected ({status}) · {} · r reconnect",
            String::from_utf8_lossy(&error).trim()
        )
    };
    let _ = tx.try_send(Event::End(message.clone()));
    anyhow::ensure!(
        cancel.load(Ordering::Relaxed) || (dump && status.success()),
        "{message}"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(unix)]
    fn streams_pinned_device_and_stops_child() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let adb = temp.path().join("adb");
        std::fs::write(
            &adb,
            r#"#!/usr/bin/env python3
import sys,time
args=sys.argv[1:]
assert args[:2]==['-s','fixture']
if args[2]=='shell':
 print('PID NAME\n1234 com.example:worker')
else:
 assert args[2:]==['logcat','-v','threadtime','-T','500','*:V']
 print('11-20 18:43:47.546 1234 1235 E Tag: fixture',flush=True)
 time.sleep(30)
"#,
        )
        .unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let dropped = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::sync_channel(10);
        let worker = thread::spawn(move || capture_with(&adb, "fixture", &stop, &tx, &dropped));
        assert!(
            matches!(rx.recv_timeout(Duration::from_secs(3)).unwrap(),Event::Processes(map) if map.get(&1234).is_some_and(|p|p=="com.example:worker"))
        );
        let mut received = false;
        for _ in 0..3 {
            if matches!(rx.recv_timeout(Duration::from_secs(3)).unwrap(),Event::Line(line) if line.contains("fixture"))
            {
                received = true;
                break;
            }
        }
        assert!(received);
        cancel.store(true, Ordering::Relaxed);
        let end = Instant::now() + Duration::from_secs(3);
        while !worker.is_finished() && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(worker.is_finished(), "Logcat did not stop promptly");
        worker.join().unwrap().unwrap();
    }
    #[test]
    fn parse_and_filter() {
        let e = parse("11-20 18:43:47.546  1192 1262 D MyTag: flag HTB{fixture}").unwrap();
        assert_eq!(e.pid, 1192);
        assert_eq!(e.tag, "MyTag");
        assert!(
            Filter::compile("tag:Other tag:MyTag package:mine msg:HTB{ -pid:12")
                .unwrap()
                .matches(&e, "com.example:worker", &["com.example".into()])
        );
        assert!(!Filter::compile("level:warn").unwrap().matches(&e, "", &[]));
        assert!(
            Filter::compile("tag~:^My.* ~HTB\\{fixture\\}")
                .unwrap()
                .matches(&e, "", &[])
        );
        assert!(
            Filter::compile("msg:\"flag HTB\"")
                .unwrap()
                .matches(&e, "", &[])
        );
        assert!(Filter::compile("tag~:[").is_err());
        assert!(parse("--------- beginning of main").is_none());
    }
    #[test]
    fn project_reset_cancels_capture_and_discards_late_events() {
        let mut log = Logcat::default();
        let (tx, rx) = mpsc::sync_channel(10);
        log.receiver = Some(rx);
        log.visible = true;
        log.running = true;
        let cancel = log.cancel.clone();
        tx.send(Event::Line("11-20 18:43:47.546 1 2 E Old: private".into()))
            .unwrap();
        log.poll();
        assert_eq!(log.entries.len(), 1);
        log.reset_project();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(tx.send(Event::Status("old project ended".into())).is_err());
        assert!(log.entries.is_empty() && log.filtered.is_empty());
        assert!(!log.visible && !log.running);
        let (new_tx, new_rx) = mpsc::sync_channel(10);
        log.receiver = Some(new_rx);
        new_tx
            .send(Event::Line("11-20 18:43:48.546 2 3 I New: current".into()))
            .unwrap();
        log.poll();
        assert_eq!(log.entries.len(), 1);
        assert_eq!(log.entries[0].tag, "New");
    }
    #[test]
    fn pause_and_local_clear() {
        let mut l = Logcat::default();
        let (tx, rx) = mpsc::sync_channel(10);
        l.receiver = Some(rx);
        tx.send(Event::Line("11-20 18:43:47.546 1 2 E Tag: fixture".into()))
            .unwrap();
        l.poll();
        assert_eq!(l.filtered.len(), 1);
        l.resume();
        tx.send(Event::Line("11-20 18:43:48.546 1 2 I Tag: next".into()))
            .unwrap();
        l.poll();
        assert_eq!(l.entries.len(), 2);
        assert_eq!(l.filtered.len(), 1);
        l.resume();
        assert_eq!(l.filtered.len(), 2);
        l.clear();
        assert!(l.entries.is_empty());
    }
}
