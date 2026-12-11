use super::*;
use anyhow::Context;
use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prepared {
    pub project: PathBuf,
    pub notebook_id: u64,
    pub notebook_name: String,
    pub cell: Cell,
    pub cell_hash: String,
    pub package: Option<String>,
    pub serial: Option<String>,
    pub cwd: PathBuf,
    pub apk: Option<PathBuf>,
    pub decompiler: Option<PathBuf>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub kind: String,
    pub message: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    Skipped,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub notebook_id: u64,
    pub cell_id: u64,
    pub cell_hash: String,
    pub cell_snapshot: Cell,
    pub package: Option<String>,
    pub serial: Option<String>,
    pub cwd: PathBuf,
    pub started_at: String,
    pub finished_at: String,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub output: Vec<Event>,
    pub truncated: bool,
}
impl Prepared {
    pub fn description(&self) -> String {
        format!(
            "PoC: {} · cell {}: {}\nType: {}\nDirectory: {}\nPackage: {}\nDevice: {}\nLimit: {}s · spawn {} · wait {}s\n\n{}",
            self.notebook_name,
            self.cell.id,
            self.cell.input.title,
            self.cell.input.kind.label(),
            self.cwd.display(),
            self.package.as_deref().unwrap_or("none"),
            self.serial.as_deref().unwrap_or("none"),
            self.cell.input.timeout_seconds,
            self.cell.input.spawn,
            self.cell.input.wait_seconds,
            self.cell.input.source
        )
    }
}
pub(crate) fn execute(
    ws: &crate::api::Workspace,
    plan: Prepared,
    mut output: impl FnMut(Event),
) -> Result<RunRecord> {
    ws.check_cancel()?;
    plan.cell.input.validate()?;
    ensure!(
        super::cell_hash(&plan.cell) == plan.cell_hash,
        "Prepared PoC snapshot was modified"
    );
    let directory = super::storage::directory(
        &plan.project,
        &Path::new("work").join(plan.notebook_id.to_string()),
    )?;
    ensure!(
        directory == plan.cwd,
        "PoC working directory changed since preparation"
    );
    let now = chrono::Utc::now();
    let id = format!(
        "{}-{}-{}",
        now.timestamp_nanos_opt().unwrap_or(now.timestamp_micros()),
        std::process::id(),
        plan.cell.id
    );
    let mut record = RunRecord {
        id,
        notebook_id: plan.notebook_id,
        cell_id: plan.cell.id,
        cell_hash: plan.cell_hash.clone(),
        cell_snapshot: plan.cell.clone(),
        package: plan.package.clone(),
        serial: plan.serial.clone(),
        cwd: plan.cwd.clone(),
        started_at: now.to_rfc3339(),
        finished_at: String::new(),
        status: RunStatus::Failed,
        exit_code: None,
        output: vec![],
        truncated: false,
    };
    let mut bytes = 0usize;
    let mut emit = |kind: &str, message: String| {
        let event = Event {
            kind: kind.into(),
            message,
        };
        bytes = bytes.saturating_add(event.message.len());
        if record.output.len() < 2000 && bytes <= 256 * 1024 {
            record.output.push(event.clone());
        } else {
            record.truncated = true;
        }
        output(event);
    };
    emit(
        "status",
        format!(
            "Running {} · {}",
            plan.cell.input.kind.label(),
            plan.cell.input.title
        ),
    );
    let result = if !plan.cell.input.kind.executable() {
        emit("status", "Evidence-only cell; nothing was executed".into());
        Ok((RunStatus::Skipped, None))
    } else if plan.cell.input.kind == Kind::Http {
        run_http(ws, &plan, &mut emit)
    } else if plan.cell.input.kind == Kind::Frida {
        run_frida(ws, &plan, &mut emit)
    } else {
        run_process(ws, &plan, &mut emit)
    };
    match result {
        Ok((status, code)) => {
            record.status = status;
            record.exit_code = code;
        }
        Err(e) => {
            emit("error", format!("{e:#}"));
            record.status = if ws.cancel.load(Ordering::Relaxed) {
                RunStatus::Cancelled
            } else {
                RunStatus::Failed
            };
        }
    }
    record.finished_at = chrono::Utc::now().to_rfc3339();
    let event = Event {
        kind: "finished".into(),
        message: format!(
            "{:?}{}",
            record.status,
            if record.truncated {
                " · saved output truncated"
            } else {
                ""
            }
        ),
    };
    output(event.clone());
    record.output.push(event);
    let folder = super::storage::directory(
        &plan.project,
        &Path::new("Output").join(plan.notebook_id.to_string()),
    )?;
    crate::api::write_json(&folder.join(format!("{}.json", record.id)), &record)?;
    Ok(record)
}
fn run_http(
    ws: &crate::api::Workspace,
    plan: &Prepared,
    emit: &mut impl FnMut(&str, String),
) -> Result<(RunStatus, Option<i32>)> {
    let request = crate::endpoints::http::Request::from_document(&plan.cell.input.source)?;
    let summary = request.summary()?;
    emit("request", format!("{} {}", summary.method, summary.url));
    let timeout = Duration::from_secs(plan.cell.input.timeout_seconds.into());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        tokio::time::timeout(timeout, ws.send_api_request_with_timeout(request, timeout)).await
    });
    match result {
        Ok(Ok(response)) => {
            emit(
                "http-status",
                format!(
                    "{} · {} ms · transport completed (verify the response separately)",
                    response.status_line, response.elapsed_ms
                ),
            );
            // Chunk before the shared output cap so a large response retains its prefix.
            let display = response.display();
            let mut chars = display.chars();
            loop {
                let part = chars.by_ref().take(1000).collect::<String>();
                if part.is_empty() {
                    break;
                }
                emit("http-response", part);
            }
            Ok((RunStatus::Succeeded, None))
        }
        Ok(Err(error)) => {
            if crate::endpoints::http::is_timeout(&error) {
                emit("error", format!("HTTP request timed out: {error:#}"));
                Ok((RunStatus::TimedOut, None))
            } else {
                Err(error)
            }
        }
        Err(_) => {
            emit(
                "error",
                format!("HTTP request exceeded {}s", plan.cell.input.timeout_seconds),
            );
            Ok((RunStatus::TimedOut, None))
        }
    }
}
fn run_frida(
    ws: &crate::api::Workspace,
    plan: &Prepared,
    emit: &mut impl FnMut(&str, String),
) -> Result<(RunStatus, Option<i32>)> {
    let mut tab = crate::dynamic::Tab::new(0, "Global".into());
    tab.spawn = plan.cell.input.spawn;
    tab.scripts = vec![crate::dynamic::Script {
        name: "poc.js".into(),
        source: plan.cell.input.source.clone(),
        enabled: true,
    }];
    tab.builtins.clear();
    let execution = crate::api::PreparedExecution {
        package: plan
            .package
            .clone()
            .context("Select an APK package for a Frida cell")?,
        serial: plan.serial.clone().context("Select an Android device")?,
        tab,
        options: crate::api::DynamicExecution {
            tab_id: 0,
            script: "poc.js".into(),
            source_hash: crate::dynamic::script_hash(&plan.cell.input.source),
            serial: plan.serial.clone(),
            spawn: plan.cell.input.spawn,
            wait_seconds: plan.cell.input.wait_seconds,
            duration_seconds: plan.cell.input.timeout_seconds,
            send_intent: false,
        },
    };
    let result = ws.execute_dynamic(execution, |event| emit(&event.kind, event.message))?;
    Ok((
        if result.ready && result.script_errors == 0 {
            RunStatus::Succeeded
        } else {
            RunStatus::Failed
        },
        None,
    ))
}
struct Process(Child, bool);
impl Process {
    fn terminate(&mut self) {
        if self.1 {
            return;
        }
        self.1 = true;
        // The child owns this process group; stop descendants that keep output pipes open.
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.terminate();
    }
}
fn run_process(
    ws: &crate::api::Workspace,
    plan: &Prepared,
    emit: &mut impl FnMut(&str, String),
) -> Result<(RunStatus, Option<i32>)> {
    let kind = plan.cell.input.kind;
    let mut script = None;
    let mut command = if kind == Kind::Adb {
        let mut args = shell_words::split(&plan.cell.input.source)?;
        if args.first().is_some_and(|s| s == "adb") {
            args.remove(0);
        }
        ensure!(
            !args.is_empty() && !args[0].starts_with('-'),
            "ADB cells contain one command, optionally prefixed with adb; choose the device through F1"
        );
        let mut command = Command::new(crate::device::adb_path());
        command
            .args([
                "-s",
                plan.serial
                    .as_deref()
                    .context("No Android device selected")?,
            ])
            .args(args);
        command
    } else {
        let mut file = tempfile::Builder::new()
            .prefix(".f1-cell-")
            .suffix(if kind == Kind::Python { ".py" } else { ".sh" })
            .tempfile_in(&plan.cwd)?;
        use std::io::Write;
        file.write_all(plan.cell.input.source.as_bytes())?;
        file.flush()?;
        let mut command = if kind == Kind::Python {
            let mut c =
                Command::new(std::env::var_os("F1_PYTHON").unwrap_or_else(|| "python3".into()));
            c.arg("-u");
            c
        } else {
            let mut c = Command::new("bash");
            c.args(["--noprofile", "--norc"]);
            c
        };
        command.arg(file.path());
        script = Some(file);
        command
    };
    command
        .current_dir(&plan.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .env_remove("F1_APK")
        .env_remove("F1_DECOMPILER")
        .env("F1_PROJECT_DIR", &plan.project)
        .env("F1_POC_DIR", &plan.cwd)
        .env("F1_PACKAGE", plan.package.as_deref().unwrap_or_default());
    if let Some(apk) = &plan.apk {
        command.env("F1_APK", apk);
    }
    if let Some(path) = &plan.decompiler {
        command.env("F1_DECOMPILER", path);
    }
    if let Some(serial) = &plan.serial {
        command.env("ANDROID_SERIAL", serial);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut process = Process(
        command.spawn().context("Cannot start cell interpreter")?,
        false,
    );
    let (tx, rx) = mpsc::sync_channel(128);
    let lost = Arc::new(AtomicUsize::new(0));
    fn pump(
        mut input: impl Read + Send + 'static,
        kind: &'static str,
        tx: mpsc::SyncSender<Event>,
        lost: Arc<AtomicUsize>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let mut bytes = [0; 4096];
            let mut pending = vec![];
            while let Ok(n) = input.read(&mut bytes) {
                if n == 0 {
                    break;
                }
                pending.extend_from_slice(&bytes[..n]);
                let valid = match std::str::from_utf8(&pending) {
                    Ok(_) => pending.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => pending.len(),
                };
                if valid > 0 {
                    let message = String::from_utf8_lossy(&pending[..valid]).into_owned();
                    pending.drain(..valid);
                    if tx
                        .try_send(Event {
                            kind: kind.into(),
                            message,
                        })
                        .is_err()
                    {
                        lost.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if !pending.is_empty() {
                let _ = tx.try_send(Event {
                    kind: kind.into(),
                    message: String::from_utf8_lossy(&pending).into_owned(),
                });
            }
        })
    }
    let out = pump(
        process.0.stdout.take().unwrap(),
        "stdout",
        tx.clone(),
        lost.clone(),
    );
    let err = pump(process.0.stderr.take().unwrap(), "stderr", tx, lost.clone());
    let start = Instant::now();
    let (status, code) = loop {
        for event in rx.try_iter().take(256) {
            emit(&event.kind, event.message);
        }
        if ws.cancel.load(Ordering::Relaxed) {
            process.terminate();
            break (RunStatus::Cancelled, None);
        }
        if start.elapsed() >= Duration::from_secs(plan.cell.input.timeout_seconds.into()) {
            process.terminate();
            break (RunStatus::TimedOut, None);
        }
        if let Some(exit) = process.0.try_wait()? {
            process.terminate();
            break (
                if exit.success() {
                    RunStatus::Succeeded
                } else {
                    RunStatus::Failed
                },
                exit.code(),
            );
        }
        thread::sleep(Duration::from_millis(25));
    };
    let _ = out.join();
    let _ = err.join();
    for event in rx.try_iter() {
        emit(&event.kind, event.message);
    }
    let dropped = lost.load(Ordering::Relaxed);
    if dropped > 0 {
        emit(
            "warning",
            format!("{dropped} output chunks omitted; producer exceeded the live buffer"),
        );
    }
    drop(script);
    Ok((status, code))
}
pub(super) fn runs(project: &Path, id: u64) -> Result<Vec<RunRecord>> {
    super::storage::read(project, id)?;
    let folder = project.join("PoC/Output").join(id.to_string());
    if !folder.exists() {
        return Ok(vec![]);
    }
    let folder = super::storage::directory(project, &Path::new("Output").join(id.to_string()))?;
    let mut paths = fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|e| e.file_name());
    let mut records = vec![];
    for entry in paths.into_iter().rev().take(200) {
        let meta = entry.file_type()?;
        if meta.is_file()
            && entry.path().extension().is_some_and(|e| e == "json")
            && entry.metadata()?.len() <= 2 * 1024 * 1024
        {
            let record: RunRecord = serde_json::from_slice(&fs::read(entry.path())?)?;
            ensure!(record.notebook_id == id, "Run notebook ID mismatch");
            records.push(record);
        }
    }
    records.reverse();
    Ok(records)
}
