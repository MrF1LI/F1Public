//! One task-scoped tool gateway shared by every AI backend.
//! Reads record source evidence; annotations require that evidence and use the public workspace API.
use super::{
    Access, Profile, Request,
    registry::{self, Entry, Route},
    session::{Event, Events},
    skills, tools,
};
use crate::{
    annotations::{self, Position},
    api::{VerifiedAnnotation, Workspace},
    store::Project,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

struct Evidence {
    hash: String,
    ranges: Vec<(usize, usize)>,
}
pub(crate) struct Session {
    pub(super) workspace: Workspace,
    pub(super) project: Project,
    pub(super) package: Option<String>,
    pub(super) device: Option<String>,
    enabled: bool,
    pub(super) scan_task: bool,
    pub(super) scan_id: String,
    pub(super) scan: Mutex<super::vulnerability_tools::ScanState>,
    registry: Vec<Entry>,
    pub(super) skills: skills::Resolved,
    pub(super) writable: bool,
    pub(super) execution: super::ExecutionMode,
    observed: Mutex<HashMap<(String, PathBuf), Evidence>>,
    pub(super) poc_access: Mutex<super::poc_tools::PocAccess>,
    pub(super) events: Events,
    budget: Mutex<super::budget::Budget>,
    diagnostics: Mutex<super::TaskDiagnostics>,
    annotation_writes: Mutex<()>,
    next_record: AtomicU32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Annotate {
    package: Option<String>,
    file: String,
    source_hash: String,
    quote: String,
    category: annotations::Category,
    description: String,
}
impl Session {
    #[cfg(test)]
    pub fn new(
        workspace: &Workspace,
        request: &Request,
        profile: &Profile,
        events: &Events,
    ) -> Self {
        Self::prepare(workspace, request, profile, events).expect("Prepare fixture AI skills")
    }
    pub fn prepare(
        workspace: &Workspace,
        request: &Request,
        profile: &Profile,
        events: &Events,
    ) -> Result<Self> {
        let skills = if !request.tools
            && request.task == skills::TaskKind::Chat
            && request.skills.is_empty()
        {
            skills::Resolved::default()
        } else {
            super::skill_catalog(&workspace.ai_settings())?
                .resolve(request.task, &request.skills)?
        };
        let writable = request.tools && profile.access != Access::ReadOnly;
        let scan_task = request.task == skills::TaskKind::ScanVulnerabilities;
        ensure!(
            !scan_task || (writable && request.package.is_some()),
            "Vulnerability scans require a selected APK, enabled tools and a writable AI profile"
        );
        let registry = registry::catalog()
            .into_iter()
            .filter(|entry| {
                request.tools
                    && skills.tools.contains(entry.definition.name)
                    && (entry.definition.read_only || writable)
            })
            .collect();
        let reserve_annotations = (scan_task || request.task == skills::TaskKind::Analyze)
            && writable
            && skills.tools.contains("annotate_code");
        let session = Self {
            workspace: workspace
                .clone()
                .with_cancel(Arc::new(AtomicBool::new(false))),
            project: request.project.clone(),
            package: request.package.clone(),
            device: request.device.clone(),
            enabled: request.tools,
            scan_task,
            scan_id: format!("{}", chrono::Utc::now().timestamp_micros()),
            scan: Mutex::new(Default::default()),
            registry,
            skills,
            writable,
            execution: request.execution.unwrap_or(profile.execution),
            observed: Mutex::new(HashMap::new()),
            poc_access: Mutex::new(super::poc_tools::PocAccess::new(request.task)),
            events: events.clone(),
            budget: Mutex::new(super::budget::Budget::new(
                profile.max_tool_calls,
                reserve_annotations,
            )),
            diagnostics: Mutex::new(Default::default()),
            annotation_writes: Mutex::new(()),
            next_record: AtomicU32::new(0),
        };
        // A selected decompiler excerpt is also valid evidence. Unsaved Frida buffers are not.
        if let Some(selection) = &request.selection {
            let seed = || -> Result<()> {
                let package = tools::scoped(session.package.as_deref(), Some(&selection.package))?;
                let app = tools::application(&session.workspace, &session.project, package)?;
                let path =
                    tools::relative(selection.file.to_str().context("Invalid source path")?)?;
                let source = session.workspace.source(&app, path)?;
                ensure!(
                    source.source_hash() == selection.source_hash
                        && annotations::quote(&source.code, selection.start, selection.end)
                            .as_deref()
                            == Some(selection.code.as_str()),
                    "Selection no longer matches this file"
                );
                let last = last_line(selection.end);
                session.record(
                    app.apk.package,
                    source.path,
                    selection.source_hash.clone(),
                    selection.start.line + 1,
                    last,
                )
            };
            let _ = seed();
        }
        Ok(session)
    }
    pub(super) fn observed_file_count(&self) -> usize {
        self.observed.lock().map(|o| o.len()).unwrap_or(0)
    }
    pub fn close(&self) {
        self.workspace.cancel.store(true, Ordering::Relaxed);
    }
    #[cfg(any(feature = "ai-model-api", test))]
    pub fn definitions(&self) -> Vec<tools::Definition> {
        self.registry
            .iter()
            .map(|entry| entry.definition.clone())
            .collect()
    }
    pub fn permits(&self, name: &str) -> bool {
        self.registry
            .iter()
            .any(|entry| entry.definition.name == name)
    }
    #[cfg(feature = "ai-opencode")]
    pub fn mcp_definitions(&self) -> Vec<Value> {
        self.registry.iter().map(Entry::mcp).collect()
    }
    pub fn check_budget(&self) -> Result<()> {
        self.budget
            .lock()
            .map_err(|_| anyhow::anyhow!("AI budget lock failed"))?
            .check()
    }
    #[cfg(feature = "ai-opencode")]
    pub fn record_adapter_failure(&self, name: &str, message: &str) {
        if let Ok(mut diagnostics) = self.diagnostics.lock() {
            if diagnostics.tool_calls.len() < 1100 {
                diagnostics.tool_calls.push(super::ToolRecord {
                    sequence: self.next_record.fetch_add(1, Ordering::Relaxed) + 1,
                    name: name.into(),
                    file: None,
                    status: "error".into(),
                    error: Some(super::progress::clean(message, 512)),
                });
            } else {
                diagnostics.omitted_tool_records += 1;
            }
        }
    }
    pub fn budget_snapshot(&self) -> super::BudgetSnapshot {
        self.budget.lock().map(|b| b.snapshot()).unwrap_or_default()
    }
    pub fn diagnostics(&self) -> super::TaskDiagnostics {
        let mut result = self
            .diagnostics
            .lock()
            .map(|d| d.clone())
            .unwrap_or_default();
        result.budget = self.budget_snapshot();
        result.tool_calls.sort_by_key(|r| r.sequence);
        result
    }
    pub async fn invoke(self: &Arc<Self>, name: &str, arguments: Value) -> Result<Value> {
        let sequence = self.next_record.fetch_add(1, Ordering::Relaxed) + 1;
        let file = arguments
            .get("file")
            .and_then(Value::as_str)
            .map(|f| super::progress::clean(f, 240));
        let result = self.invoke_inner(name, arguments).await;
        {
            let mut diagnostics = self
                .diagnostics
                .lock()
                .map_err(|_| anyhow::anyhow!("AI diagnostics lock failed"))?;
            if name == "annotate_code" {
                diagnostics.annotation_attempts += 1;
                match &result {
                    Ok(value) if value["created"] == true => diagnostics.annotations_created += 1,
                    Ok(_) => diagnostics.annotations_existing += 1,
                    Err(_) => diagnostics.annotation_failures += 1,
                }
            }
            if diagnostics.tool_calls.len() < 1100 {
                diagnostics.tool_calls.push(super::ToolRecord {
                    sequence,
                    name: super::progress::clean(name, 80),
                    file,
                    status: if result.is_ok() { "complete" } else { "error" }.into(),
                    error: result
                        .as_ref()
                        .err()
                        .map(|e| super::progress::clean(&e.to_string(), 512)),
                });
            } else {
                diagnostics.omitted_tool_records += 1;
            }
        }
        result.map(|mut value| {
            if let Some(object) = value.as_object_mut() {
                let budget = self.budget_snapshot();
                object.insert("_f1_budget".into(), json!({"remaining_calls":budget.remaining,
                    "investigation_remaining":budget.investigation_limit.saturating_sub(budget.investigation_used),
                    "annotation_reserve":budget.annotation_reserve}));
            }
            value
        })
    }
    async fn invoke_inner(self: &Arc<Self>, name: &str, arguments: Value) -> Result<Value> {
        self.check()?;
        ensure!(
            !name.is_empty()
                && name.len() <= 80
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "Invalid AI tool name"
        );
        let route = self
            .registry
            .iter()
            .find(|entry| entry.definition.name == name)
            .map(|entry| entry.route);
        let finalization = self.permits(name)
            && matches!(
                name,
                "annotate_code"
                    | "list_annotations"
                    | "save_vulnerability"
                    | "record_scan_coverage"
            );
        let call = self
            .budget
            .lock()
            .map_err(|_| anyhow::anyhow!("AI budget lock failed"))?
            .admit(finalization)?;
        let progress = super::ProgressTask {
            id: format!("f1:{call}"),
            title: super::progress::describe(name, &arguments),
            status: super::TaskStatus::InProgress,
        };
        self.events
            .send(Event::Progress {
                task: progress.clone(),
            })
            .await?;
        self.events
            .send(Event::Tool {
                name: name.into(),
                status: "running".into(),
            })
            .await?;
        let Some(route) = route else {
            self.progress_finished(progress, false).await?;
            self.events
                .send(Event::Tool {
                    name: name.into(),
                    status: "error".into(),
                })
                .await?;
            anyhow::bail!("Unknown or disabled F1 tool (skill selection or read-only access)");
        };
        if matches!(route, Route::Plan | Route::Dynamic | Route::Poc) {
            let result = match route {
                Route::Plan => self.update_plan(arguments).await,
                Route::Dynamic => self.invoke_dynamic(name, arguments).await,
                Route::Poc => self.invoke_poc(name, arguments).await,
                _ => unreachable!(),
            };
            self.progress_finished(progress, result.is_ok()).await?;
            self.events
                .send(Event::Tool {
                    name: name.into(),
                    status: if result.is_ok() { "complete" } else { "error" }.into(),
                })
                .await?;
            return result;
        }
        let session = self.clone();
        let name_owned = name.to_owned();
        let result =
            tokio::task::spawn_blocking(move || session.execute(route, &name_owned, arguments))
                .await
                .context("AI project tool worker stopped")?;
        // Report a committed mutation even if cancellation arrived just after the atomic save.
        if let Ok((_, Some(change))) = &result {
            let event = match change {
                Mutation::Annotation(package, file, id) => Event::AnnotationSaved {
                    package: package.clone(),
                    file: file.clone(),
                    id: *id,
                },
                Mutation::Rename(package, change) => Event::SourceRenamed {
                    package: package.clone(),
                    change: (**change).clone(),
                },
            };
            if self.events.control.check().is_ok() {
                self.events.send(event).await?;
            } else {
                let _ = self.events.tx.try_send(event);
            }
        }
        self.progress_finished(progress, result.is_ok()).await?;
        self.events
            .send(Event::Tool {
                name: name.into(),
                status: if result.is_ok() { "complete" } else { "error" }.into(),
            })
            .await?;
        result.map(|(value, _)| value)
    }
    async fn progress_finished(&self, mut task: super::ProgressTask, success: bool) -> Result<()> {
        task.status = if success {
            super::TaskStatus::Completed
        } else {
            super::TaskStatus::Failed
        };
        self.events.send(Event::Progress { task }).await
    }
    async fn update_plan(&self, arguments: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Plan {
            steps: Vec<super::TaskStep>,
        }
        let mut plan: Plan = serde_json::from_value(arguments)?;
        super::progress::validate(&mut plan.steps)?;
        self.events.send(Event::Plan { steps: plan.steps }).await?;
        Ok(json!({"updated":true}))
    }
    pub(super) fn check(&self) -> Result<()> {
        self.events.control.check()?;
        self.workspace.check_cancel()?;
        ensure!(self.enabled, "Project tools are disabled for this task");
        Ok(())
    }
    fn record(
        &self,
        package: String,
        file: PathBuf,
        hash: String,
        first: usize,
        last: usize,
    ) -> Result<()> {
        let mut observed = self
            .observed
            .lock()
            .map_err(|_| anyhow::anyhow!("Source evidence lock failed"))?;
        let evidence = observed.entry((package, file)).or_insert_with(|| Evidence {
            hash: hash.clone(),
            ranges: Vec::new(),
        });
        if evidence.hash != hash {
            evidence.hash = hash;
            evidence.ranges.clear();
        }
        evidence.ranges.push((first, last));
        evidence.ranges.sort_unstable();
        Ok(())
    }
    fn execute(&self, route: Route, name: &str, arguments: Value) -> Result<ToolOutput> {
        self.check()?;
        match route {
            Route::Vulnerabilities => {
                return self.vulnerability_tool(name, arguments).map(|v| (v, None));
            }
            Route::Endpoints => {
                return self
                    .endpoint_tool(name, arguments)
                    .map(|value| (value, None));
            }
            Route::Annotation => return self.annotate(arguments),
            Route::Rename => return self.rename(arguments),
            Route::Workspace => (),
            _ => anyhow::bail!("Invalid project tool route"),
        }
        let value = tools::execute(
            &self.workspace,
            &self.project,
            self.package.as_deref(),
            name,
            arguments,
        )?;
        if name == "read_file" {
            let package = value["package"]
                .as_str()
                .context("Read result has no APK")?;
            let app = tools::application(&self.workspace, &self.project, Some(package))?;
            let file = tools::relative(value["file"].as_str().context("Read result has no file")?)?;
            let canonical = crate::source::path(&app.decompiler(), file)?;
            let lines = value["lines"]
                .as_array()
                .context("Read result has no lines")?;
            let first = lines
                .first()
                .and_then(|l| l["line"].as_u64())
                .context("Read result is empty")? as usize;
            let last = lines.last().and_then(|l| l["line"].as_u64()).unwrap() as usize;
            self.record(
                package.into(),
                canonical,
                value["source_hash"].as_str().unwrap().into(),
                first,
                last,
            )?;
        }
        Ok((value, None))
    }
    pub(super) fn require_observed_source(
        &self,
        package: &str,
        source: &crate::source::File,
        hash: &str,
        first: usize,
        last: usize,
    ) -> Result<()> {
        ensure!(
            source.source_hash() == hash,
            "Source changed; read the current source again"
        );
        let observed = self
            .observed
            .lock()
            .map_err(|_| anyhow::anyhow!("Source evidence lock failed"))?;
        let evidence = observed
            .get(&(package.into(), source.path.clone()))
            .context("Read this source file before saving findings")?;
        ensure!(
            evidence.hash == hash,
            "Read the current source version before saving findings"
        );
        let mut next = first;
        for &(first, end) in &evidence.ranges {
            if first <= next && end >= next {
                next = end + 1;
            }
        }
        ensure!(
            next > last,
            "Read the entire code excerpt before saving findings"
        );
        Ok(())
    }
    fn annotate(&self, value: Value) -> Result<ToolOutput> {
        // Keep parallel model saves from loading the same stale annotation snapshot.
        let _guard = self
            .annotation_writes
            .lock()
            .map_err(|_| anyhow::anyhow!("Annotation write lock failed"))?;
        ensure!(
            self.writable,
            "This AI profile is read-only; annotation creation is disabled"
        );
        let input: Annotate = serde_json::from_value(value)
            .map_err(|_| anyhow::anyhow!("Annotation arguments do not match its schema"))?;
        let package = tools::scoped(self.package.as_deref(), input.package.as_deref())?;
        let app = tools::application(&self.workspace, &self.project, package)?;
        let file = tools::relative(&input.file)?;
        let source = self.workspace.source(&app, file)?;
        ensure!(
            source.source_hash() == input.source_hash,
            "Source changed; read it again before annotating"
        );
        let (start, end) = annotations::locate(&source.code, &input.quote)?;
        self.require_observed_source(
            &app.apk.package,
            &source,
            &input.source_hash,
            start.line + 1,
            last_line(end),
        )?;
        self.check()?;
        let saved = self.workspace.annotate_verified(
            &app,
            file,
            VerifiedAnnotation {
                source_hash: input.source_hash,
                quote: input.quote,
                category: input.category,
                description: input.description,
            },
            annotations::Origin::Ai,
        )?;
        let change = saved.created.then(|| {
            Mutation::Annotation(
                app.apk.package.clone(),
                PathBuf::from(&input.file),
                saved.annotation.id,
            )
        });
        Ok((
            json!({"package":app.apk.package,"file":input.file,"created":saved.created,"annotation":saved.annotation}),
            change,
        ))
    }
    fn rename(&self, value: Value) -> Result<ToolOutput> {
        ensure!(
            self.writable,
            "This AI profile is read-only; symbol renaming is disabled"
        );
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            package: Option<String>,
            file: String,
            line: usize,
            column: usize,
            source_hash: String,
            new_name: String,
        }
        let input: Input = serde_json::from_value(value)?;
        let package = tools::scoped(self.package.as_deref(), input.package.as_deref())?;
        let app = tools::application(&self.workspace, &self.project, package)?;
        let file = tools::relative(&input.file)?;
        let source = self.workspace.source(&app, file)?;
        {
            let observed = self
                .observed
                .lock()
                .map_err(|_| anyhow::anyhow!("Source evidence lock failed"))?;
            let evidence = observed
                .get(&(app.apk.package.clone(), source.path.clone()))
                .context("Read this source file before renaming a symbol")?;
            ensure!(
                evidence.hash == input.source_hash
                    && evidence
                        .ranges
                        .iter()
                        .any(|&(first, last)| first <= input.line && last >= input.line),
                "Read the current symbol's source line before renaming"
            );
        }
        let change = self.workspace.rename_symbol(
            &app,
            &crate::renames::RenameRequest {
                file: file.into(),
                line: input.line,
                column: input.column,
                source_hash: input.source_hash,
                new_name: input.new_name,
            },
        )?;
        self.observed
            .lock()
            .map_err(|_| anyhow::anyhow!("Source evidence lock failed"))?
            .retain(|(p, _), _| p != &app.apk.package);
        Ok((
            json!({"package":app.apk.package,"change":change}),
            Some(Mutation::Rename(app.apk.package, Box::new(change))),
        ))
    }
}
enum Mutation {
    Annotation(String, PathBuf, u64),
    Rename(String, Box<crate::renames::Change>),
}
type ToolOutput = (Value, Option<Mutation>);
fn last_line(end: Position) -> usize {
    if end.column == 0 {
        end.line
    } else {
        end.line + 1
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
