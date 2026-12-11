use crate::input::Input;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Match {
    pub address: String,
    pub encoding: String,
    pub protection: String,
    pub source: String,
    pub context: String,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Event {
    Attached {
        pid: u32,
        total: u64,
        ranges: usize,
    },
    Match {
        #[serde(flatten)]
        value: Match,
    },
    Progress {
        scanned: u64,
        total: u64,
        errors: usize,
    },
    Complete {
        #[serde(default)]
        limited: bool,
        #[serde(default)]
        cancelled: bool,
        #[serde(default)]
        errors: usize,
    },
    Error {
        message: String,
    },
}
#[derive(Serialize)]
struct Request<'a> {
    device: &'a str,
    package: &'a str,
    text: &'a str,
    encoding: &'a str,
    agent: &'a str,
}
pub struct Scanner {
    pub input: Input,
    pub editing: bool,
    pub encoding: usize,
    pub matches: Vec<Match>,
    pub selected: usize,
    pub busy: bool,
    pub status: String,
    pub pid: Option<u32>,
    pub scanned: u64,
    pub total: u64,
    receiver: Option<mpsc::Receiver<Event>>,
    cancel: Arc<AtomicBool>,
}
impl Default for Scanner {
    fn default() -> Self {
        Self {
            input: Input::new("HTB{".into()),
            editing: false,
            encoding: 0,
            matches: vec![],
            selected: 0,
            busy: false,
            status: "Enter a string and Scan · Frida attaches to the running application".into(),
            pid: None,
            scanned: 0,
            total: 0,
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}
impl Scanner {
    pub fn encoding(&self) -> &'static str {
        ["both", "UTF-8", "UTF-16LE"][self.encoding % 3]
    }
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if self.busy {
            self.status = "Stopping memory scan…".into();
        }
    }
    pub fn start(&mut self, device: String, package: String) -> Result<()> {
        ensure!(!self.busy, "A memory scan is already running");
        ensure!(
            !self.input.value.is_empty() && self.input.value.len() <= 256,
            "Enter a literal string of 1–256 UTF-8 bytes"
        );
        self.matches.clear();
        self.selected = 0;
        self.pid = None;
        self.scanned = 0;
        self.total = 0;
        self.editing = false;
        self.busy = true;
        self.status = "Attaching Frida…".into();
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        let text = self.input.value.clone();
        let encoding = self.encoding().to_owned();
        thread::spawn(move || {
            if let Err(error) = bridge(&device, &package, &text, &encoding, &cancel, &tx) {
                let _ = tx.send(Event::Error {
                    message: format!("{error:#}"),
                });
            }
        });
        Ok(())
    }
    pub fn poll(&mut self) -> Option<String> {
        let mut changed = false;
        let mut disconnected = false;
        if let Some(receiver) = &self.receiver {
            loop {
                match receiver.try_recv() {
                    Ok(Event::Attached { pid, total, ranges }) => {
                        self.pid = Some(pid);
                        self.total = total;
                        self.status = format!("PID {pid} · {ranges} readable ranges");
                        changed = true;
                    }
                    Ok(Event::Match { value }) => {
                        if let Some(previous) = self.matches.iter_mut().find(|hit| {
                            hit.address == value.address && hit.encoding == value.encoding
                        }) {
                            *previous = value;
                        } else if self.matches.len() < 1000 {
                            self.matches.push(value);
                        }
                        changed = true;
                    }
                    Ok(Event::Progress {
                        scanned,
                        total,
                        errors,
                    }) => {
                        self.scanned = scanned;
                        self.total = total;
                        self.status = format!(
                            "Scanning · {}% · {} matches · {errors} unreadable chunks",
                            if total > 0 {
                                scanned.saturating_mul(100) / total
                            } else {
                                0
                            },
                            self.matches.len()
                        );
                        changed = true;
                    }
                    Ok(Event::Complete {
                        limited,
                        cancelled,
                        errors,
                    }) => {
                        self.busy = false;
                        self.status = format!(
                            "{} · {} matches · {errors} unreadable chunks",
                            if limited {
                                "Match limit reached (1000)"
                            } else if cancelled {
                                "Cancelled"
                            } else {
                                "Scan complete"
                            },
                            self.matches.len()
                        );
                        changed = true;
                    }
                    Ok(Event::Error { message }) => {
                        self.busy = false;
                        self.status = message;
                        changed = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        if disconnected {
            self.receiver = None;
            if self.busy {
                self.busy = false;
                self.status = "Frida scanner stopped unexpectedly; partial results retained".into();
                changed = true;
            }
        }
        changed.then(|| self.status.clone())
    }
}
impl Drop for Scanner {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
pub fn bridge(
    device: &str,
    package: &str,
    text: &str,
    encoding: &str,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<Event>,
) -> Result<()> {
    let selected = if let Ok(id) = std::env::var("F1_FRIDA_DEVICE") {
        id
    } else if !device.is_empty() {
        device.into()
    } else {
        crate::device::connected_serial(cancel)?
    };
    let device = selected.as_str();
    let python = crate::frida::python(cancel)?;
    ensure!(!cancel.load(Ordering::Relaxed), "Memory scan cancelled");
    let mut child = Command::new(python)
        .args(["-u", "-c", include_str!("../assets/memory_scan.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Cannot start Frida bridge")?;
    let mut input = child.stdin.take().context("Bridge stdin unavailable")?;
    serde_json::to_writer(
        &mut input,
        &Request {
            device,
            package,
            text,
            encoding,
            agent: include_str!("../assets/memory_scan.js"),
        },
    )?;
    input.write_all(b"\n")?;
    input.flush()?;
    let stdout = child.stdout.take().context("Bridge output unavailable")?;
    let send = tx.clone();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else {
                break;
            };
            if line.len() > 65536 {
                continue;
            }
            if let Ok(event) = serde_json::from_str::<Event>(&line)
                && send.send(event).is_err()
            {
                break;
            }
        }
    });
    let stderr = child.stderr.take().context("Bridge stderr unavailable")?;
    let error_reader = thread::spawn(move || {
        let mut bytes = vec![];
        let _ = stderr.take(65536).read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + Duration::from_secs(135);
    let mut stop_at = None;
    let status = loop {
        if cancel.load(Ordering::Relaxed) && stop_at.is_none() {
            let _ = input.write_all(b"{\"cmd\":\"cancel\"}\n");
            let _ = input.flush();
            stop_at = Some(Instant::now() + Duration::from_secs(5));
        }
        if Instant::now() > deadline || stop_at.is_some_and(|d| Instant::now() > d) {
            let _ = child.kill();
            break child.wait()?;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(40));
    };
    drop(input);
    let _ = reader.join();
    let stderr = error_reader.join().unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        let _ = tx.send(Event::Complete {
            cancelled: true,
            limited: false,
            errors: 0,
        });
        return Ok(());
    }
    ensure!(
        Instant::now() <= deadline,
        "Frida bridge timed out; partial results retained"
    );
    if !status.success() {
        anyhow::bail!("Frida bridge: {}", String::from_utf8_lossy(&stderr));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streamed_context_updates_replace_pending_results() {
        let mut scanner = Scanner::default();
        let (tx, rx) = mpsc::channel();
        scanner.receiver.replace(rx);
        scanner.busy = true;
        for context in ["<context pending>", "HTB{synthetic_fixture}"] {
            tx.send(Event::Match {
                value: Match {
                    address: "0x1000".into(),
                    encoding: "UTF-8".into(),
                    protection: "rw-".into(),
                    source: "anonymous".into(),
                    context: context.into(),
                },
            })
            .unwrap();
        }
        tx.send(Event::Complete {
            limited: false,
            cancelled: false,
            errors: 2,
        })
        .unwrap();
        drop(tx);
        scanner.poll();
        assert_eq!(scanner.matches.len(), 1);
        assert_eq!(scanner.matches[0].context, "HTB{synthetic_fixture}");
        assert!(!scanner.busy);
        assert!(scanner.status.contains("Scan complete"));
    }
    #[test]
    fn protocol_validation_and_defaults() {
        let mut scanner = Scanner::default();
        assert_eq!(scanner.input.value, "HTB{");
        assert_eq!(scanner.encoding(), "both");
        scanner.input.value.clear();
        assert!(scanner.start("device".into(), "com.test".into()).is_err());
        let event:Event=serde_json::from_str(r#"{"kind":"match","address":"0x1234","encoding":"UTF-8","protection":"rw-","source":"anonymous","context":"HTB{fixture}"}"#).unwrap();
        assert!(matches!(event, Event::Match { .. }));
    }
}
