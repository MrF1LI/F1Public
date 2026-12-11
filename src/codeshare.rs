//! Read-only access to Frida's public CodeShare JSON API.
#[cfg(any(feature = "codeshare", test))]
use anyhow::Context;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
#[cfg(any(feature = "codeshare", test))]
use serde_json::Value;

#[cfg(any(feature = "codeshare", test))]
const ORIGIN: &str = "https://codeshare.frida.re/";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub owner: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub frida_version: String,
    pub likes: u64,
    pub url: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Script {
    pub project: Project,
    pub source: String,
    pub sha256: String,
}
impl Script {
    pub fn filename(&self) -> String {
        format!(
            "codeshare-{}.js",
            self.project.slug.chars().take(40).collect::<String>()
        )
    }
}
pub enum Request {
    Search { query: String, limit: usize },
    Fetch { owner: String, slug: String },
}
pub enum Reply {
    Search(Vec<Project>),
    Script(Script),
}
/// A cancellable native worker shared by terminal frontends; no UI or AI dependency.
pub struct Run {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    result: std::sync::mpsc::Receiver<Result<Reply, String>>,
}
impl Run {
    pub fn start(request: Request) -> Self {
        use std::{
            sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
                mpsc,
            },
            time::Duration,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = cancel.clone();
        let (tx, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result=(||->Result<Reply> {
                let runtime=tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                let result=runtime.block_on(async {
                    let operation=async {match request {
                        Request::Search {query,limit}=>Ok(Reply::Search(search(&query,limit).await?)),
                        Request::Fetch {owner,slug}=>Ok(Reply::Script(fetch(&owner,&slug).await?)),
                    }};
                    let cancelled=async {while !stopped.load(Ordering::Relaxed){tokio::time::sleep(Duration::from_millis(25)).await;}};
                    tokio::select! {result=operation=>result,_=cancelled=>anyhow::bail!("CodeShare request cancelled")}
                });
                runtime.shutdown_timeout(Duration::from_millis(100));
                result
            })().map_err(|error|error.to_string());
            let _ = tx.send(result);
        });
        Self {
            cancel,
            worker: Some(worker),
            result,
        }
    }
    pub fn poll(&mut self) -> Option<Result<Reply, String>> {
        let reply = match self.result.try_recv() {
            Ok(reply) => Some(reply),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("CodeShare worker stopped".into()))
            }
            Err(_) => None,
        };
        if reply.is_some()
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
        reply
    }
    pub fn cancel(&self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[cfg(any(feature = "codeshare", test))]
fn clean(value: &str, limit: usize) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}
fn identifier(owner: &str, slug: &str) -> Result<()> {
    ensure!(
        !owner.is_empty()
            && owner.len() <= 128
            && owner
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')),
        "Invalid CodeShare author"
    );
    ensure!(
        !slug.is_empty()
            && slug.len() <= 200
            && slug.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'),
        "Invalid CodeShare project slug"
    );
    Ok(())
}
#[cfg(any(feature = "codeshare", test))]
fn project(value: &Value) -> Result<Project> {
    let owner = value["owner"]
        .as_str()
        .context("CodeShare result has no author")?;
    let slug = value["slug"]
        .as_str()
        .context("CodeShare result has no slug")?;
    identifier(owner, slug)?;
    let mut url = url::Url::parse(ORIGIN)?;
    url.path_segments_mut()
        .unwrap()
        .push(&format!("@{owner}"))
        .push(slug)
        .push("");
    Ok(Project {
        owner: owner.into(),
        slug: slug.into(),
        title: clean(value["project_name"].as_str().unwrap_or(slug), 160),
        description: clean(value["description"].as_str().unwrap_or_default(), 2048),
        frida_version: clean(value["frida_version"].as_str().unwrap_or_default(), 64),
        likes: value["likes"].as_u64().unwrap_or(0),
        url: url.into(),
    })
}
#[cfg(any(feature = "codeshare", test))]
fn decode_search(value: Value, limit: usize) -> Result<Vec<Project>> {
    let values = value
        .as_array()
        .context("CodeShare returned an unexpected search response")?;
    values.iter().take(limit).map(project).collect()
}
#[cfg(any(feature = "codeshare", test))]
fn decode_script(value: Value, owner: &str, slug: &str) -> Result<Script> {
    let project = project(&value)?;
    ensure!(
        project.owner.eq_ignore_ascii_case(owner) && project.slug.eq_ignore_ascii_case(slug),
        "CodeShare returned a different project"
    );
    let source = value["source"]
        .as_str()
        .context("CodeShare returned no JavaScript source")?
        .to_owned();
    ensure!(
        !source.trim().is_empty() && source.len() <= 256 * 1024 && !source.contains('\0'),
        "CodeShare script is empty, invalid, or exceeds 256 KiB"
    );
    let sha256 = crate::dynamic::script_hash(&source);
    Ok(Script {
        project,
        source,
        sha256,
    })
}
#[cfg(feature = "codeshare")]
async fn get(url: url::Url) -> Result<Value> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("f1tool/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut response = client
        .get(url)
        .send()
        .await
        .context("Cannot reach Frida CodeShare")?;
    ensure!(
        response.status().is_success(),
        "CodeShare returned HTTP {}",
        response.status().as_u16()
    );
    const LIMIT: usize = 2 * 1024 * 1024;
    ensure!(
        response.content_length().is_none_or(|n| n <= LIMIT as u64),
        "CodeShare response exceeds 2 MiB"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= LIMIT,
            "CodeShare response exceeds 2 MiB"
        );
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).context("CodeShare returned invalid JSON")
}
pub async fn search(query: &str, limit: usize) -> Result<Vec<Project>> {
    ensure!(
        !query.trim().is_empty() && query.len() <= 256 && !query.chars().any(char::is_control),
        "Enter 1–256 bytes to search CodeShare"
    );
    ensure!(
        (1..=100).contains(&limit),
        "Request 1–100 CodeShare results"
    );
    #[cfg(feature = "codeshare")]
    {
        let mut url = url::Url::parse(ORIGIN)?.join("api/projects/search")?;
        url.query_pairs_mut()
            .append_pair("query", query.trim())
            .append_pair("limit", &limit.to_string());
        decode_search(get(url).await?, limit)
    }
    #[cfg(not(feature = "codeshare"))]
    anyhow::bail!("CodeShare is not included in this build; enable the codeshare feature")
}
pub async fn fetch(owner: &str, slug: &str) -> Result<Script> {
    identifier(owner, slug)?;
    #[cfg(feature = "codeshare")]
    {
        let mut url = url::Url::parse(ORIGIN)?.join("api/project/")?;
        url.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .push(owner)
            .push(slug)
            .push("");
        decode_script(get(url).await?, owner, slug)
    }
    #[cfg(not(feature = "codeshare"))]
    anyhow::bail!("CodeShare is not included in this build; enable the codeshare feature")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> Value {
        json!({"owner":"tester","slug":"android-bypass","project_name":"Android & Java bypass","description":"A public script","frida_version":"17.0","likes":3,"source":"console.log('fixture');"})
    }
    #[cfg(feature = "codeshare")]
    #[tokio::test(flavor = "current_thread")]
    #[ignore = "requires public Frida CodeShare network access; never executes scripts"]
    async fn live_public_search_and_script_preview() {
        let projects = search("bypass", 1).await.unwrap();
        assert_eq!(projects.len(), 1);
        let project = &projects[0];
        let script = fetch(&project.owner, &project.slug).await.unwrap();
        assert_eq!(script.sha256, crate::dynamic::script_hash(&script.source));
        assert!(!script.source.trim().is_empty());
    }
    #[test]
    fn official_shapes_are_decoded_without_html_or_executable_metadata() {
        let value = fixture();
        let list = decode_search(json!([value.clone(), value.clone()]), 1).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Android & Java bypass");
        assert_eq!(
            list[0].url,
            "https://codeshare.frida.re/@tester/android-bypass/"
        );
        let script = decode_script(value, "tester", "android-bypass").unwrap();
        assert_eq!(script.sha256, crate::dynamic::script_hash(&script.source));
        assert!(decode_script(fixture(), "other", "android-bypass").is_err());
        assert!(identifier("../user", "bypass").is_err());
        assert!(identifier("user", "a/../b").is_err());
        assert!(decode_search(json!({"error":"Missing query"}), 10).is_err());
        let mut large = fixture();
        large["source"] = json!("x".repeat(256 * 1024 + 1));
        assert!(decode_script(large, "tester", "android-bypass").is_err());
    }
}
