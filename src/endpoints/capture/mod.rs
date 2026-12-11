//! Application-scoped observations, conservative static-route matching, and reusable request snapshots.
mod har;
mod matching;
mod session;
mod snapshots;
use super::*;
use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD};
pub use har::import_har;
pub use session::{Capture, Progress};
pub const MAX_BODY: usize = 32 * 1024;
pub const MAX_HEADERS: usize = 16 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Observation {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body_base64: String,
    #[serde(default)]
    pub body_complete: bool,
    pub source: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reference {
    pub snapshot: String,
    pub url: String,
    pub method: String,
    pub body_complete: bool,
    pub observed_at: String,
    pub source: String,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub received: usize,
    pub matched: usize,
    pub added: usize,
}
impl Observation {
    pub fn validate(&self) -> Result<()> {
        endpoint(
            Input {
                method: self.method.clone(),
                path: self.url.clone(),
                base_url: None,
                notes: String::new(),
            },
            Origin::Traffic,
            None,
        )?;
        ensure!(
            self.method == self.method.trim().to_ascii_uppercase(),
            "Use an uppercase captured HTTP method"
        );
        valid_url(&self.url)?;
        ensure!(
            self.url.len() <= 4096
                && self.source.len() <= 128
                && !self.source.chars().any(char::is_control),
            "Invalid observation metadata"
        );
        ensure!(
            self.headers.len() <= 200
                && self
                    .headers
                    .iter()
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>()
                    <= MAX_HEADERS,
            "Captured headers exceed 16 KiB"
        );
        for (key, value) in &self.headers {
            ensure!(
                !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)),
                "Invalid captured header name"
            );
            ensure!(
                !value.chars().any(|c| c.is_control() && c != '\t'),
                "Invalid captured header value"
            );
        }
        ensure!(
            self.body_base64.len() <= MAX_BODY * 2
                && STANDARD.decode(&self.body_base64)?.len() <= MAX_BODY,
            "Captured body exceeds 32 KiB"
        );
        Ok(())
    }
    pub fn request(&self, format: RequestFormat) -> Result<String> {
        self.validate()?;
        let url = url::Url::parse(&self.url)?;
        let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
        let host = &url[url::Position::BeforeHost..url::Position::AfterPort];
        let mut headers = self
            .headers
            .iter()
            .filter(|(k, _)| {
                !k.eq_ignore_ascii_case("content-length")
                    && !k.eq_ignore_ascii_case("transfer-encoding")
                    && !k.starts_with(':')
            })
            .cloned()
            .collect::<Vec<_>>();
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
            headers.insert(0, ("Host".into(), host.into()));
        }
        let bytes = STANDARD.decode(&self.body_base64)?;
        let body = if !self.body_complete {
            "REPLACE_WITH_BODY".into()
        } else {
            String::from_utf8(bytes.clone()).unwrap_or_else(|_| "REPLACE_WITH_BINARY_BODY".into())
        };
        match format {
            RequestFormat::Burp => {
                if self.body_complete && !bytes.is_empty() && !body.starts_with("REPLACE_WITH_") {
                    headers.push(("Content-Length".into(), bytes.len().to_string()));
                }
                let head = headers
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}\r\n"))
                    .collect::<String>();
                Ok(format!(
                    "{} {path} HTTP/1.1\r\n{head}\r\n{body}",
                    self.method
                ))
            }
            RequestFormat::Curl => {
                ensure!(
                    self.body_complete && !body.starts_with("REPLACE_WITH_"),
                    "Request body is incomplete or binary; use HAR export or supply a complete body"
                );
                let mut command = format!(
                    "curl --globoff --request {} --url {}",
                    shell_words::quote(&self.method),
                    shell_words::quote(&self.url)
                );
                for (k, v) in headers {
                    if !k.eq_ignore_ascii_case("host") {
                        command.push_str(&format!(
                            " --header {}",
                            shell_words::quote(&format!("{k}: {v}"))
                        ));
                    }
                }
                if !body.is_empty() {
                    command.push_str(&format!(" --data-binary {}", shell_words::quote(&body)));
                }
                Ok(command)
            }
        }
    }
}
pub fn read(base: &Path, reference: &Reference) -> Result<Observation> {
    snapshots::read(base, &reference.snapshot)
}
pub fn read_endpoint(base: &Path, id: &str, cancel: &AtomicBool) -> Result<Option<Observation>> {
    let dir = super::storage::directory(base, false)?;
    let _guard = crate::locking::Guard::acquire_cancellable(&dir.join(".endpoints.lock"), cancel)?;
    let inventory = super::storage::load(base)?;
    let entry = inventory
        .endpoints
        .iter()
        .find(|e| e.id == id)
        .context("Endpoint not found")?;
    entry
        .captured
        .as_ref()
        .map(|reference| read(base, reference))
        .transpose()
}
pub fn merge(base: &Path, observations: &[Observation], cancel: &AtomicBool) -> Result<Report> {
    ensure!(
        observations.len() <= 2000,
        "Merge at most 2000 observations at once"
    );
    for observation in observations {
        observation.validate()?;
    }
    let mut report = Report::default();
    let mut retired = std::collections::BTreeSet::new();
    super::storage::transaction(base, cancel, |data| {
        for observation in observations {
            check(cancel)?;
            let selected = matching::find(&data.endpoints, observation)?;
            let (index, base_url) = if let Some(found) = selected {
                report.matched += 1;
                found
            } else {
                let url = url::Url::parse(&observation.url)?;
                let base_url = format!("{}/", url.origin().ascii_serialization());
                let path = url[url::Position::BeforePath..url::Position::AfterQuery].to_owned();
                let mut entry = endpoint(
                    Input {
                        method: observation.method.clone(),
                        path,
                        base_url: Some(base_url.clone()),
                        notes: "Observed in application traffic".into(),
                    },
                    Origin::Traffic,
                    None,
                )?;
                entry.kind = "runtime-request".into();
                data.endpoints.push(entry);
                report.added += 1;
                (data.endpoints.len() - 1, base_url)
            };
            let old = data.endpoints[index].clone();
            let retain = old.captured.as_ref().filter(|r| {
                r.url == observation.url && r.body_complete && !observation.body_complete
            });
            let snapshot = if let Some(reference) = retain {
                reference.snapshot.clone()
            } else {
                snapshots::save(base, observation)?
            };
            let mut entry = old.clone();
            if entry.method == "UNKNOWN" {
                entry.method = observation.method.clone();
            }
            if !entry.base_urls.contains(&base_url) {
                entry.base_urls.push(base_url);
            }
            let mut urls = resolve_urls(&entry.path, &entry.base_urls);
            // Keep declared URLs and the latest observed variant, not an unbounded per-ID/query history.
            let previous = old.captured.as_ref().map(|r| r.url.as_str());
            let retained: Vec<_> = entry
                .urls
                .iter()
                .filter(|uri| Some(uri.as_str()) != previous || urls.contains(uri))
                .cloned()
                .collect();
            urls.extend(retained);
            urls.push(observation.url.clone());
            urls.sort();
            urls.dedup();
            entry.urls = urls;
            if entry
                .captured
                .as_ref()
                .is_none_or(|r| r.snapshot != snapshot)
            {
                if let Some(prior) = entry.captured.take() {
                    retired.insert(prior.snapshot);
                }
                entry.captured = Some(Reference {
                    snapshot,
                    url: observation.url.clone(),
                    method: observation.method.clone(),
                    body_complete: observation.body_complete,
                    observed_at: chrono::Utc::now().to_rfc3339(),
                    source: observation.source.clone(),
                });
            }
            super::storage::remember(
                data,
                &old,
                Some(entry.clone()),
                "Confirmed by observed application request",
                None,
            );
            data.endpoints[index] = entry;
            report.received += 1;
        }
        Ok(())
    })?;
    // Recheck references under the inventory lock so concurrent writers cannot lose a live snapshot.
    if !retired.is_empty() {
        let dir = super::storage::directory(base, false)?;
        let _guard =
            crate::locking::Guard::acquire_cancellable(&dir.join(".endpoints.lock"), cancel)?;
        let latest = super::storage::load(base)?;
        let used: std::collections::BTreeSet<_> = latest
            .endpoints
            .iter()
            .chain(
                latest
                    .adjustments
                    .values()
                    .filter_map(|a| a.replacement.as_ref()),
            )
            .filter_map(|e| e.captured.as_ref().map(|r| r.snapshot.as_str()))
            .collect();
        for name in retired {
            if !used.contains(name.as_str()) {
                let _ = snapshots::remove(base, &name);
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, std::path::PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("app");
        std::fs::create_dir(&base).unwrap();
        (temp, base)
    }
    fn flow(method: &str, url: &str) -> Observation {
        Observation {
            method: method.into(),
            url: url.into(),
            headers: vec![
                ("Authorization".into(), "Bearer private-fixture".into()),
                ("Content-Type".into(), "application/json".into()),
            ],
            body_base64: STANDARD.encode(b"{\"secret\":\"body-fixture\"}"),
            body_complete: true,
            source: "Synthetic capture".into(),
        }
    }
    fn seed(base: &Path, method: &str, path: &str) -> Endpoint {
        let e = endpoint(
            Input {
                method: method.into(),
                path: path.into(),
                base_url: None,
                notes: String::new(),
            },
            Origin::Manual,
            None,
        )
        .unwrap();
        super::super::storage::put(base, e.clone(), &AtomicBool::new(false)).unwrap();
        e
    }
    #[test]
    fn matching_confirms_base_and_unknown_method_and_stores_body_outside_inventory() {
        let (_temp, base) = setup();
        let original = seed(&base, "UNKNOWN", "v1/items/{id}");
        let f = flow(
            "POST",
            "https://api.test/mobile/v1/items/42?parameter=value",
        );
        let report = merge(&base, std::slice::from_ref(&f), &AtomicBool::new(false)).unwrap();
        assert_eq!((report.matched, report.added), (1, 0));
        let entries = super::super::storage::load(&base).unwrap().endpoints;
        let e = &entries[0];
        assert_eq!(e.id, original.id);
        assert_eq!(e.method, "POST");
        assert_eq!(e.base_urls, ["https://api.test/mobile/"]);
        let saved = read_endpoint(&base, &e.id, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert_eq!(saved.body_base64, f.body_base64);
        let raw = saved.request(RequestFormat::Burp).unwrap();
        assert!(raw.contains("POST /mobile/v1/items/42?parameter=value HTTP/1.1"));
        assert!(raw.contains("Authorization: Bearer private-fixture"));
        assert!(raw.ends_with("{\"secret\":\"body-fixture\"}"));
        let inventory = std::fs::read_to_string(base.join("API/endpoints.json")).unwrap();
        assert!(!inventory.contains("private-fixture") && !inventory.contains("body-fixture"));
    }
    #[test]
    fn ambiguous_paths_different_methods_and_prefix_lookalikes_do_not_overwrite_static_rows() {
        let (_temp, base) = setup();
        seed(&base, "GET", "v1/users");
        seed(&base, "UNKNOWN", "v1/items/{id}");
        seed(&base, "UNKNOWN", "v1/items/{item}");
        let report = merge(
            &base,
            &[
                flow("POST", "https://api.test/v1/users"),
                flow("GET", "https://api.test/v1/items/1"),
                flow("GET", "https://api.test/v1/users-extra"),
            ],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((report.added, report.matched), (3, 0));
        let data = super::super::storage::load(&base).unwrap();
        assert_eq!(data.endpoints.len(), 6);
        assert_eq!(data.endpoints[0].method, "GET");
        assert!(data.endpoints[1].captured.is_none() && data.endpoints[2].captured.is_none());
    }
    #[test]
    fn snapshot_replacement_is_bounded_and_incomplete_bodies_are_not_silently_replayed() {
        let (_temp, base) = setup();
        let mut f = flow("POST", "https://api.test/new");
        merge(&base, std::slice::from_ref(&f), &AtomicBool::new(false)).unwrap();
        f.body_base64 = STANDARD.encode(b"new body");
        merge(&base, std::slice::from_ref(&f), &AtomicBool::new(false)).unwrap();
        assert_eq!(
            std::fs::read_dir(base.join("API/Requests"))
                .unwrap()
                .count(),
            1
        );
        f.body_complete = false;
        f.body_base64.clear();
        merge(&base, std::slice::from_ref(&f), &AtomicBool::new(false)).unwrap();
        let data = super::super::storage::load(&base).unwrap();
        let saved = read_endpoint(&base, &data.endpoints[0].id, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert!(saved.body_complete);
        assert!(
            f.request(RequestFormat::Burp)
                .unwrap()
                .contains("REPLACE_WITH_BODY")
        );
        assert_eq!(
            std::fs::read_dir(base.join("API/Requests"))
                .unwrap()
                .count(),
            1
        );
    }
    #[test]
    fn exact_confirmed_urls_match_normalized_paths_before_template_inference() {
        let (_temp, base) = setup();
        let e = endpoint(
            Input {
                method: "GET".into(),
                path: "v1/../status".into(),
                base_url: Some("https://api.test/mobile/".into()),
                notes: String::new(),
            },
            Origin::Manual,
            None,
        )
        .unwrap();
        super::super::storage::put(&base, e.clone(), &AtomicBool::new(false)).unwrap();
        let report = merge(
            &base,
            &[flow("GET", "https://api.test/mobile/status")],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((report.matched, report.added), (1, 0));
        let data = super::super::storage::load(&base).unwrap();
        assert_eq!(data.endpoints[0].base_urls, ["https://api.test/mobile/"]);
    }
}
