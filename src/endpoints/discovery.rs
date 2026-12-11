//! Small comment-aware Java/Kotlin lexer, constant propagation and conservative Retrofit binding.
//! This intentionally reports unresolved expressions rather than guessing runtime configuration.
use super::*;
mod constants;
mod retrofit;
mod walk;
use crate::code_syntax::{Token, lex};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone)]
struct FileContext {
    path: PathBuf,
    owner: String,
    imports: Vec<String>,
}
struct File {
    context: FileContext,
    code: String,
    hash: String,
    tokens: Vec<Token>,
}
fn name(tokens: &[Token]) -> String {
    tokens.iter().map(|t| t.text.as_str()).collect()
}
fn matching(tokens: &[Token], start: usize, left: &str, right: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        if t.text == left {
            depth += 1
        }
        if t.text == right {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}
fn metadata(tokens: &[Token], key: &str) -> Vec<String> {
    tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| t.text == key)
        .filter_map(|(i, _)| {
            let end = (i + 1..tokens.len())
                .find(|j| tokens[*j].text == ";" || tokens[*j].line > tokens[i].line)?;
            let parts = &tokens[i + 1..end];
            Some(
                if let Some(alias) = parts.iter().position(|t| t.text == "as") {
                    format!("{} as {}", name(&parts[..alias]), name(&parts[alias + 1..]))
                } else {
                    name(parts).trim_start_matches("static").into()
                },
            )
        })
        .collect()
}
/// Evaluate the supported string-expression grammar with a caller-provided symbol lookup.
fn evaluate(
    tokens: &[Token],
    context: &FileContext,
    mut lookup: impl FnMut(&str) -> Result<Option<String>>,
) -> Result<Option<String>> {
    if tokens.is_empty() {
        return Ok(None);
    }
    let mut parts = vec![];
    let mut start = 0;
    let mut depth = 0;
    for (i, t) in tokens.iter().enumerate() {
        if t.text == "(" {
            depth += 1
        }
        if t.text == ")" {
            depth -= 1
        }
        if depth == 0 && t.text == "+" {
            parts.push(&tokens[start..i]);
            start = i + 1
        }
    }
    parts.push(&tokens[start..]);
    let mut value = String::new();
    for mut part in parts {
        while part.first().is_some_and(|t| t.text == "(")
            && matching(part, 0, "(", ")") == Some(part.len() - 1)
        {
            part = &part[1..part.len() - 1]
        }
        let piece = if let [token] = part
            && let Some(literal) = &token.value
        {
            if context.path.extension().is_some_and(|ext| ext == "kt") && literal.contains('$') {
                return Ok(None);
            }
            Some(literal.clone())
        } else {
            if part.is_empty()
                || !part.iter().all(|t| {
                    t.value.is_none()
                        && (t.text == "."
                            || t.text
                                .chars()
                                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$')))
                })
            {
                return Ok(None);
            }
            lookup(&name(part))?
        };
        let Some(piece) = piece else { return Ok(None) };
        if value.len().saturating_add(piece.len()) > 4096 {
            return Ok(None);
        }
        value.push_str(&piece);
    }
    Ok(Some(value))
}
fn evidence(file: &File, start: usize, end: usize) -> Evidence {
    let quote = file.code[start..end.min(file.code.len())].to_owned();
    Evidence {
        file: file.context.path.clone(),
        line: file.code[..start].bytes().filter(|b| *b == b'\n').count() + 1,
        source_hash: file.hash.clone(),
        quote,
    }
}
fn statement(t: &[Token], i: usize) -> (usize, usize) {
    let start = (0..i)
        .rev()
        .find(|j| matches!(t[*j].text.as_str(), ";" | "{" | "}"))
        .map_or(0, |j| j + 1);
    let end = (i..t.len())
        .find(|j| matches!(t[*j].text.as_str(), ";" | "{" | "}"))
        .unwrap_or(t.len());
    (start, end)
}
fn qualified(file: &FileContext, class: &str) -> String {
    if class.contains('.') {
        return class.into();
    }
    for import in &file.imports {
        if let Some((target, alias)) = import.split_once(" as ") {
            if alias == class {
                return target.into();
            }
        } else if import.ends_with(&format!(".{class}")) {
            return import.clone();
        }
    }
    let package = file.owner.rsplit_once('.').map(|p| p.0).unwrap_or("");
    format!("{package}.{class}")
}
fn block_at(tokens: &[Token], at: usize) -> Vec<usize> {
    let mut blocks = vec![];
    for (i, token) in tokens.iter().enumerate().take(at) {
        if token.text == "{" {
            blocks.push(i);
        }
        if token.text == "}" {
            blocks.pop();
        }
    }
    blocks
}
fn fluent_chain(tokens: &[Token], base: usize, create: usize) -> bool {
    if base >= create {
        return false;
    }
    let Some(mut end) = matching(tokens, base + 1, "(", ")") else {
        return false;
    };
    // Between baseUrl and create permit only chained method calls, never another statement.
    while end + 2 < create {
        if tokens[end + 1].text != "." || tokens.get(end + 3).is_none_or(|t| t.text != "(") {
            return false;
        }
        let Some(next) = matching(tokens, end + 3, "(", ")") else {
            return false;
        };
        end = next;
    }
    end + 2 == create && tokens[end + 1].text == "."
}
#[derive(Clone)]
struct Config {
    file: usize,
    token: usize,
    url: Option<String>,
    variable: Option<String>,
    block: Vec<usize>,
}
fn configs(
    files: &[File],
    values: &mut impl constants::Values,
) -> Result<(Vec<BaseUrl>, Vec<Config>)> {
    let mut bases = vec![];
    let mut configs = vec![];
    for (f, file) in files.iter().enumerate() {
        let t = &file.tokens;
        if !file.code.contains("retrofit") && !file.code.contains("Retrofit") {
            continue;
        }
        for i in 1..t.len().saturating_sub(1) {
            if t[i].text != "baseUrl" || t[i - 1].text != "." || t[i + 1].text != "(" {
                continue;
            }
            let Some(end) = matching(t, i + 1, "(", ")") else {
                continue;
            };
            let expression = name(&t[i + 2..end]);
            let url = values
                .resolve(&t[i + 2..end], &file.context)?
                .filter(|s| valid_url(s).is_ok());
            if url.is_none() {
                values.unresolved();
            }
            let (start, _) = statement(t, i);
            let variable = (start..i)
                .rev()
                .find(|j| t[*j].text == "=")
                .and_then(|j| j.checked_sub(1))
                .map(|j| t[j].text.clone());
            bases.push(BaseUrl {
                url: url.clone(),
                expression,
                evidence: evidence(file, t[i].start, t[end].end),
            });
            configs.push(Config {
                file: f,
                token: i,
                url,
                variable,
                block: block_at(t, i),
            });
        }
    }
    Ok((bases, configs))
}
fn bindings(files: &[File], configs: &[Config]) -> BTreeMap<String, BTreeSet<String>> {
    let mut result: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (fi, file) in files.iter().enumerate() {
        let t = &file.tokens;
        for i in 1..t.len().saturating_sub(3) {
            if t[i].text != "create" || t[i - 1].text != "." || t[i + 1].text != "(" {
                continue;
            }
            let Some(end) = matching(t, i + 1, "(", ")") else {
                continue;
            };
            let class = name(&t[i + 2..end]);
            let class = class
                .strip_suffix(".class")
                .or_else(|| class.strip_suffix("::class.java"));
            let Some(class) = class else { continue };
            let service = qualified(&file.context, class);
            let block = block_at(t, i);
            for config in configs.iter().filter(|c| c.file == fi && c.url.is_some()) {
                let same_chain = fluent_chain(t, config.token, i);
                let receiver = config.variable.as_ref().is_some_and(|v| {
                    config.token < i
                        && config.block == block
                        && i >= 2
                        && t[i - 2].text == *v
                        && !t[config.token + 1..i - 2]
                            .windows(2)
                            .any(|w| w[0].text == *v && w[1].text == "=")
                });
                if same_chain || receiver {
                    result
                        .entry(service.clone())
                        .or_default()
                        .insert(config.url.clone().unwrap());
                }
            }
        }
    }
    result
}
fn annotation_args<'a>(t: &'a [Token], key: &str) -> Option<&'a [Token]> {
    let start = t.iter().position(|x| x.text == key)?;
    if t.get(start + 1)?.text != "=" {
        return None;
    }
    let end = (start + 2..t.len())
        .find(|i| t[*i].text == ",")
        .unwrap_or(t.len());
    Some(&t[start + 2..end])
}
fn discover(
    file: &File,
    values: &mut impl constants::Values,
    binding: &BTreeMap<String, BTreeSet<String>>,
    annotations: &retrofit::Annotations,
) -> Result<Vec<Endpoint>> {
    let t = &file.tokens;
    let mut endpoints = vec![];
    endpoints.extend(retrofit::discover(file, values, binding, annotations)?);
    // Explicit HTTP/WebView construction sites supplement Retrofit, without listing every URL literal.
    for i in 0..t.len().saturating_sub(2) {
        if !matches!(t[i].text.as_str(), "url" | "URL" | "loadUrl") || t[i + 1].text != "(" {
            continue;
        }
        let Some(end) = matching(t, i + 1, "(", ")") else {
            continue;
        };
        let Some(url) = values
            .resolve(&t[i + 2..end], &file.context)?
            .filter(|s| valid_url(s).is_ok())
        else {
            values.unresolved();
            continue;
        };
        let ev = evidence(file, t[i].start, t[end].end);
        endpoints.push(Endpoint {
            id: identity(&format!(
                "url|{}|{}|{url}",
                file.context.path.display(),
                t[i].line
            )),
            method: "UNKNOWN".into(),
            validation: None,
            captured: None,
            path: url.clone(),
            base_urls: vec![],
            urls: vec![url],
            origin: Origin::Code,
            kind: "url-construction".into(),
            evidence: Some(ev),
            notes: "HTTP method is not inferred; inspect the request construction.".into(),
        });
    }
    Ok(endpoints)
}
fn load_file(root: &Path, path: &Path) -> Result<File> {
    let source = crate::source::read(root, path)?;
    let hash = source.source_hash();
    let code = source.code.join("\n");
    let tokens = lex(&code);
    let package = metadata(&tokens, "package")
        .first()
        .cloned()
        .unwrap_or_default();
    let imports = metadata(&tokens, "import");
    let class = tokens
        .windows(2)
        .enumerate()
        .find(|(i, t)| {
            matches!(t[0].text.as_str(), "class" | "interface" | "object")
                && (*i == 0 || tokens[*i - 1].text != ".")
                && t[1].value.is_none()
                && t[1]
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
        })
        .map(|(_, t)| t[1].text.clone())
        .unwrap_or_default();
    let owner = if package.is_empty() {
        class
    } else {
        format!("{package}.{class}")
    };
    Ok(File {
        context: FileContext {
            path: path.into(),
            owner,
            imports,
        },
        code,
        hash,
        tokens,
    })
}
fn read_snapshot(root: &Path, path: &Path, hash: &str) -> Result<File> {
    let file = load_file(root, path)?;
    ensure!(
        file.hash == hash,
        "Source changed during API discovery: {}. Rescan after edits/decompilation finish; previous inventory is unchanged",
        path.display()
    );
    Ok(file)
}
fn collect_literals(file: &File, literals: &mut BTreeMap<String, Endpoint>) -> Result<()> {
    for token in &file.tokens {
        if let Some(value) = &token.value {
            for uri in http_literals(value) {
                if !literals.contains_key(&uri) {
                    literals.insert(uri.clone(),Endpoint{id:identity(&format!("literal|{}|{}|{uri}",file.context.path.display(),token.line)),method:"UNKNOWN".into(),path:uri.clone(),base_urls:vec![],urls:vec![uri],origin:Origin::Code,validation:None,captured:None,kind:"url-literal".into(),evidence:Some(evidence(file,token.start,token.end)),notes:"HTTP URL found in a source string. Candidate only: the HTTP method and whether this URL is called are not inferred.".into()});
                }
                ensure!(
                    literals.len() <= 20000,
                    "More than 20000 API URL candidates; previous inventory is unchanged"
                );
            }
        }
    }
    Ok(())
}
/// Extract direct findings first, then enrich them with demand-driven, scoped definition lookups.
/// Progress counts source reads across passes; files_scanned counts unique indexed files.
pub fn scan(
    root: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, &Path),
) -> Result<Inventory> {
    use std::sync::Arc;
    check(cancel)?;
    let mut snapshots = BTreeMap::new();
    let mut configuration_files = BTreeSet::new();
    let mut annotation_files = BTreeSet::new();
    let mut endpoint_files = BTreeSet::new();
    let mut index = constants::Index::default();
    let mut annotations = retrofit::Annotations::default();
    let mut data = Inventory::default();
    let mut processed = 0;
    let mut endpoint_count = 0;
    let mut found: BTreeMap<PathBuf, Vec<Endpoint>> = BTreeMap::new();
    let mut literals = BTreeMap::new();
    walk::visit(root, cancel, |path| {
        check(cancel)?;
        progress(processed, &path);
        processed += 1;
        let file = match load_file(root, &path) {
            Ok(file) => file,
            Err(_) => {
                data.skipped_files += 1;
                return Ok(());
            }
        };
        // A literal @GET/@POST never waits for a constant index or configuration lookup.
        let entries = discover(
            &file,
            &mut constants::Literals,
            &BTreeMap::new(),
            &annotations,
        )?;
        endpoint_count += entries.len();
        ensure!(
            endpoint_count <= 20000,
            "More than 20000 API endpoints; previous inventory is unchanged"
        );
        if !entries.is_empty()
            || retrofit::needs_discovery(&file)
            || file
                .tokens
                .iter()
                .any(|t| matches!(t.text.as_str(), "url" | "URL" | "loadUrl"))
        {
            endpoint_files.insert(path.clone());
        }
        let configuration = file
            .tokens
            .windows(3)
            .any(|w| w[0].text == "." && w[1].text == "baseUrl" && w[2].text == "(");
        let dispatch = file.tokens.iter().any(|t| t.text == "instanceof")
            && file.tokens.iter().any(|t| {
                t.value.as_deref().is_some_and(|v| {
                    [
                        "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "QUERY",
                    ]
                    .contains(&v)
                })
            });
        if configuration || dispatch {
            configuration_files.insert(path.clone());
        }
        if !entries.is_empty() {
            found.insert(path.clone(), entries);
        }
        collect_literals(&file, &mut literals)?;
        index.add(&file);
        if file
            .tokens
            .windows(2)
            .any(|w| w[0].text == "@" && w[1].text == "interface")
        {
            annotation_files.insert(path.clone());
        }
        annotations.index_shape(&file);
        snapshots.insert(path, file.hash);
        Ok(())
    })?;
    check(cancel)?;
    let mut values = constants::Resolver::new(root, &index, &snapshots, cancel);
    let mut bases = vec![];
    let mut bound: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in &configuration_files {
        let hash = &snapshots[path];
        check(cancel)?;
        progress(processed, path);
        processed += 1;
        let file = Arc::new(read_snapshot(root, path, hash)?);
        values.observe(file.clone());
        annotations.index_dispatch(&file);
        let (file_bases, configs) = configs(std::slice::from_ref(file.as_ref()), &mut values)?;
        for (service, urls) in bindings(std::slice::from_ref(file.as_ref()), &configs) {
            bound.entry(service).or_default().extend(urls);
        }
        bases.extend(file_bases);
        ensure!(
            bases.len() <= 20000,
            "More than 20000 API configurations; previous inventory is unchanged"
        );
    }
    for path in &endpoint_files {
        let hash = &snapshots[path];
        check(cancel)?;
        progress(processed, path);
        processed += 1;
        let file = Arc::new(read_snapshot(root, path, hash)?);
        values.observe(file.clone());
        let entries = discover(&file, &mut values, &bound, &annotations)?;
        // Successful enrichment replaces that file's preliminary records, including unresolved results.
        let old = found.remove(path).map_or(0, |entries| entries.len());
        endpoint_count = endpoint_count - old + entries.len();
        ensure!(
            endpoint_count <= 20000,
            "More than 20000 API endpoints; previous inventory is unchanged"
        );
        if !entries.is_empty() {
            found.insert(path.clone(), entries);
        }
    }
    data.enrichment_incomplete = values.incomplete;
    let used: BTreeSet<_> = values
        .used_sources()
        .chain(configuration_files.iter())
        .chain(endpoint_files.iter())
        .chain(annotation_files.iter())
        .cloned()
        .collect();
    drop(values);
    // Cached definitions must not hide edits made after they were first read.
    for path in used {
        check(cancel)?;
        progress(processed, &path);
        processed += 1;
        let source = crate::source::read(root, &path)?;
        ensure!(
            source.source_hash() == snapshots[&path],
            "Source changed during API discovery: {}. Rescan after edits/decompilation finish; previous inventory is unchanged",
            path.display()
        );
    }
    data.endpoints = found.into_values().flatten().collect();
    let known: BTreeSet<_> = data
        .endpoints
        .iter()
        .flat_map(|e| e.urls.iter().cloned())
        .chain(bases.iter().filter_map(|b| b.url.clone()))
        .collect();
    data.endpoints.extend(
        literals
            .into_iter()
            .filter(|(url, _)| !known.contains(url))
            .map(|(_, entry)| entry),
    );
    ensure!(
        data.endpoints.len() <= 20000,
        "More than 20000 API findings; previous inventory is unchanged"
    );
    check(cancel)?;
    data.base_urls = bases;
    data.files_scanned = snapshots.len();
    data.scanned_at = Some(chrono::Utc::now().to_rfc3339());
    if data.files_scanned == 0 {
        data.warnings.push("No readable Java/Kotlin files were found under Decompiler/sources/. Run JADX first; skipped files are counted separately.".into());
    }
    if data.skipped_files > 0 {
        data.warnings.push(format!("{} source files could not be indexed (unreadable, binary, non-UTF-8 or over the 2 MiB per-file read limit).",data.skipped_files));
    }
    if data.enrichment_incomplete {
        data.warnings.push("Some API expressions could not be resolved. Direct endpoints and findings with unresolved expressions were retained; inspect their source evidence.".into());
    }
    if data.base_urls.iter().any(|b| b.url.is_none()) {
        data.warnings.push("Some baseUrl expressions require runtime resolution; their source locations are retained.".into());
    }
    if data.endpoints.iter().any(|e| e.urls.is_empty()) {
        data.warnings.push("Unresolved URLs have no proven service-to-base binding. Configuration candidates are shown separately; they are not confirmed targets.".into());
    }
    data.warnings.push("Offline discovery is heuristic: runtime/decrypted URLs, complex DI, unresolved obfuscated annotations and other network stacks can require manual or optional AI investigation.".into());
    Ok(data)
}

fn http_literals(text: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static PATTERN: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        regex::Regex::new(r#"(?i)https?://[^\s<>\"'`\\]+"#).expect("HTTP literal pattern")
    });
    if valid_url(text).is_ok() && !text.chars().any(char::is_whitespace) {
        return vec![text.into()];
    }
    pattern
        .find_iter(text)
        .map(|m| m.as_str().trim_end_matches([')', ']', ',', ';', '.']))
        .filter(|s| valid_url(s).is_ok())
        .map(str::to_owned)
        .collect()
}
