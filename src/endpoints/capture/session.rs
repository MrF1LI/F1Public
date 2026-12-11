//! Thin capture adapter over the existing Frida lifecycle. All inventory writes stay in Workspace.
use super::*;
use crate::{
    api::{Application, Workspace},
    dynamic::{
        Script, Tab,
        session::{Run, RunOptions},
    },
};
use std::sync::{Arc, Mutex, atomic::Ordering, mpsc};
#[derive(Clone, Debug, Serialize)]
pub struct Progress {
    pub report: Report,
    pub message: String,
    pub changed: bool,
    pub finished: bool,
    pub failed: bool,
}
pub struct Capture {
    events: mpsc::Receiver<Progress>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    terminal: Arc<Mutex<Option<Progress>>>,
}
impl Capture {
    pub fn start(
        workspace: Workspace,
        app: Application,
        serial: Option<String>,
        spawn: bool,
    ) -> Result<Self> {
        workspace.check_cancel()?;
        let (tx, events) = mpsc::sync_channel(32);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let running = Arc::new(AtomicBool::new(true));
        let active = running.clone();
        let terminal = Arc::new(Mutex::new(None));
        let finished = terminal.clone();
        std::thread::spawn(move || {
            let mut report = Report::default();
            let result = (|| -> Result<()> {
                let mut tab = Tab::new(0, "Global".into());
                tab.spawn = spawn;
                tab.scripts = vec![Script {
                    name: "f1-api-capture.js".into(),
                    enabled: true,
                    source: include_str!("../../../assets/api_capture.js").into(),
                }];
                let mut run = Run::start_with_options(
                    tab,
                    app.apk.package.clone(),
                    serial,
                    Some(stop.clone()),
                    RunOptions {
                        wait_seconds: if spawn { 0 } else { 30 },
                        library: None,
                        event_capacity: Some(32),
                    },
                )?;
                loop {
                    if stop.load(Ordering::Relaxed) || workspace.cancel.load(Ordering::Relaxed) {
                        run.stop();
                    }
                    let (events, done) = run.poll();
                    let mut batch = vec![];
                    for event in events {
                        if event.kind == "http-request" {
                            if let Some(data) = event.data {
                                batch.push(serde_json::from_value::<Observation>(data)?);
                            }
                        } else {
                            let _ = tx.try_send(Progress {
                                report: report.clone(),
                                message: event.message,
                                changed: false,
                                finished: false,
                                failed: false,
                            });
                        }
                    }
                    if !batch.is_empty() {
                        let changed = workspace.record_api_requests(&app, &batch)?;
                        report.received += changed.received;
                        report.matched += changed.matched;
                        report.added += changed.added;
                        let _ = tx.try_send(Progress {
                            report: report.clone(),
                            message: format!(
                                "{} requests · {} matched · {} new",
                                report.received, report.matched, report.added
                            ),
                            changed: true,
                            finished: false,
                            failed: false,
                        });
                    }
                    if let Some(done) = done {
                        done.map_err(anyhow::Error::msg)?;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                run.stop();
                Ok(())
            })();
            let failed = result.is_err();
            let message = result
                .map(|()| {
                    format!(
                        "Capture stopped · {} requests · {} new",
                        report.received, report.added
                    )
                })
                .unwrap_or_else(|e| format!("Capture failed: {e:#}"));
            if let Ok(mut end) = finished.lock() {
                *end = Some(Progress {
                    report,
                    message,
                    changed: true,
                    finished: true,
                    failed,
                });
            }
            active.store(false, Ordering::Release);
        });
        Ok(Self {
            events,
            cancel,
            running,
            terminal,
        })
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    pub fn poll(&self) -> Vec<Progress> {
        let mut events: Vec<_> = self.events.try_iter().collect();
        if !self.running()
            && let Ok(mut terminal) = self.terminal.lock()
            && let Some(event) = terminal.take()
        {
            events.push(event);
        }
        events
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}
