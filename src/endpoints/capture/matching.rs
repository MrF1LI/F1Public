//! Match exact URLs first, then anchored Retrofit paths; ambiguous matches remain separate.
use super::*;
fn expression(route: &str) -> String {
    let mut output = String::new();
    let mut text = route;
    while let Some(start) = text.find('{') {
        output.push_str(&regex::escape(&text[..start]));
        if let Some(end) = text[start + 1..].find('}') {
            let name = &text[start + 1..start + 1 + end];
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                output.push_str("[^/]+");
                text = &text[start + end + 2..];
                continue;
            }
        }
        output.push_str("\\{");
        text = &text[start + 1..];
    }
    output.push_str(&regex::escape(text));
    output
}
pub(super) fn find(entries: &[Endpoint], flow: &Observation) -> Result<Option<(usize, String)>> {
    let actual = url::Url::parse(&flow.url)?;
    let present: std::collections::BTreeSet<_> = actual
        .query_pairs()
        .map(|(key, _)| key.into_owned())
        .collect();
    let mut candidates = vec![];
    for (index, entry) in entries.iter().enumerate() {
        if entry.method != flow.method && entry.method != "UNKNOWN" {
            continue;
        }
        let exact = entry
            .urls
            .iter()
            .any(|uri| uri == &flow.url || url::Url::parse(uri).is_ok_and(|u| u == actual));
        if exact {
            let proven = entry
                .base_urls
                .iter()
                .find(|base| {
                    super::super::resolve_urls(&entry.path, std::slice::from_ref(base))
                        .iter()
                        .any(|uri| url::Url::parse(uri).is_ok_and(|u| u == actual))
                })
                .cloned();
            let prefix = entry
                .base_urls
                .iter()
                .filter_map(|base| url::Url::parse(base).ok().map(|u| (base, u)))
                .filter(|(_, u)| {
                    u.origin() == actual.origin() && actual.path().starts_with(u.path())
                })
                .max_by_key(|(_, u)| u.path().len())
                .map(|(base, _)| base.clone());
            candidates.push((
                100 + if entry.method == flow.method { 5 } else { 0 },
                index,
                proven
                    .or(prefix)
                    .unwrap_or_else(|| format!("{}/", actual.origin().ascii_serialization())),
            ));
            continue;
        }
        let absolute = url::Url::parse(&entry.path)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"));
        if absolute
            .as_ref()
            .is_some_and(|u| u.origin() != actual.origin())
        {
            continue;
        }
        let route = absolute
            .as_ref()
            .map(|u| u[url::Position::BeforePath..url::Position::AfterQuery].to_owned())
            .unwrap_or_else(|| entry.path.clone());
        if route.starts_with('<') || route.is_empty() {
            continue;
        }
        let (path, query) = route
            .split_once('?')
            .map_or((route.as_str(), None), |(p, q)| (p, Some(q)));
        let required: std::collections::BTreeSet<_> = query
            .map(|q| {
                url::form_urlencoded::parse(q.as_bytes())
                    .map(|(k, _)| k.into_owned())
                    .collect()
            })
            .unwrap_or_default();
        if !required.is_subset(&present) {
            continue;
        }
        let offset = if !path.contains('{') {
            if path.starts_with('/') {
                (actual.path() == path).then_some(0)
            } else {
                actual
                    .path()
                    .strip_suffix(path)
                    .filter(|prefix| prefix.ends_with('/'))
                    .map(str::len)
            }
        } else {
            let regex = regex::Regex::new(&format!(
                "{}({})$",
                if path.starts_with('/') {
                    "^"
                } else {
                    "(?:^|/)"
                },
                expression(path)
            ))?;
            regex
                .captures(actual.path())
                .and_then(|c| c.get(1))
                .map(|matched| matched.start())
        };
        let Some(offset) = offset else {
            continue;
        };
        let prefix = &actual.path()[..offset];
        let inferred = format!(
            "{}{}",
            actual.origin().ascii_serialization(),
            if prefix.is_empty() { "/" } else { prefix }
        );
        let base = if path.starts_with('/') {
            format!("{}/", actual.origin().ascii_serialization())
        } else {
            inferred
        };
        let known_host = entry
            .base_urls
            .iter()
            .filter_map(|b| url::Url::parse(b).ok())
            .any(|u| u.origin() == actual.origin());
        if !entry.base_urls.is_empty() && !known_host {
            continue;
        }
        let score = if known_host { 80 } else { 60 }
            + if entry.method == flow.method { 5 } else { 0 }
            + if query.is_some_and(|q| Some(q) == actual.query()) {
                2
            } else {
                0
            };
        candidates.push((score, index, base));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    if candidates.len() > 1 && candidates[0].0 == candidates[1].0 {
        return Ok(None);
    }
    Ok(candidates.into_iter().next().map(|(_, i, b)| (i, b)))
}
