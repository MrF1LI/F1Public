//! Import observed requests from a proxy HAR through the same merge operation as live capture.
use super::*;
use std::{fs, io::Read};
pub fn import_har(base: &Path, file: &Path, cancel: &AtomicBool) -> Result<Report> {
    let mut bytes = vec![];
    fs::File::open(file)?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 16 * 1024 * 1024, "HAR exceeds 16 MiB");
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    let entries = value["log"]["entries"]
        .as_array()
        .context("HAR needs log.entries")?;
    ensure!(
        entries.len() <= 2000,
        "Import at most 2000 HAR entries at once"
    );
    let mut observations = vec![];
    for entry in entries {
        check(cancel)?;
        ensure!(
            entry["_f1Template"] != true,
            "This HAR contains unsent F1 templates, not captured traffic"
        );
        let req = &entry["request"];
        let mut headers = vec![];
        for h in req["headers"]
            .as_array()
            .context("HAR request needs headers")?
        {
            let name = h["name"].as_str().context("Header name missing")?;
            let value = h["value"].as_str().context("Header value missing")?;
            if name == ":authority" {
                headers.push(("Host".into(), value.into()));
            } else if !name.starts_with(':') {
                headers.push((name.to_owned(), value.to_owned()));
            }
        }
        if !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("cookie"))
        {
            let cookies = req["cookies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| Some(format!("{}={}", c["name"].as_str()?, c["value"].as_str()?)))
                .collect::<Vec<_>>();
            if !cookies.is_empty() {
                headers.push(("Cookie".into(), cookies.join("; ")));
            }
        }
        if !headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            && let Some(mime) = req["postData"]["mimeType"].as_str()
        {
            headers.push(("Content-Type".into(), mime.into()));
        }
        let mut complete = entry["_f1BodyComplete"].as_bool().unwrap_or(true);
        let mut body = if let Some(text) = req["postData"]["text"].as_str() {
            if req["postData"]["encoding"] == "base64" || req["postData"]["_encoding"] == "base64" {
                STANDARD.decode(text)?
            } else {
                text.as_bytes().to_vec()
            }
        } else if req["postData"]["mimeType"]
            .as_str()
            .is_some_and(|s| s.starts_with("application/x-www-form-urlencoded"))
        {
            let mut encoded = url::form_urlencoded::Serializer::new(String::new());
            for p in req["postData"]["params"]
                .as_array()
                .context("HAR form parameters missing")?
            {
                encoded.append_pair(
                    p["name"].as_str().context("Form name missing")?,
                    p["value"].as_str().unwrap_or_default(),
                );
            }
            encoded.finish().into_bytes()
        } else {
            if req["bodySize"].as_i64().is_some_and(|n| n > 0) || req.get("postData").is_some() {
                complete = false;
            }
            vec![]
        };
        if body.len() > MAX_BODY {
            body.truncate(MAX_BODY);
            complete = false;
        }
        observations.push(Observation {
            method: req["method"].as_str().context("HAR method missing")?.into(),
            url: req["url"].as_str().context("HAR URL missing")?.into(),
            headers,
            body_base64: STANDARD.encode(body),
            body_complete: complete,
            source: "Proxy HAR import".into(),
        });
    }
    merge(base, &observations, cancel)
}
