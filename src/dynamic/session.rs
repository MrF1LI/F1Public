use super::{Config, Tab};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub script: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}
impl Event {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            script: String::new(),
            data: None,
        }
    }
}
#[derive(Clone, Default)]
pub struct RunOptions {
    pub wait_seconds: u32,
    pub library: Option<crate::scripts::Store>,
    pub event_capacity: Option<usize>,
}
#[derive(Serialize)]
struct Agent {
    name: String,
    source: String,
}
#[derive(Serialize)]
struct Request<'a> {
    device: &'a str,
    package: &'a str,
    spawn: bool,
    wait_seconds: u32,
    scripts: Vec<Agent>,
}
pub struct Run {
    pub events: mpsc::Receiver<Event>,
    pub cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<(), String>>,
    worker: Option<thread::JoinHandle<()>>,
    dropped: Arc<AtomicUsize>,
}
impl Run {
    pub fn start(tab: Tab, package: String, serial: Option<String>) -> Result<Self> {
        Self::start_with_cancel(tab, package, serial, None)
    }
    pub fn start_with_cancel(
        tab: Tab,
        package: String,
        serial: Option<String>,
        external: Option<Arc<AtomicBool>>,
    ) -> Result<Self> {
        Self::start_with_options(tab, package, serial, external, RunOptions::default())
    }
    pub fn start_with_options(
        tab: Tab,
        package: String,
        serial: Option<String>,
        external: Option<Arc<AtomicBool>>,
        options: RunOptions,
    ) -> Result<Self> {
        ensure!(
            options.wait_seconds <= 60,
            "Wait for an app for at most 60 seconds"
        );
        let mut validate = Config::default();
        validate.tabs[0] = Tab {
            id: 0,
            name: "Global".into(),
            ..tab.clone()
        };
        validate.validate()?;
        ensure!(
            !tab.builtins.is_empty() || tab.scripts.iter().any(|s| s.enabled),
            "Select a built-in or enable a custom script before running"
        );
        let (tx, events) =
            mpsc::sync_channel(options.event_capacity.unwrap_or(2048).clamp(1, 2048));
        let (done, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let dropped = Arc::new(AtomicUsize::new(0));
        let lost = dropped.clone();
        let worker = thread::spawn(move || {
            let outcome = run(
                &tab,
                &package,
                Connection {
                    serial: serial.as_deref(),
                    options,
                },
                &stop,
                external.as_deref(),
                &tx,
                &lost,
            )
            .map_err(|e| format!("{e:#}"));
            let _ = done.send(outcome);
        });
        Ok(Self {
            events,
            cancel,
            result,
            worker: Some(worker),
            dropped,
        })
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn poll(&mut self) -> (Vec<Event>, Option<Result<(), String>>) {
        let mut out: Vec<_> = self.events.try_iter().take(512).collect();
        let lost = self.dropped.swap(0, Ordering::Relaxed);
        if lost > 0 {
            out.push(Event::new(
                "warn",
                format!("{lost} output messages dropped; producer exceeded buffer capacity"),
            ));
        }
        let result = match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Frida worker stopped unexpectedly".into()))
            }
            Err(_) => None,
        };
        if result.is_some() {
            out.extend(self.events.try_iter());
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
        (out, result)
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
struct Connection<'a> {
    serial: Option<&'a str>,
    options: RunOptions,
}
fn run(
    tab: &Tab,
    package: &str,
    connection: Connection<'_>,
    cancel: &AtomicBool,
    external: Option<&AtomicBool>,
    tx: &mpsc::SyncSender<Event>,
    dropped: &Arc<AtomicUsize>,
) -> Result<()> {
    let Connection { serial, options } = connection;
    let cancelled = || {
        cancel.load(Ordering::Relaxed) || external.is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let probe_cancel = external.unwrap_or(cancel);
    let selected = if let Ok(id) = std::env::var("F1_FRIDA_DEVICE") {
        id
    } else {
        crate::device::connected_serial_for(serial, probe_cancel)?
    };
    let python = crate::frida::python(probe_cancel)?;
    ensure!(!cancelled(), "Instrumentation cancelled");
    let fallback = if options.library.is_none() && !tab.builtins.is_empty() {
        Some(crate::scripts::Store::for_workspace(
            &crate::store::Store::new()?,
        ))
    } else {
        None
    };
    let mut scripts = vec![];
    if !tab.builtins.is_empty() {
        scripts.push(Agent {
            name: "f1-built-ins".into(),
            source: options
                .library
                .as_ref()
                .or(fallback.as_ref())
                .context("Script library unavailable")?
                .bundle(&tab.builtins)?,
        });
    }
    scripts.extend(tab.scripts.iter().filter(|s| s.enabled).map(|s| Agent {
        name: s.name.clone(),
        source: s.source.clone(),
    }));
    let mut child = Command::new(python)
        .args(["-u", "-c", include_str!("../../assets/dynamic_session.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Cannot start Frida session")?;
    let result = (|| -> Result<()> {
        let mut input = child.stdin.take().context("Missing Frida stdin")?;
        let request = Request {
            device: &selected,
            package,
            spawn: tab.spawn,
            wait_seconds: options.wait_seconds,
            scripts,
        };
        let mut payload = serde_json::to_vec(&request)?;
        payload.push(b'\n');
        let (control, commands) = mpsc::channel::<()>();
        // Request writes may fill the pipe while Python imports Frida. Keep
        // cancellation/timeouts on this thread, independent of stdin backpressure.
        let writer = thread::spawn(move || -> std::io::Result<()> {
            input.write_all(&payload)?;
            input.flush()?;
            if commands.recv().is_ok() {
                input.write_all(b"{\"cmd\":\"stop\"}\n")?;
                input.flush()?;
            }
            Ok(())
        });
        let stdout = child.stdout.take().context("Missing Frida stdout")?;
        let send = tx.clone();
        let lost = dropped.clone();
        let ready = Arc::new(AtomicBool::new(false));
        let loaded = ready.clone();
        let reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                let count = reader.by_ref().take(256 * 1024).read_line(&mut line);
                if !matches!(count,Ok(n) if n>0) {
                    break;
                }
                if let Ok(event) = serde_json::from_str::<Event>(&line) {
                    if event.kind == "ready" {
                        loaded.store(true, Ordering::Relaxed);
                    }
                    match send.try_send(event) {
                        Ok(()) => (),
                        Err(mpsc::TrySendError::Full(_)) => {
                            lost.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(_) => break,
                    }
                }
            }
        });
        let stderr = child.stderr.take().context("Missing Frida stderr")?;
        let errors = thread::spawn(move || {
            let mut retained = Vec::new();
            let mut buf = [0u8; 4096];
            let mut input = stderr;
            while let Ok(n) = input.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let count = n.min(65536usize.saturating_sub(retained.len()));
                retained.extend_from_slice(&buf[..count]);
            }
            retained
        });
        let mut stopping = None;
        let started = Instant::now();
        let mut timed_out = false;
        // Startup is bounded. Running sessions remain active until explicitly stopped.
        let status = loop {
            // Startup may legitimately take a few seconds for device transport and Java hooks.
            if cancelled() && stopping.is_none() {
                let _ = control.send(());
                stopping = Some(Instant::now());
            }
            if !ready.load(Ordering::Relaxed)
                && started.elapsed() > Duration::from_secs(30 + u64::from(options.wait_seconds))
                && stopping.is_none()
            {
                timed_out = true;
                let _ = control.send(());
                stopping = Some(Instant::now());
            }
            if stopping.is_some_and(|at| at.elapsed() > Duration::from_secs(5)) {
                let _ = child.kill();
                break child.wait()?;
            }
            if let Some(status) = child.try_wait()? {
                break status;
            }
            thread::sleep(Duration::from_millis(40));
        };
        drop(control);
        let _ = writer.join();
        let _ = reader.join();
        let stderr = errors.join().unwrap_or_default();
        ensure!(!timed_out, "Frida setup timed out; session stopped");
        ensure!(
            status.success() || cancelled(),
            "Frida session failed (see Output). {}",
            String::from_utf8_lossy(&stderr)
        );
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
