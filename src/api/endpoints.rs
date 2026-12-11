//! Shared endpoint operations used by every frontend and AI tool adapter.
use super::*;
use crate::endpoints::{self, Endpoint, Input, Inventory, Origin};
impl Workspace {
    pub fn record_api_requests(
        &self,
        app: &Application,
        observations: &[endpoints::capture::Observation],
    ) -> Result<endpoints::capture::Report> {
        self.check_cancel()?;
        endpoints::capture::merge(&app.base, observations, &self.cancel)
    }
    pub fn captured_api_request(
        &self,
        app: &Application,
        id: &str,
    ) -> Result<Option<endpoints::capture::Observation>> {
        self.check_cancel()?;
        endpoints::capture::read_endpoint(&app.base, id, &self.cancel)
    }
    pub fn capture_api_requests(
        &self,
        app: &Application,
        serial: Option<String>,
        spawn: bool,
    ) -> Result<endpoints::capture::Capture> {
        endpoints::capture::Capture::start(
            self.clone(),
            app.clone(),
            self.device_selection(serial.as_deref())?,
            spawn,
        )
    }
    pub fn import_api_traffic_har(
        &self,
        app: &Application,
        file: &Path,
    ) -> Result<endpoints::capture::Report> {
        self.check_cancel()?;
        endpoints::capture::import_har(&app.base, file, &self.cancel)
    }

    pub fn edit_api_endpoint(
        &self,
        app: &Application,
        id: &str,
        edit: endpoints::Edit,
    ) -> Result<Inventory> {
        self.check_cancel()?;
        if let Some(ev) = &edit.validation {
            endpoints::verify(&app.decompiler(), &ev.file, &ev.source_hash, &ev.quote)?;
        }
        endpoints::update(&app.base, id, edit, &self.cancel)
    }
    pub fn remove_reviewed_api_endpoint(
        &self,
        app: &Application,
        id: &str,
        expected: &str,
        reason: &str,
        evidence: endpoints::Evidence,
    ) -> Result<Inventory> {
        self.check_cancel()?;
        endpoints::verify(
            &app.decompiler(),
            &evidence.file,
            &evidence.source_hash,
            &evidence.quote,
        )?;
        endpoints::remove_reviewed(&app.base, id, expected, reason, evidence, &self.cancel)
    }
    pub fn export_api_endpoints_for_burp(
        &self,
        app: &Application,
    ) -> Result<endpoints::BurpExport> {
        self.check_cancel()?;
        endpoints::export_burp_current(&app.base, &self.cancel)
    }
    pub async fn send_api_request(
        &self,
        request: endpoints::http::Request,
    ) -> Result<endpoints::http::Response> {
        self.check_cancel()?;
        endpoints::http::send(request, &self.cancel).await
    }
    pub async fn send_api_request_with_timeout(
        &self,
        request: endpoints::http::Request,
        timeout: std::time::Duration,
    ) -> Result<endpoints::http::Response> {
        self.check_cancel()?;
        endpoints::http::send_with_timeout(request, &self.cancel, timeout).await
    }
    pub fn api_endpoints(&self, app: &Application) -> Result<Inventory> {
        self.check_cancel()?;
        endpoints::load(&app.base)
    }
    pub fn discover_api_endpoints(
        &self,
        app: &Application,
        progress: impl FnMut(usize, &Path),
    ) -> Result<Inventory> {
        self.check_cancel()?;
        let scan = endpoints::scan(&app.decompiler(), &self.cancel, progress)?;
        endpoints::merge_scan(&app.base, scan, &self.cancel)
    }
    pub fn add_api_endpoint(&self, app: &Application, input: Input) -> Result<Inventory> {
        self.check_cancel()?;
        let entry = endpoints::endpoint(input, Origin::Manual, None)?;
        endpoints::put(&app.base, entry, &self.cancel)
    }
    pub fn save_ai_endpoint(
        &self,
        app: &Application,
        input: Input,
        file: &Path,
        source_hash: &str,
        quote: &str,
    ) -> Result<Endpoint> {
        self.check_cancel()?;
        let evidence = endpoints::verify(&app.decompiler(), file, source_hash, quote)?;
        let mut entry = endpoints::endpoint(input, Origin::Ai, Some(evidence))?;
        entry.kind = "ai-discovery".into();
        let id = entry.id.clone();
        endpoints::put(&app.base, entry, &self.cancel)?
            .endpoints
            .into_iter()
            .find(|entry| entry.id == id)
            .context("Endpoint was not saved")
    }
    pub fn remove_api_endpoint(&self, app: &Application, id: &str) -> Result<Inventory> {
        self.check_cancel()?;
        endpoints::remove(&app.base, id, &self.cancel)
    }
    pub fn api_endpoint(&self, app: &Application, id: &str) -> Result<Endpoint> {
        self.api_endpoints(app)?
            .endpoints
            .into_iter()
            .find(|e| e.id == id)
            .context("Endpoint not found")
    }
    pub fn api_endpoint_request(
        &self,
        app: &Application,
        id: &str,
        format: endpoints::RequestFormat,
    ) -> Result<String> {
        if let Some(flow) = self.captured_api_request(app, id)? {
            flow.request(format)
        } else {
            endpoints::request(&self.api_endpoint(app, id)?, format)
        }
    }
}
