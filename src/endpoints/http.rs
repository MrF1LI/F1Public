//! Explicit, cancellable HTTP replay. This transport is independent of AI and all frontends.
use super::*;
use anyhow::Context;
use serde::{Deserialize, Serialize};

pub const MAX_REQUEST: usize = 1024 * 1024;
pub const MAX_RESPONSE: usize = 2 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub target: String,
    pub raw: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    pub status: u16,
    pub status_line: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub body_encoding: String,
    pub elapsed_ms: u128,
    pub truncated: bool,
}
impl Response {
    pub fn display(&self) -> String {
        // Display is plain terminal text; JSON keeps the original body for programmatic use.
        let body: String = self
            .body
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
            .collect();
        let headers = self
            .headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "{}\n{}\n\n{}{}{}",
            self.status_line,
            headers,
            if self.body_encoding == "base64" {
                "[Binary body, base64]\n"
            } else {
                ""
            },
            body,
            if self.truncated {
                "\n[Response truncated at 2 MiB]"
            } else {
                ""
            }
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RequestSummary {
    pub method: String,
    pub url: String,
}
impl Request {
    pub fn validate(&self) -> Result<()> {
        parse(self)?;
        Ok(())
    }
    pub fn summary(&self) -> Result<RequestSummary> {
        let parsed = parse(self)?;
        Ok(RequestSummary {
            method: parsed.method,
            url: parsed.url.to_string(),
        })
    }
}
#[derive(Debug)]
#[cfg_attr(not(feature = "api-http"), allow(dead_code))]
struct Parsed {
    url: url::Url,
    method: String,
    headers: Vec<(String, String)>,
    body: String,
}
fn parse(input: &Request) -> Result<Parsed> {
    ensure!(input.raw.len() <= MAX_REQUEST, "Request exceeds 1 MiB");
    valid_url(&input.target)?;
    ensure!(
        !input.target.contains("REPLACE_WITH_") && !input.raw.contains("REPLACE_WITH_"),
        "Replace request placeholders before sending"
    );
    let (head, body) = input
        .raw
        .split_once("\r\n\r\n")
        .or_else(|| input.raw.split_once("\n\n"))
        .context("Request needs a blank line between headers and body")?;
    let head = head.replace("\r\n", "\n");
    let mut lines = head.lines();
    let first: Vec<_> = lines
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    ensure!(
        first.len() == 3 && matches!(first[2], "HTTP/1.0" | "HTTP/1.1" | "HTTP/2" | "HTTP/2.0"),
        "Use METHOD /path HTTP/1.1 on the first line"
    );
    ensure!(
        first[0] != "UNKNOWN"
            && first[0]
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b == b'-'),
        "Set a known HTTP method before sending"
    );
    let base = url::Url::parse(&input.target)?;
    let mut url = base.join(first[1])?;
    ensure!(
        url.origin() == base.origin() && first[1].starts_with('/'),
        "Request path must start with / and stay on the target origin"
    );
    ensure!(
        !url.as_str().contains(['{', '}']) && !first[1].contains(['{', '}']),
        "Replace path parameters before sending"
    );
    url.set_fragment(None);
    let mut headers = vec![];
    for line in lines {
        ensure!(!line.contains('\r'), "Malformed request header");
        let (key, value) = line
            .split_once(':')
            .context("Use Name: value for each request header")?;
        ensure!(
            !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)),
            "Invalid header name"
        );
        ensure!(
            !value.chars().any(|c| c.is_control() && c != '\t'),
            "Invalid header value"
        );
        ensure!(
            !key.eq_ignore_ascii_case("transfer-encoding"),
            "Chunked request framing is unsupported; use a plain body"
        );
        // The HTTP client computes framing from the edited body, including after body edits.
        if !key.eq_ignore_ascii_case("content-length") {
            headers.push((key.into(), value.trim().into()));
        }
    }
    Ok(Parsed {
        url,
        method: first[0].into(),
        headers,
        body: body.into(),
    })
}
fn check_request(cancel: &AtomicBool) -> Result<()> {
    ensure!(
        !cancel.load(std::sync::atomic::Ordering::Relaxed),
        "HTTP request cancelled"
    );
    Ok(())
}
#[cfg(feature = "api-http")]
pub async fn send(input: Request, cancel: &AtomicBool) -> Result<Response> {
    send_with_timeout(input, cancel, std::time::Duration::from_secs(30)).await
}
#[cfg(feature = "api-http")]
pub async fn send_with_timeout(
    input: Request,
    cancel: &AtomicBool,
    timeout: std::time::Duration,
) -> Result<Response> {
    ensure!(
        !timeout.is_zero() && timeout <= std::time::Duration::from_secs(3600),
        "HTTP timeout must be positive and at most one hour"
    );
    let parsed = parse(&input)?;
    check_request(cancel)?;
    let operation = async {
        let started = std::time::Instant::now();
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(timeout)
            .build()?;
        let mut builder = client.request(
            reqwest::Method::from_bytes(parsed.method.as_bytes())?,
            parsed.url,
        );
        for (k, v) in parsed.headers {
            builder = builder.header(&k, &v);
        }
        let mut response = builder.body(parsed.body).send().await?;
        let status = response.status();
        let status_line = format!("{:?} {}", response.version(), status);
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.to_string(),
                    v.to_str().unwrap_or("[non-text header]").to_owned(),
                )
            })
            .collect();
        let mut bytes = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response.chunk().await? {
            let take = chunk.len().min(MAX_RESPONSE - bytes.len());
            bytes.extend_from_slice(&chunk[..take]);
            if take < chunk.len() {
                truncated = true;
                break;
            }
        }
        let (body, body_encoding) = match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => (text, "utf-8"),
            other => {
                use base64::Engine;
                let bytes = match other {
                    Ok(text) => text.into_bytes(),
                    Err(e) => e.into_bytes(),
                };
                (
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                    "base64",
                )
            }
        };
        Ok::<_, anyhow::Error>(Response {
            status: status.as_u16(),
            status_line,
            headers,
            body,
            body_encoding: body_encoding.into(),
            elapsed_ms: started.elapsed().as_millis(),
            truncated,
        })
    };
    tokio::pin!(operation);
    loop {
        tokio::select! { result = &mut operation => return result, _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => check_request(cancel)?, }
    }
}
#[cfg(not(feature = "api-http"))]
pub async fn send(input: Request, cancel: &AtomicBool) -> Result<Response> {
    let _ = parse(&input)?;
    check_request(cancel)?;
    anyhow::bail!("HTTP replay is unavailable in this build; enable the api-http feature")
}
#[cfg(not(feature = "api-http"))]
pub async fn send_with_timeout(
    input: Request,
    cancel: &AtomicBool,
    _timeout: std::time::Duration,
) -> Result<Response> {
    send(input, cancel).await
}

