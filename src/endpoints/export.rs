//! HAR request templates for Burp's API import. No responses or reachability are invented.
use super::*;
use anyhow::Context;
use serde_json::json;
use std::io::Write;
#[derive(Clone, Debug, Serialize)]
pub struct BurpExport {
    pub path: PathBuf,
    pub exported: usize,
    pub skipped: usize,
}
pub fn export_burp(base: &Path, inventory: &Inventory, cancel: &AtomicBool) -> Result<BurpExport> {
    let dir = super::storage::directory(base, true)?;
    let mut temp = tempfile::Builder::new()
        .prefix("endpoints-")
        .suffix(".har")
        .tempfile_in(&dir)?;
    temp.write_all(b"{\"log\":{\"version\":\"1.2\",\"creator\":")?;
    serde_json::to_writer(
        temp.as_file_mut(),
        &json!({"name":"F1","version":env!("CARGO_PKG_VERSION")}),
    )?;
    temp.write_all(b",\"entries\":[")?;
    let mut exported = 0;
    let mut skipped = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for e in &inventory.endpoints {
        check(cancel)?;
        if e.urls.is_empty() || e.method == "UNKNOWN" {
            skipped.push(e.id.clone());
            continue;
        }
        let observed = e
            .captured
            .as_ref()
            .map(|r| super::capture::read(base, r))
            .transpose()?;
        let urls = observed
            .as_ref()
            .map(|flow| vec![flow.url.clone()])
            .unwrap_or_else(|| e.urls.clone());
        for uri in &urls {
            valid_url(uri)?;
            if !seen.insert((e.method.clone(), uri.clone())) {
                continue;
            }
            let url = url::Url::parse(uri)?;
            let query: Vec<_> = url
                .query_pairs()
                .map(|(name, value)| json!({"name":name,"value":value}))
                .collect();
            let headers=observed.as_ref().map(|flow|flow.headers.iter().map(|(name,value)|json!({"name":name,"value":value})).collect::<Vec<_>>()).unwrap_or_else(||vec![json!({"name":"Host","value":&url[url::Position::BeforeHost..url::Position::AfterPort]})]);
            let mut request = json!({"method":e.method,"url":uri,"httpVersion":"HTTP/1.1","headers":headers,"queryString":query,"cookies":[],"headersSize":-1,"bodySize":0});
            if let Some(flow) = &observed {
                use base64::Engine;
                let bytes = base64::engine::general_purpose::STANDARD.decode(&flow.body_base64)?;
                request["bodySize"] = json!(bytes.len());
                if !bytes.is_empty() {
                    let mime = flow
                        .headers
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("application/octet-stream");
                    request["postData"] = match String::from_utf8(bytes) {
                        Ok(text) => json!({"mimeType":mime,"text":text}),
                        Err(_) => {
                            json!({"mimeType":mime,"text":flow.body_base64,"encoding":"base64"})
                        }
                    };
                }
            }
            if exported > 0 {
                temp.write_all(b",")?;
            }
            serde_json::to_writer(
                temp.as_file_mut(),
                &json!({"startedDateTime":e.captured.as_ref().map(|r|r.observed_at.clone()).unwrap_or_else(||chrono::Utc::now().to_rfc3339()),"time":0,"request":request,"response":{"status":0,"statusText":if observed.is_some(){"Response not captured"}else{"Not sent"},"httpVersion":"HTTP/1.1","headers":[],"cookies":[],"content":{"size":0,"mimeType":"application/octet-stream"},"redirectURL":"","headersSize":-1,"bodySize":-1},"cache":{},"timings":{"send":0,"wait":0,"receive":0},"_f1EndpointId":e.id,"_f1Template":observed.is_none(),"_f1BodyComplete":observed.as_ref().is_none_or(|o|o.body_complete)}),
            )?;
            exported += 1;
        }
    }
    ensure!(
        exported > 0,
        "No endpoints with a confirmed URL and HTTP method to export; review unresolved findings first"
    );
    let skipped_count = skipped.len();
    temp.write_all(b"],\"_f1SkippedUnresolvedEndpointIds\":")?;
    serde_json::to_writer(temp.as_file_mut(), &skipped)?;
    temp.write_all(b"}}")?;
    temp.as_file().sync_all()?;
    check(cancel)?;
    let (_, path) = temp.keep().context("Could not retain HAR export")?;
    Ok(BurpExport {
        path,
        exported,
        skipped: skipped_count,
    })
}

/// Hold the inventory lock while streaming a consistent inventory/request-snapshot export.
pub fn export_burp_current(base: &Path, cancel: &AtomicBool) -> Result<BurpExport> {
    let dir = super::storage::directory(base, false)?;
    let _guard = crate::locking::Guard::acquire_cancellable(&dir.join(".endpoints.lock"), cancel)?;
    let inventory = super::storage::load(base)?;
    export_burp(base, &inventory, cancel)
}
