//! Annotation discovery survives missing imports, Kotlin aliases and renamed annotation classes.
use super::*;
const VERBS: &[&str] = &[
    "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "HTTP", "QUERY",
];
#[derive(Default)]
pub(super) struct Annotations {
    shapes: BTreeSet<String>,
    methods: BTreeMap<String, BTreeSet<String>>,
}
fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}
fn annotation_name(tokens: &[Token], start: usize) -> (String, usize) {
    let mut end = start;
    if tokens.get(end).is_none_or(|t| !identifier(&t.text)) {
        return (String::new(), end);
    }
    end += 1;
    while end + 1 < tokens.len() && tokens[end].text == "." && identifier(&tokens[end + 1].text) {
        end += 2
    }
    (name(&tokens[start..end]), end)
}
impl Annotations {
    pub(super) fn index_shape(&mut self, file: &File) {
        let t = &file.tokens;
        if !t
            .windows(2)
            .any(|w| w[0].text == "@" && w[1].text == "interface")
        {
            return;
        }
        // Single-string method annotations are the shape retained in a typical minified Retrofit APK.
        let target_method = t.iter().any(|t| t.text == "METHOD")
            && !t.iter().any(|t| {
                matches!(
                    t.text.as_str(),
                    "PARAMETER" | "FIELD" | "TYPE" | "CONSTRUCTOR"
                )
            });
        let runtime = t.iter().any(|t| t.text == "RUNTIME");
        let string_value = t.windows(4).any(|w| {
            w[0].text == "String" && identifier(&w[1].text) && w[2].text == "(" && w[3].text == ")"
        });
        if target_method && runtime && string_value {
            self.shapes.insert(file.context.owner.clone());
        }
    }
    pub(super) fn index_dispatch(&mut self, file: &File) {
        let t = &file.tokens;
        for i in 0..t.len() {
            if t[i].text != "instanceof" {
                continue;
            }
            let (kind, end) = annotation_name(t, i + 1);
            let kind = qualified(&file.context, &kind);
            if !self.shapes.contains(&kind) {
                continue;
            }
            // Recover the verb from the annotation dispatch branch, even when parseHttpMethodAndPath was renamed.
            let Some(open) = (end..t.len().min(end + 8)).find(|j| t[*j].text == "{") else {
                continue;
            };
            let Some(close) = matching(t, open, "{", "}") else {
                continue;
            };
            for j in open + 1..close.saturating_sub(1) {
                let Some(method) = t[j]
                    .value
                    .as_deref()
                    .filter(|v| VERBS.contains(v) && *v != "HTTP")
                else {
                    continue;
                };
                if j > 0
                    && t[j - 1].text == "("
                    && t[j + 1].text == ","
                    && t[j + 2..close]
                        .windows(2)
                        .any(|w| matches!(w[0].text.as_str(), "true" | "false") && w[1].text == ")")
                {
                    self.methods
                        .entry(kind.clone())
                        .or_default()
                        .insert(method.into());
                }
            }
        }
    }
}
/// Distinguish an unknown method annotation from class/field/parameter metadata.
fn method_annotation(tokens: &[Token], mut cursor: usize) -> bool {
    let limit = tokens.len().min(cursor + 128);
    while cursor < limit {
        let text = tokens[cursor].text.as_str();
        if text == "@" {
            let (_, end) = annotation_name(tokens, cursor + 1);
            cursor = end;
            if tokens.get(cursor).is_some_and(|t| t.text == "(") {
                let Some(end) = matching(tokens, cursor, "(", ")") else {
                    return false;
                };
                cursor = end + 1;
            }
            continue;
        }
        if matches!(
            text,
            "class" | "interface" | "object" | "=" | ";" | "{" | "}" | ")" | ","
        ) {
            return false;
        }
        if text == "(" {
            return cursor > 0 && identifier(&tokens[cursor - 1].text);
        }
        cursor += 1;
    }
    false
}
fn positional(args: &[Token]) -> &[Token] {
    if args.len() > 2 && identifier(&args[0].text) && args[1].text == "=" {
        &args[2..]
    } else {
        args
    }
}
fn route_like(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.chars().any(char::is_whitespace)
        && (path.starts_with('/') || path.contains('/') || path.starts_with("http"))
}
pub(super) fn discover(
    file: &File,
    values: &mut impl constants::Values,
    binding: &BTreeMap<String, BTreeSet<String>>,
    catalog: &Annotations,
) -> Result<Vec<Endpoint>> {
    let t = &file.tokens;
    let mut endpoints = vec![];
    for i in 0..t.len() {
        if t[i].text != "@" {
            continue;
        }
        let (annotation, mut cursor) = annotation_name(t, i + 1);
        if annotation.is_empty() {
            continue;
        }
        let resolved = qualified(&file.context, &annotation);
        let short = resolved.rsplit('.').next().unwrap_or("");
        let args = if t.get(cursor).is_some_and(|t| t.text == "(") {
            let Some(end) = matching(t, cursor, "(", ")") else {
                continue;
            };
            let args = &t[cursor + 1..end];
            cursor = end + 1;
            args
        } else {
            &[]
        };
        let imported_other = file.context.imports.iter().any(|import| {
            import.ends_with(&format!(".{annotation}"))
                && !import.starts_with("retrofit.")
                && !import.starts_with("retrofit2.")
                && !catalog.shapes.contains(import)
        });
        let known = VERBS.contains(&short)
            && !imported_other
            && (resolved.starts_with("retrofit2.http.")
                || resolved.starts_with("retrofit.http.")
                || !annotation.contains('.')
                    && !file.context.imports.iter().any(|import| {
                        import.split_once(" as ").is_some_and(|(target, alias)| {
                            alias == annotation && !target.starts_with("retrofit")
                        })
                    }));
        let method = catalog
            .methods
            .get(&resolved)
            .filter(|methods| methods.len() == 1)
            .and_then(|methods| methods.first())
            .cloned()
            .or_else(|| known.then(|| short.to_owned()));
        if method.is_none() {
            let metadata = [
                "kotlin.Metadata",
                "java.lang.",
                "org.jetbrains.annotations.",
                "androidx.annotation.",
                "android.annotation.",
                "javax.annotation.",
                "javax.inject.",
            ];
            if metadata
                .iter()
                .any(|prefix| resolved == *prefix || resolved.starts_with(prefix))
                || resolved.starts_with("retrofit2.http.")
                || resolved.starts_with("retrofit.http.")
                || !method_annotation(t, cursor)
            {
                continue;
            }
        }
        let expression = annotation_args(
            args,
            if method.as_deref() == Some("HTTP") {
                "path"
            } else {
                "value"
            },
        )
        .unwrap_or_else(|| positional(args));
        let resolved_path = if expression.is_empty() {
            None
        } else {
            values.resolve(expression, &file.context)?
        };
        let unresolved = !expression.is_empty() && resolved_path.is_none();
        let path = if expression.is_empty() {
            "<dynamic @Url>".into()
        } else {
            resolved_path.unwrap_or_else(|| format!("<unresolved: {}>", name(expression)))
        };
        let shape = catalog.shapes.contains(&resolved);
        let explicitly_conflicting_verb =
            imported_other && VERBS.contains(&annotation.rsplit('.').next().unwrap_or(""));
        let interface = t
            .iter()
            .enumerate()
            .any(|(i, token)| token.text == "interface" && (i == 0 || t[i - 1].text != "@"));
        let candidate = method.is_none()
            && !explicitly_conflicting_verb
            && (shape && !path.is_empty() && !path.starts_with('<')
                || route_like(&path)
                    && (interface
                        || file
                            .context
                            .imports
                            .iter()
                            .any(|s| s.starts_with("retrofit"))));
        if method.is_none() && !candidate {
            continue;
        }
        if unresolved {
            values.unresolved();
        }
        let kind = if candidate {
            "annotation-candidate"
        } else {
            "retrofit"
        };
        let method = match method.as_deref() {
            Some("HTTP") => {
                let method = if let Some(expression) = annotation_args(args, "method") {
                    values.resolve(expression, &file.context)?
                } else {
                    None
                };
                if method.is_none() {
                    values.unresolved();
                }
                method.unwrap_or("UNKNOWN".into())
            }
            Some(v) => v.into(),
            None => "UNKNOWN".into(),
        };
        let end = (cursor..t.len())
            .find(|j| matches!(t[*j].text.as_str(), ";" | "{") || t[*j].line > t[i].line + 14)
            .unwrap_or(t.len().saturating_sub(1));
        let last = t
            .get(end)
            .map(|t| t.end)
            .unwrap_or(file.code.len())
            .min(t[i].start + 32768);
        if !file.code.is_char_boundary(last) {
            continue;
        }
        let bases = binding
            .get(&file.context.owner)
            .map(|s| s.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let urls = resolve_urls(&path, &bases);
        endpoints.push(Endpoint{id:identity(&format!("retrofit|{}|{}|{}|{}",file.context.path.display(),t[i].line,method,path)),method,path,base_urls:bases,urls,origin:Origin::Code,validation:None,captured:None,kind:kind.into(),evidence:Some(evidence(file,t[i].start,last)),notes:if candidate {format!("Route-like argument on @{annotation}; the HTTP verb could not be recovered. Candidate only; inspect the annotation declaration and request builder.")}else if expression.is_empty(){"URL supplied at runtime with @Url; inspect callers.".into()}else{String::new()}});
    }
    Ok(endpoints)
}
/// Keep subsequent passes on possible service annotations, excluding common platform metadata.
pub(super) fn needs_discovery(file: &File) -> bool {
    file.tokens.iter().enumerate().any(|(i, t)| {
        if t.text != "@" {
            return false;
        }
        let (annotation, _) = annotation_name(&file.tokens, i + 1);
        if annotation == "interface" || annotation.is_empty() {
            return false;
        }
        let name = qualified(&file.context, &annotation);
        annotation != "Override"
            && ![
                "kotlin.Metadata",
                "java.lang.",
                "org.jetbrains.annotations.",
                "androidx.annotation.",
                "javax.annotation.",
            ]
            .iter()
            .any(|prefix| name == *prefix || name.starts_with(prefix))
    })
}
