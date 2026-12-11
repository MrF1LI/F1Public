use serde_json::{Value, json};
#[derive(Clone)]
#[cfg_attr(
    not(any(feature = "ai-model-api", feature = "ai-opencode", test)),
    allow(dead_code)
)]
pub(crate) struct Definition {
    pub name: &'static str,
    pub read_only: bool,
    /// May execute host/device code; both backends use the same approval policy.
    #[cfg_attr(not(any(feature = "ai-opencode", test)), allow(dead_code))]
    pub execution: bool,
    /// Whether the tool may replace or remove existing user data.
    #[cfg_attr(not(any(feature = "ai-opencode", test)), allow(dead_code))]
    pub destructive: bool,
    pub description: &'static str,
    pub parameters: Value,
}
pub(super) fn schema(properties: Value) -> Value {
    let required: Vec<_> = properties.as_object().unwrap().keys().cloned().collect();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
pub(super) fn package() -> Value {
    json!({"type":["string","null"],"description":"APK package from list_apks; null uses the selected APK"})
}
pub(crate) fn definitions() -> Vec<Definition> {
    vec![
        Definition {
            name: "go_to_definition",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Resolve a JADX declaration at 1-based Unicode line/column. Read source first; supply its source_hash. Returns a file/cursor for read_file; external SDK symbols may have no source.",
            parameters: schema(
                json!({"package":package(),"file":{"type":"string"},"line":{"type":"integer","minimum":1},"column":{"type":"integer","minimum":1},"source_hash":{"type":"string"}}),
            ),
        },
        Definition {
            name: "list_symbols",
            read_only: true,
            execution: false,
            destructive: false,
            description: "List JADX symbols with source_hash and 1-based Unicode coordinates for semantic renames. Read source separately. Paginate at most 200 occurrences.",
            parameters: schema(
                json!({"package":package(),"file":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":200}}),
            ),
        },
        Definition {
            name: "list_apks",
            read_only: true,
            execution: false,
            destructive: false,
            description: "List APK packages, names and sizes in this project.",
            parameters: schema(json!({})),
        },
        Definition {
            name: "get_static_info",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Read saved app/file metadata, components or permissions; name=null lists the section.",
            parameters: schema(
                json!({"package":package(),"section":{"type":"string","enum":["app","file","components","permissions"]},"name":{"type":["string","null"]}}),
            ),
        },
        Definition {
            name: "list_files",
            read_only: true,
            execution: false,
            destructive: false,
            description: "List decompiled paths using a literal substring filter. Paths are relative to Decompiler; paginate 1–200 files.",
            parameters: schema(
                json!({"package":package(),"filter":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":200}}),
            ),
        },
        Definition {
            name: "read_file",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Read source/resources with 1-based lines and source_hash; max 300 lines. Manifest: resources/AndroidManifest.xml.",
            parameters: schema(
                json!({"package":package(),"file":{"type":"string"},"start_line":{"type":"integer","minimum":1},"end_line":{"type":"integer","minimum":1}}),
            ),
        },
        Definition {
            name: "search_project",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Search project paths (filenames=true) or literal text. Use -annotations/-highlights [filter] for saved annotations. Returns decompiler_file and lines.",
            parameters: schema(
                json!({"package":package(),"query":{"type":"string"},"filenames":{"type":"boolean"}}),
            ),
        },
        Definition {
            name: "list_annotations",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Read saved annotation descriptions and exact source ranges for a file.",
            parameters: schema(json!({"package":package(),"file":{"type":"string"}})),
        },
        Definition {
            name: "read_dynamic",
            read_only: true,
            execution: false,
            destructive: false,
            description: "List tabs/scripts with nulls, or read JavaScript and source_hash using tab_id plus script name.",
            parameters: schema(
                json!({"package":package(),"tab_id":{"type":["integer","null"]},"script":{"type":["string","null"]}}),
            ),
        },
    ]
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
pub(crate) use runtime::execute;
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
pub(super) use runtime::{application, relative, scoped};
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
mod runtime {
    use super::*;
    use crate::ai::*;
    use crate::{api::Workspace, store::Project};
    use std::path::Path;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Static {
        package: Option<String>,
        section: String,
        name: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Files {
        package: Option<String>,
        filter: String,
        offset: usize,
        limit: usize,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Read {
        package: Option<String>,
        file: String,
        start_line: usize,
        end_line: usize,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Search {
        package: Option<String>,
        query: String,
        filenames: bool,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Annotations {
        package: Option<String>,
        file: String,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Dynamic {
        package: Option<String>,
        tab_id: Option<u64>,
        script: Option<String>,
    }
    fn args<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
        serde_json::from_value(value)
            .map_err(|_| anyhow::anyhow!("Tool arguments do not match its schema"))
    }
    pub(in crate::ai) fn scoped<'a>(
        bound: Option<&'a str>,
        requested: Option<&'a str>,
    ) -> Result<Option<&'a str>> {
        ensure!(
            bound.is_none() || requested.is_none() || bound == requested,
            "Requested APK is outside this task's scope"
        );
        Ok(bound.or(requested))
    }
    pub(in crate::ai) fn relative(file: &str) -> Result<&Path> {
        let path = Path::new(file);
        ensure!(
            !path.is_absolute()
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                && path.components().next().is_some_and(|p| matches!(
                    p.as_os_str().to_str(),
                    Some("sources" | "resources")
                )),
            "Read only relative paths under sources/ or resources/"
        );
        Ok(path)
    }
    pub(in crate::ai) fn application(
        ws: &Workspace,
        project: &Project,
        package: Option<&str>,
    ) -> Result<crate::api::Application> {
        let app = ws.application(project, package)?;
        let root = std::fs::canonicalize(&project.path)?;
        let base = std::fs::canonicalize(&app.base)?;
        ensure!(
            base.starts_with(root),
            "APK directory is outside this project"
        );
        for part in ["Decompiler", "Static", "Dynamic"] {
            let path = app.base.join(part);
            if path.exists() {
                ensure!(
                    std::fs::canonicalize(path)?.starts_with(&base),
                    "Analysis directory is outside this APK"
                );
            }
        }
        Ok(app)
    }
    pub(crate) fn execute(
        ws: &Workspace,
        project: &Project,
        bound: Option<&str>,
        name: &str,
        value: Value,
    ) -> Result<Value> {
        ws.check_cancel()?;
        match name {
            "go_to_definition" => {
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    package: Option<String>,
                    file: String,
                    line: usize,
                    column: usize,
                    source_hash: String,
                }
                let input: Input = args(value)?;
                let app = application(ws, project, scoped(bound, input.package.as_deref())?)?;
                let request = crate::definitions::Request {
                    file: relative(&input.file)?.into(),
                    line: input.line,
                    column: input.column,
                    source_hash: input.source_hash,
                };
                Ok(serde_json::to_value(ws.definition(&app, &request)?)?)
            }
            "list_symbols" => {
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    package: Option<String>,
                    file: String,
                    offset: usize,
                    limit: usize,
                }
                let input: Input = args(value)?;
                ensure!((1..=200).contains(&input.limit), "Limit must be 1–200");
                let app = application(ws, project, scoped(bound, input.package.as_deref())?)?;
                let symbols = ws.symbols(&app, relative(&input.file)?)?;
                Ok(
                    json!({"package":app.apk.package,"file":symbols.file,"source_hash":symbols.source_hash,"jadx_version":symbols.jadx_version,"total":symbols.symbols.len(),"symbols":symbols.symbols.into_iter().skip(input.offset).take(input.limit).collect::<Vec<_>>()}),
                )
            }
            "list_apks" => {
                let _: Empty = args(value)?;
                Ok(json!(
                    project
                        .apks
                        .iter()
                        .filter(|a| bound.is_none_or(|p| a.package == p))
                        .map(|a| json!({"package":a.package,"name":a.name,"size":a.size}))
                        .collect::<Vec<_>>()
                ))
            }
            "get_static_info" => {
                let a: Static = args(value)?;
                let app = application(ws, project, scoped(bound, a.package.as_deref())?)?;
                let info = ws.info_readonly(&app)?;
                if matches!(a.section.as_str(), "components" | "permissions") {
                    ensure!(
                        info.manifest_error.is_none(),
                        "Decoded manifest is unavailable or invalid; decompile this APK before inspecting its components"
                    );
                }
                Ok(match a.section.as_str() {
                    "app" => json!(info.app),
                    "file" => json!(info.file),
                    "components" => json!(
                        info.components
                            .into_iter()
                            .filter(|c| a.name.as_ref().is_none_or(|n| c.name == *n))
                            .collect::<Vec<_>>()
                    ),
                    "permissions" => json!(
                        info.permissions
                            .into_iter()
                            .filter(|p| a.name.as_ref().is_none_or(|n| p.permission == *n))
                            .collect::<Vec<_>>()
                    ),
                    _ => bail!("Unknown static information section"),
                })
            }
            "list_files" => {
                let a: Files = args(value)?;
                ensure!(
                    (1..=200).contains(&a.limit) && a.filter.len() <= 256,
                    "Invalid list filter/limit"
                );
                let app = application(ws, project, scoped(bound, a.package.as_deref())?)?;
                let filter = a.filter.to_lowercase();
                let files: Vec<_> = ws
                    .files(&app)?
                    .into_iter()
                    .filter(|f| {
                        !f.directory
                            && relative(&f.path.to_string_lossy()).is_ok()
                            && f.path.to_string_lossy().to_lowercase().contains(&filter)
                    })
                    .collect();
                let total = files.len();
                Ok(
                    json!({"total":total,"offset":a.offset,"files":files.into_iter().skip(a.offset).take(a.limit).collect::<Vec<_>>() }),
                )
            }
            "read_file" => {
                let a: Read = args(value)?;
                ensure!(
                    a.start_line > 0
                        && a.end_line >= a.start_line
                        && a.end_line - a.start_line < 300,
                    "Read 1–300 lines using 1-based ranges"
                );
                let app = application(ws, project, scoped(bound, a.package.as_deref())?)?;
                let source = ws.source(&app, relative(&a.file)?)?;
                ensure!(
                    a.start_line <= source.code.len(),
                    "Start line is beyond the end of this file"
                );
                let end = a.end_line.min(source.code.len());
                Ok(
                    json!({"package":app.apk.package,"file":a.file,"total_lines":source.code.len(),"source_hash":source.source_hash(),"lines":source.code[a.start_line-1..end].iter().enumerate().map(|(i,text)|json!({"line":a.start_line+i,"text":text})).collect::<Vec<_>>() }),
                )
            }
            "search_project" => {
                let a: Search = args(value)?;
                ensure!(
                    !a.query.is_empty() && a.query.len() <= 512,
                    "Search query must contain 1–512 bytes"
                );
                let scope = scoped(bound, a.package.as_deref())?;
                for apk in project
                    .apks
                    .iter()
                    .filter(|apk| scope.is_none_or(|p| apk.package == p))
                {
                    application(ws, project, Some(&apk.package))?;
                }
                let mut result =
                    serde_json::to_value(ws.search(project, scope, &a.query, a.filenames)?)?;
                if let Some(results) = result["results"].as_array_mut() {
                    for r in results {
                        if let Some(path) = r["file"].as_str().map(str::to_owned) {
                            let relative = Path::new(&path)
                                .strip_prefix(&project.path)
                                .unwrap_or(Path::new(&path))
                                .to_string_lossy()
                                .to_string();
                            for apk in &project.apks {
                                let root = project
                                    .path
                                    .join("Android")
                                    .join(&apk.package)
                                    .join("Decompiler");
                                if let Ok(file) = Path::new(&path).strip_prefix(&root) {
                                    let file = file.to_string_lossy().to_string();
                                    r["package"] = json!(apk.package);
                                    r["decompiler_file"] = json!(file);
                                    break;
                                }
                            }
                            r["file"] = json!(relative);
                        }
                    }
                }
                Ok(result)
            }
            "list_annotations" => {
                let a: Annotations = args(value)?;
                let app = application(ws, project, scoped(bound, a.package.as_deref())?)?;
                Ok(json!(ws.annotations(&app, relative(&a.file)?)?))
            }
            "read_dynamic" => {
                let a: Dynamic = args(value)?;
                let app = application(ws, project, scoped(bound, a.package.as_deref())?)?;
                let (config, _) = ws.dynamic(&app)?;
                if let Some(name) = a.script {
                    let tab = config
                        .tabs
                        .iter()
                        .find(|t| Some(t.id) == a.tab_id)
                        .context("Choose an existing tab_id")?;
                    let script = tab
                        .scripts
                        .iter()
                        .find(|s| s.name == name)
                        .context("Script was not found")?;
                    Ok(
                        json!({"tab_id":tab.id,"script":script.name,"source":script.source,"source_hash":crate::dynamic::script_hash(&script.source)}),
                    )
                } else {
                    Ok(json!(config.tabs.iter().map(|t|json!({"id":t.id,"name":t.name,"target":t.target,"scripts":t.scripts.iter().map(|s|&s.name).collect::<Vec<_>>() })).collect::<Vec<_>>()))
                }
            }
            _ => bail!("Unknown project tool"),
        }
    }
}
