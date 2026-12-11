//! Live capture controls. Device attachment, matching and persistence run outside the UI thread.
use super::*;
#[derive(Default)]
pub(super) struct State {
    run: Option<crate::endpoints::capture::Capture>,
    pub status: String,
    pending: bool,
    pub updated: bool,
    refreshed: Option<std::time::Instant>,
}
impl State {
    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.running())
    }
    pub fn stop(&mut self) {
        if let Some(run) = &self.run {
            run.stop();
            self.status = "Stopping API capture…".into();
        }
    }
    pub fn poll(&mut self) -> bool {
        self.updated = false;
        let mut finished = false;
        if let Some(run) = &self.run {
            for event in run.poll() {
                if !event.message.is_empty() {
                    self.status = event.message;
                    self.updated = true;
                }
                self.pending |= event.changed;
                finished |= event.finished;
            }
            finished |= !run.running();
        }
        if finished {
            self.run = None;
            self.pending = true;
        }
        if self.pending
            && (finished
                || self
                    .refreshed
                    .is_none_or(|at| at.elapsed() >= std::time::Duration::from_millis(300)))
        {
            self.pending = false;
            self.refreshed = Some(std::time::Instant::now());
            return true;
        }
        false
    }
}
impl App {
    pub(super) fn start_api_capture(&mut self, spawn: bool) -> Result<()> {
        ensure!(
            !self.endpoints.capture.running(),
            "API capture is already running"
        );
        ensure!(
            self.dynamic.run.is_none(),
            "Stop the Dynamic Frida session before starting API capture"
        );
        let (workspace, app) = self.endpoints_context()?;
        let run = workspace.capture_api_requests(&app, self.device_override.clone(), spawn)?;
        self.endpoints.capture.run = Some(run);
        self.endpoints.capture.status = "Starting app-scoped HTTP capture…".into();
        self.endpoints.menu = None;
        self.endpoints.status = self.endpoints.capture.status.clone();
        Ok(())
    }
}
