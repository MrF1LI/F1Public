//! Portable HTTP notebook documents: an absolute request URL, headers and body.
use super::http::Request;
use anyhow::{Context, Result, ensure};
impl Request {
    pub fn from_document(source: &str) -> Result<Self> {
        let (line, rest) = source
            .split_once('\n')
            .context("HTTP cell needs a request line, headers and a blank line")?;
        let parts = line.split_whitespace().collect::<Vec<_>>();
        ensure!(
            parts.len() == 3,
            "Use METHOD https://host/path HTTP/1.1 on the first line"
        );
        ensure!(
            !parts[1].contains(['{', '}']),
            "Replace path parameters before sending"
        );
        let target = url::Url::parse(parts[1])
            .context("HTTP cell request line must contain an absolute HTTP(S) URL")?;
        let mut path = target.path().to_owned();
        if let Some(query) = target.query() {
            path.push('?');
            path.push_str(query);
        }
        let input = Self {
            target: target.to_string(),
            raw: format!("{} {path} {}\n{rest}", parts[0], parts[2]),
        };
        input.validate()?;
        Ok(input)
    }
    pub fn document(&self) -> Result<String> {
        let summary = self.summary()?;
        let (_, rest) = self
            .raw
            .split_once('\n')
            .context("Request needs headers and a blank line")?;
        Ok(format!(
            "{} {} HTTP/1.1\n{rest}",
            summary.method, summary.url
        ))
    }
}