pub fn is_timeout(error: &anyhow::Error) -> bool {
    #[cfg(feature = "api-http")]
    {
        error.chain().any(|e| {
            e.downcast_ref::<reqwest::Error>()
                .is_some_and(reqwest::Error::is_timeout)
        })
    }
    #[cfg(not(feature = "api-http"))]
    {
        let _ = error;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_request_parsing_keeps_query_and_body_and_rejects_invalid_targets() {
        let mut input = Request { target:"https://api.test/".into(), raw:"POST /v1/login?x=1 HTTP/1.1\r\nHost: api.test\r\nContent-Length: 999\r\nContent-Type: application/json\r\n\r\n{\"name\":\"test\"}".into() };
        let parsed = parse(&input).unwrap();
        assert_eq!(parsed.url.as_str(), "https://api.test/v1/login?x=1");
        assert_eq!(parsed.body, "{\"name\":\"test\"}");
        assert!(
            !parsed
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        );
        input.raw = "GET //other.test/ HTTP/1.1\n\n".into();
        assert!(parse(&input).is_err());
        input.raw = "GET /{id} HTTP/1.1\n\n".into();
        assert!(parse(&input).is_err());
        input.target = "file:///etc/passwd".into();
        assert!(parse(&input).is_err());
    }
    #[cfg(feature = "api-http")]
    #[tokio::test(flavor = "current_thread")]
    async fn explicit_replay_preserves_body_headers_and_query_without_following_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let worker = tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut bytes = vec![];
            let mut chunk = [0u8; 2048];
            loop {
                let n = stream.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..n]);
                if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&bytes[..i]);
                    let size = head
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length: ")
                                .map(|s| s.parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= i + 4 + size {
                        break;
                    }
                }
            }
            stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/not-followed\r\nContent-Length: 3\r\n\r\nbye").await.unwrap();
            String::from_utf8(bytes).unwrap()
        });
        let result=send(Request{target:format!("http://{address}/"),raw:format!("POST /v1/test.?parameter=value HTTP/1.1\r\nHost: {address}\r\nContent-Length: 999\r\nX-Test: ok\r\n\r\nfirst\r\nsecond")},&AtomicBool::new(false)).await.unwrap();
        assert_eq!(result.status, 302);
        assert_eq!(result.body, "bye");
        let sent = worker.await.unwrap();
        assert!(sent.starts_with("POST /v1/test.?parameter=value HTTP/1.1"));
        assert!(sent.ends_with("first\r\nsecond"));
        assert!(sent.to_lowercase().contains("x-test: ok"));
        assert!(!sent.to_lowercase().contains("content-length: 999"));
    }
    #[cfg(feature = "api-http")]
    #[tokio::test(flavor = "current_thread")]
    async fn cancellation_stops_an_inflight_request() {
        use std::sync::{Arc, atomic::Ordering};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let worker = tokio::spawn(async move {
            let (_connection, _) = server.accept().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            flag.store(true, Ordering::Relaxed);
        });
        let start = std::time::Instant::now();
        let result = send(
            Request {
                target: format!("http://{address}/"),
                raw: format!("GET / HTTP/1.1\nHost: {address}\n\n"),
            },
            &cancel,
        )
        .await;
        assert!(result.unwrap_err().to_string().contains("cancelled"));
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        worker.abort();
    }
}
