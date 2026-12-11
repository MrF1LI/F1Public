use crate::device;
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{Read, Write},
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
pub enum Event {
    Transfer(u64, u64),
    Stage(String),
    Done(std::result::Result<String, String>),
}
#[derive(Default)]
pub struct Install {
    pub requested: Option<String>,
    pub busy: bool,
    pub sent: u64,
    pub total: u64,
    pub stage: String,
    pub result: Option<bool>,
    pub started: Option<Instant>,
    receiver: Option<mpsc::Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Install {
    pub fn start(&mut self, path: PathBuf) -> Result<()> {
        ensure!(!self.busy, "An APK installation is already running");
        ensure!(path.is_file(), "APK file not found: {}", path.display());
        self.busy = true;
        self.sent = 0;
        self.total = 0;
        self.stage = "Connecting to Android…".into();
        self.result = None;
        self.started = Some(Instant::now());
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let requested = self.requested.clone();
        self.worker = Some(thread::spawn(move || {
            let result =
                run(&path, requested.as_deref(), &cancel, &tx).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Event::Done(result));
        }));
        Ok(())
    }
    pub fn shutdown(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.stage = "Cancelling install…".into();
    }
    pub fn poll(&mut self) -> Option<String> {
        let mut message = None;
        if let Some(rx) = &self.receiver {
            while let Ok(event) = rx.try_recv() {
                match event {
                    Event::Transfer(sent, total) => {
                        self.sent = sent;
                        self.total = total;
                    }
                    Event::Stage(stage) => self.stage = stage,
                    Event::Done(result) => {
                        self.busy = false;
                        self.result = Some(result.is_ok());
                        self.stage = result.unwrap_or_else(|e| e);
                        message = Some(self.stage.clone());
                    }
                }
            }
            if !self.busy {
                self.receiver = None;
            }
        }
        message
    }
}
impl Drop for Install {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
fn command(
    adb: &Path,
    serial: &str,
    args: &[&str],
    cancel: &AtomicBool,
    timeout: u64,
) -> Result<String> {
    let args: Vec<String> = ["-s", serial, "shell", "-T"]
        .into_iter()
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let out = device::timed_output(adb, &args, cancel, Duration::from_secs(timeout))?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}
fn session_id(output: &str) -> Result<u32> {
    ensure!(
        output.starts_with("Success"),
        "Cannot create Android install session: {output}"
    );
    let value = output
        .split('[')
        .nth(1)
        .and_then(|v| v.split(']').next())
        .and_then(|s| s.parse().ok());
    value.context(format!("Cannot create Android install session: {output}"))
}
fn success(output: &str) -> Result<()> {
    ensure!(
        output.lines().any(|line| line.trim() == "Success"),
        "Android install failed: {output}"
    );
    Ok(())
}
pub fn run(
    path: &Path,
    requested: Option<&str>,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<Event>,
) -> Result<String> {
    let serial = device::connected_serial_for(requested, cancel)?;
    let adb = device::adb_path();
    install_with(&adb, &serial, path, cancel, tx)
}
fn install_with(
    adb: &Path,
    serial: &str,
    path: &Path,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<Event>,
) -> Result<String> {
    let mut file = File::open(path)?;
    let total = file.metadata()?.len();
    ensure!(total > 0, "APK file is empty");
    let size = total.to_string();
    let _ = tx.send(Event::Stage(format!("Creating install session · {serial}")));
    let created = command(
        adb,
        serial,
        &["pm", "install-create", "-r", "-S", &size],
        cancel,
        20,
    )?;
    let id = session_id(&created)?.to_string();
    let result = (|| {
        let _ = tx.send(Event::Stage(format!("Sending APK · {serial}")));
        let mut child = Command::new(adb)
            .args([
                "-s",
                serial,
                "shell",
                "-T",
                "pm",
                "install-write",
                "-S",
                &size,
                &id,
                "base.apk",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot stream APK to Android")?;
        let mut input = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let writer_cancel = cancel.clone();
        let sender = tx.clone();
        let writer = thread::spawn(move || -> Result<()> {
            let mut bytes = [0; 65536];
            let mut sent = 0;
            let mut update = Instant::now();
            loop {
                ensure!(
                    !writer_cancel.load(Ordering::Relaxed),
                    "APK install cancelled"
                );
                let n = file.read(&mut bytes)?;
                if n == 0 {
                    break;
                }
                input.write_all(&bytes[..n])?;
                sent += n as u64;
                if update.elapsed() > Duration::from_millis(50) || sent == total {
                    let _ = sender.send(Event::Transfer(sent, total));
                    update = Instant::now();
                }
            }
            ensure!(sent == total, "APK changed while being transferred");
            Ok(())
        });
        fn reader(mut input: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
            thread::spawn(move || {
                let mut result = vec![];
                let mut buffer = [0; 4096];
                while let Ok(n) = input.read(&mut buffer) {
                    if n == 0 {
                        break;
                    }
                    result.extend_from_slice(
                        &buffer[..n.min(65536usize.saturating_sub(result.len()))],
                    );
                }
                result
            })
        }
        let out = reader(stdout);
        let err = reader(stderr);
        let deadline = Instant::now() + Duration::from_secs(180);
        let mut interrupted = false;
        let status = loop {
            if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                interrupted = true;
                let _ = child.kill();
                break child.wait()?;
            }
            if let Some(status) = child.try_wait()? {
                break status;
            }
            thread::sleep(Duration::from_millis(30));
        };
        let write_result = writer
            .join()
            .map_err(|_| anyhow::anyhow!("APK transfer worker stopped"))?;
        let out = String::from_utf8_lossy(&out.join().unwrap_or_default()).to_string();
        let err = String::from_utf8_lossy(&err.join().unwrap_or_default()).to_string();
        ensure!(
            !interrupted,
            "{}",
            if cancel.load(Ordering::Relaxed) {
                "APK install cancelled"
            } else {
                "APK transfer timed out"
            }
        );
        write_result?;
        ensure!(status.success(), "APK transfer failed: {out} {err}");
        // install-write returns a byte count with Success, while commit returns bare Success.
        ensure!(
            out.lines().any(|line| line.trim().starts_with("Success")),
            "APK transfer failed: {out} {err}"
        );
        let _ = tx.send(Event::Stage(format!("Finalizing installation · {serial}")));
        let committed = command(adb, serial, &["pm", "install-commit", &id], cancel, 120)?;
        success(&committed)?;
        Ok(format!(
            "Installed {} on {serial}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
    })();
    if result.is_err() {
        let _ = command(
            adb,
            serial,
            &["pm", "install-abandon", &id],
            &AtomicBool::new(false),
            5,
        );
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_session_responses() {
        assert_eq!(
            session_id("Success: created install session [123]").unwrap(),
            123
        );
        assert!(session_id("Failure [INSTALL_FAILED]").is_err());
        assert!(success("Success").is_ok());
        assert!(success("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE]").is_err());
    }
    #[test]
    #[cfg(unix)]
    fn mocked_install_stream_failure_and_cancel_cleanup() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let adb = temp.path().join("adb");
        let log = temp.path().join("calls");
        let received = temp.path().join("received");
        let fail = temp.path().join("fail");
        std::fs::write(&adb,format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$*\" in\n *install-create*) echo 'Success: created install session [321]';;\n *install-write*) cat > '{}'; echo 'Success: streamed';;\n *install-commit*) if test -f '{}'; then echo 'Failure [INSTALL_FAILED_TEST]'; else echo Success; fi;;\n *install-abandon*) echo Success;;\nesac\n",log.display(),received.display(),fail.display())).unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
        let apk = temp.path().join("a file.apk");
        let bytes: Vec<u8> = (0..262_144).map(|i| (i % 256) as u8).collect();
        std::fs::write(&apk, &bytes).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        assert!(
            install_with(&adb, "fixture", &apk, &cancel, &tx)
                .unwrap()
                .contains("Installed a file.apk")
        );
        assert_eq!(std::fs::read(&received).unwrap(), bytes);
        let events: Vec<_> = rx.try_iter().collect();
        assert!(events.iter().any(
            |e| matches!(e,Event::Transfer(sent,total) if *sent==bytes.len() as u64 && sent==total)
        ));
        assert!(
            events
                .iter()
                .any(|e| matches!(e,Event::Stage(s) if s.starts_with("Finalizing")))
        );
        std::fs::write(&fail, b"").unwrap();
        assert!(
            install_with(&adb, "fixture", &apk, &cancel, &tx)
                .unwrap_err()
                .to_string()
                .contains("INSTALL_FAILED_TEST")
        );
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains("install-abandon 321")
        );
        std::fs::remove_file(fail).unwrap();
        std::fs::write(&log, b"").unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert!(install_with(&adb, "fixture", &apk, &cancel, &tx).is_err());
        assert!(
            !std::fs::read_to_string(&log)
                .unwrap()
                .contains("install-commit")
        );
    }
}
