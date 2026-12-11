//! Offline request templates. Exporting never contacts the endpoint or executes curl.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestFormat {
    Burp,
    Curl,
}
impl std::str::FromStr for RequestFormat {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        match value {
            "burp" => Ok(Self::Burp),
            "curl" => Ok(Self::Curl),
            _ => anyhow::bail!("Request format must be burp or curl"),
        }
    }
}
/// Use the first confirmed URL. Missing method, host or path stays an explicit placeholder.
/// Headers, authentication and bodies are omitted because the inventory does not model them.
pub fn request(endpoint: &Endpoint, format: RequestFormat) -> Result<String> {
    let method = if endpoint.method == "UNKNOWN" {
        "REPLACE_WITH_METHOD"
    } else {
        &endpoint.method
    };
    ensure!(
        !method.is_empty()
            && method.len() <= 32
            && method
                .bytes()
                .all(|b| b.is_ascii_uppercase() || matches!(b, b'-' | b'_')),
        "Invalid endpoint HTTP method"
    );
    ensure!(
        !endpoint.path.chars().any(char::is_control),
        "Invalid endpoint path"
    );
    let confirmed = endpoint.urls.first().cloned().or_else(|| {
        resolve_urls(&endpoint.path, &endpoint.base_urls)
            .into_iter()
            .next()
    });
    let placeholder_host = confirmed.is_none();
    let mut url = if let Some(target) = confirmed {
        valid_url(&target)?;
        url::Url::parse(&target)?
    } else {
        let path = if endpoint.path.starts_with('<') || endpoint.path.is_empty() {
            "/REPLACE_WITH_PATH"
        } else {
            &endpoint.path
        };
        // Joining against a private placeholder also handles query strings and path templates.
        let base = url::Url::parse("https://placeholder.invalid/")?;
        let joined = base.join(path)?;
        ensure!(
            joined.origin() == base.origin(),
            "Endpoint has no confirmed HTTP(S) URL"
        );
        joined
    };
    url.set_fragment(None);
    let host = if placeholder_host {
        "REPLACE_WITH_HOST".to_owned()
    } else {
        url[url::Position::BeforeHost..url::Position::AfterPort].to_owned()
    };
    let restore_templates = |text: &str| text.replace("%7B", "{").replace("%7D", "}");
    let target = restore_templates(&url[url::Position::BeforePath..url::Position::AfterQuery]);
    match format {
        RequestFormat::Burp => Ok(format!(
            "{method} {target} HTTP/1.1\r\nHost: {host}\r\n\r\n"
        )),
        RequestFormat::Curl => {
            let uri = format!("{}://{host}{target}", url.scheme());
            Ok(format!(
                "curl --globoff --request {} --url {}",
                shell_words::quote(method),
                shell_words::quote(&uri)
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(path: &str, base: Option<&str>) -> Endpoint {
        endpoint(
            Input {
                method: "POST".into(),
                path: path.into(),
                base_url: base.map(str::to_owned),
                notes: String::new(),
            },
            Origin::Manual,
            None,
        )
        .unwrap()
    }
    #[test]
    fn request_templates_preserve_method_port_query_and_retrofit_parameters() {
        let e = entry(
            "v1/users/{id}?q=a%20b",
            Some("https://api.test:8443/mobile/"),
        );
        assert_eq!(
            request(&e, RequestFormat::Burp).unwrap(),
            "POST /mobile/v1/users/{id}?q=a%20b HTTP/1.1\r\nHost: api.test:8443\r\n\r\n"
        );
        let command = request(&e, RequestFormat::Curl).unwrap();
        assert_eq!(
            shell_words::split(&command).unwrap(),
            [
                "curl",
                "--globoff",
                "--request",
                "POST",
                "--url",
                "https://api.test:8443/mobile/v1/users/{id}?q=a%20b"
            ]
        );
    }
    #[test]
    fn unknown_values_stay_placeholders_and_no_body_or_auth_is_invented() {
        let mut e = entry("/v1/login", None);
        e.method = "UNKNOWN".into();
        assert_eq!(
            request(&e, RequestFormat::Burp).unwrap(),
            "REPLACE_WITH_METHOD /v1/login HTTP/1.1\r\nHost: REPLACE_WITH_HOST\r\n\r\n"
        );
        e.path = "<unresolved: Routes.PATH>".into();
        assert!(
            request(&e, RequestFormat::Curl)
                .unwrap()
                .contains("https://REPLACE_WITH_HOST/REPLACE_WITH_PATH")
        );
    }
    #[test]
    fn curl_quotes_shell_metacharacters_and_burp_excludes_fragments() {
        let e = entry(
            "https://[::1]:8080/test?q='$(touch%20/tmp/nope)'#fragment",
            None,
        );
        let command = request(&e, RequestFormat::Curl).unwrap();
        let args = shell_words::split(&command).unwrap();
        assert_eq!(args.len(), 6);
        assert!(args[5].contains("$(touch%20/tmp/nope)"));
        assert!(!args[5].contains("fragment"));
        assert!(
            request(&e, RequestFormat::Burp)
                .unwrap()
                .contains("Host: [::1]:8080\r\n")
        );
        let mut invalid = e;
        invalid.urls = vec!["https://user:secret@api.test/".into()];
        assert!(request(&invalid, RequestFormat::Burp).is_err());
        invalid.urls.clear();
        invalid.path = "/ok\r\nInjected: yes".into();
        assert!(request(&invalid, RequestFormat::Burp).is_err());
    }
}
