//! Provider-independent PoC tools. Saving never executes code; execution requires approval.
use super::tools::{self, Definition};
use serde_json::{Value, json};

fn cell_schema() -> Value {
    tools::schema(
        json!({"title":{"type":"string"},"kind":{"type":"string","enum":["markdown","snippet","python","frida","adb","bash","http"]},"source":{"type":"string"},"language":{"type":"string"},"timeout_seconds":{"type":"integer","minimum":1,"maximum":3600},"spawn":{"type":"boolean"},"wait_seconds":{"type":"integer","minimum":0,"maximum":60}}),
    )
}
pub(super) fn definitions() -> Vec<Definition> {
    let mut list = vec![
        Definition {
            name: "list_pocs",
            read_only: true,
            execution: false,
            destructive: false,
            description: "List scoped notebook IDs, names, packages and revisions. Inspect matching candidates before creating.",
            parameters: tools::schema(json!({})),
        },
        Definition {
            name: "read_poc",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Read revision, cells/hashes and recent output previews; required before edits/runs. Paginate 1–20 cells.",
            parameters: tools::schema(
                json!({"notebook_id":{"type":"integer","minimum":1},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":20}}),
            ),
        },
        Definition {
            name: "read_poc_output",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Page saved run output, including long messages. offset/next_offset index 1000-character chunks; read 1–10. Never executes.",
            parameters: tools::schema(
                json!({"notebook_id":{"type":"integer","minimum":1},"run_id":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":10}}),
            ),
        },
    ];
    list.extend([
        Definition{name:"select_poc",read_only:false,execution:false,destructive:false,description:"Select the active notebook; never run it.",parameters:tools::schema(json!({"notebook_id":{"type":"integer","minimum":1}}))},
        Definition{name:"remove_poc",read_only:false,execution:false,destructive:true,description:"Remove a notebook only on explicit user request, using its current revision. Work/output files remain.",parameters:tools::schema(json!({"notebook_id":{"type":"integer","minimum":1},"revision":{"type":"string"}}))},
        Definition{name:"create_poc",read_only:false,execution:false,destructive:false,description:"Create after list_pocs/read_poc; resume matching notebooks. package=null uses bound APK. Never executes.",parameters:tools::schema(json!({"name":{"type":"string"},"package":tools::package()}))},
        Definition{name:"put_poc_cell",read_only:false,execution:false,destructive:true,description:"Save after read_poc with current revision. null cell_id adds after after_cell_id (null=end); replacement uses after=null. Source<=32KiB. HTTP: METHOD absolute-URL HTTP/1.1, headers, blank line, body. Never executes. Host env: F1_APK,F1_DECOMPILER,F1_PACKAGE,F1_PROJECT_DIR,F1_POC_DIR.",parameters:tools::schema(json!({"notebook_id":{"type":"integer","minimum":1},"revision":{"type":"string"},"cell_id":{"type":["integer","null"],"minimum":1},"after_cell_id":{"type":["integer","null"],"minimum":1},"cell":cell_schema()}))},
        Definition{name:"edit_poc",read_only:false,execution:false,destructive:true,description:"Rename/retarget/reorder/remove with current revision. Move index is zero-based; removal requires user request.",parameters:tools::schema(json!({"notebook_id":{"type":"integer","minimum":1},"revision":{"type":"string"},"edit":{"anyOf":[tools::schema(json!({"operation":{"enum":["rename"],"type":"string"},"name":{"type":"string"}})),tools::schema(json!({"operation":{"enum":["set_package"],"type":"string"},"package":tools::package()})),tools::schema(json!({"operation":{"enum":["move_cell"],"type":"string"},"id":{"type":"integer","minimum":1},"index":{"type":"integer","minimum":0}})),tools::schema(json!({"operation":{"enum":["remove_cell"],"type":"string"},"id":{"type":"integer","minimum":1}}))]}}))},
        Definition{name:"export_poc",read_only:false,execution:false,destructive:false,description:"Export code/evidence and saved output to PoC/Exports/poc-ID.md. Never executes.",parameters:tools::schema(json!({"notebook_id":{"type":"integer","minimum":1}}))},
        Definition{name:"run_poc_cell",read_only:false,execution:true,destructive:true,description:"Run one saved cell using cell_hash from read_poc and F1 Ask/Auto consent. Inspect/page read_poc_output. Respect declines; cancellation stops owned work.",parameters:tools::schema(json!({"notebook_id":{"type":"integer","minimum":1},"cell_id":{"type":"integer","minimum":1},"cell_hash":{"type":"string"}}))},
    ]);
    list
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
use std::collections::HashSet;
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
#[derive(Default)]
pub(super) struct PocAccess {
    listed: bool,
    read: HashSet<u64>,
    execution_only: bool,
    repair_required: HashSet<u64>,
    repair_allowed: HashSet<u64>,
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
impl PocAccess {
    pub(super) fn new(task: super::skills::TaskKind) -> Self {
        Self {
            execution_only: task == super::skills::TaskKind::RunPoc,
            ..Default::default()
        }
    }
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
mod runtime {
    use super::*;
    use crate::ai::{Response, session::Event, tool_session::Session};
    use crate::poc::{self, CellInput, Edit};
    use anyhow::{Context, Result, ensure};
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::sync::Arc;
    /// Compact write acknowledgments leave room for source investigation and further steps.
    fn saved_result(snapshot: poc::Snapshot) -> Value {
        let book = snapshot.notebook;
        let executable = book
            .cells
            .iter()
            .filter(|c| c.input.kind.executable())
            .count();
        let has_frida = book.cells.iter().any(|c| c.input.kind == poc::Kind::Frida);
        let has_adb = book.cells.iter().any(|c| c.input.kind == poc::Kind::Adb);
        let cells: Vec<_> = book
            .cells
            .iter()
            .take(20)
            .map(|c| json!({"id":c.id,"title":c.input.title,"kind":c.input.kind}))
            .collect();
        json!({"revision":snapshot.revision,"notebook":{"id":book.id,"name":book.name,"package":book.package,"cells":cells,"total_cells":book.cells.len(),"last_created_cell_id":book.next_cell_id.saturating_sub(1)},
        "authoring":{"executable_cells":executable,"has_frida":has_frida,"has_adb":has_adb,
        "next":if executable==0 {"No executable cells yet. For a runtime PoC, add concrete supported frida/adb/python/bash/http reproduction and verification steps. Investigate or ask_user for missing inputs; if this is static-only, explain that limitation. Saving source does not execute it."} else {"Check prerequisites, trigger, ordering and observable verification. Reuse existing step IDs when continuing. Read the relevant notebook pages before finishing; saved code has not been executed."}}})
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Book {
        notebook_id: u64,
    }
    impl Session {
        fn require_poc_repair(&self, id: u64) -> Result<()> {
            let access = self
                .poc_access
                .lock()
                .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?;
            ensure!(
                !(access.execution_only || access.repair_required.contains(&id))
                    || access.repair_allowed.contains(&id),
                "PoC repair requires explicit user approval after a failed step"
            );
            Ok(())
        }
        async fn offer_poc_repair(
            &self,
            book: &poc::Snapshot,
            cell: &poc::Cell,
            failure: &str,
        ) -> Result<bool> {
            self.check()?;
            {
                let mut access = self
                    .poc_access
                    .lock()
                    .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?;
                access.repair_required.insert(book.notebook.id);
                access.repair_allowed.remove(&book.notebook.id);
            }
            let response = self.approve(
                format!("PoC step failed. Allow AI to modify {}?", book.notebook.name),
                format!("Notebook: {} (#{}), package: {}\nFailed cell: {} · {}\nFailure: {failure}\n\nYes allows AI to update/add cells in THIS notebook during this task, using current revisions. No stops repair. Saving changes does not execute them; every rerun still needs separate execution approval.\n\nFailed cell source:\n{}",book.notebook.name,book.notebook.id,book.notebook.package.as_deref().unwrap_or("Project"),cell.id,cell.input.title,cell.input.source)
            ).await?;
            let approved = matches!(response, Response::Approve);
            if approved {
                self.poc_access
                    .lock()
                    .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?
                    .repair_allowed
                    .insert(book.notebook.id);
            }
            Ok(approved)
        }
        fn require_poc_listing(&self) -> Result<()> {
            let mut access = self
                .poc_access
                .lock()
                .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?;
            ensure!(
                std::mem::take(&mut access.listed),
                "Call list_pocs before creating a notebook, then read relevant candidates and continue the matching partial PoC. Create only if no notebook matches or the user requests a separate scenario"
            );
            Ok(())
        }
        fn note_poc_read(&self, id: u64) -> Result<()> {
            self.poc_access
                .lock()
                .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?
                .read
                .insert(id);
            Ok(())
        }
        fn require_poc_read(&self, id: u64) -> Result<()> {
            ensure!(
                self.poc_access
                    .lock()
                    .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?
                    .read
                    .contains(&id),
                "Read this existing notebook with read_poc before editing it; preserve unrelated cells and continue its existing steps"
            );
            Ok(())
        }
        fn check_poc_scope(&self, id: u64) -> Result<poc::Snapshot> {
            let book = self.workspace.poc(&self.project, id)?;
            if let Some(package) = &book.notebook.package {
                tools::scoped(self.package.as_deref(), Some(package))?;
            }
            Ok(book)
        }
        fn poc_command(&self, name: &str, args: Value) -> Result<(Value, Option<u64>)> {
            let session = self;
            session.check()?;
            match name {
                "list_pocs" => {
                    ensure!(
                        args.as_object().is_some_and(|a| a.is_empty()),
                        "list_pocs accepts no arguments"
                    );
                    let mut catalog = session.workspace.pocs(&session.project)?;
                    catalog.notebooks.retain(|b| {
                        b.package
                            .as_ref()
                            .is_none_or(|p| session.package.as_ref().is_none_or(|bound| bound == p))
                    });
                    if catalog
                        .active
                        .is_some_and(|id| !catalog.notebooks.iter().any(|b| b.id == id))
                    {
                        catalog.active = None;
                    }
                    self.poc_access
                        .lock()
                        .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?
                        .listed = true;
                    Ok((json!(catalog), None))
                }
                "read_poc_output" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        notebook_id: u64,
                        run_id: String,
                        offset: usize,
                        limit: usize,
                    }
                    let input: Input = serde_json::from_value(args)?;
                    session.check_poc_scope(input.notebook_id)?;
                    let page = session.workspace.poc_output(
                        &session.project,
                        input.notebook_id,
                        &input.run_id,
                        input.offset,
                        input.limit,
                    )?;
                    Ok((serde_json::to_value(page)?, None))
                }
                "read_poc" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        notebook_id: u64,
                        offset: usize,
                        limit: usize,
                    }
                    let input: Input = serde_json::from_value(args)?;
                    ensure!((1..=20).contains(&input.limit), "Read 1–20 cells at a time");
                    let mut book = session.check_poc_scope(input.notebook_id)?;
                    session.note_poc_read(input.notebook_id)?;
                    let total = book.notebook.cells.len();
                    book.notebook.cells = book
                        .notebook
                        .cells
                        .into_iter()
                        .skip(input.offset)
                        .take(input.limit)
                        .collect();
                    let hashes = book
                        .notebook
                        .cells
                        .iter()
                        .map(|c| json!({"id":c.id,"cell_hash":poc::cell_hash(c)}))
                        .collect::<Vec<_>>();
                    let mut runs = session
                        .workspace
                        .poc_runs(&session.project, input.notebook_id)?
                        .into_iter()
                        .rev()
                        .take(5)
                        .collect::<Vec<_>>();
                    let runs = runs.iter_mut().map(|run| { let page = poc::OutputPage::from_run(run, 0, 2); json!({"id":run.id,"cell_id":run.cell_id,"cell_hash":run.cell_hash,"status":run.status,"package":run.package,"finished_at":run.finished_at,"output_preview":page.events,"next_output_offset":page.next_offset,"truncated":run.truncated}) }).collect::<Vec<_>>();
                    Ok((
                        json!({"notebook":book.notebook,"revision":book.revision,"total_cells":total,"offset":input.offset,"cell_hashes":hashes,"recent_runs":runs}),
                        None,
                    ))
                }
                _ => {
                    ensure!(session.writable, "This AI profile is read-only");
                    match name {
                        "select_poc" => {
                            let input: Book = serde_json::from_value(args)?;
                            session.check_poc_scope(input.notebook_id)?;
                            session
                                .workspace
                                .select_poc(&session.project, input.notebook_id)?;
                            Ok((
                                json!({"selected":input.notebook_id}),
                                Some(input.notebook_id),
                            ))
                        }
                        "remove_poc" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct Input {
                                notebook_id: u64,
                                revision: String,
                            }
                            let input: Input = serde_json::from_value(args)?;
                            session.check_poc_scope(input.notebook_id)?;
                            session.require_poc_read(input.notebook_id)?;
                            session.workspace.remove_poc(
                                &session.project,
                                input.notebook_id,
                                &input.revision,
                            )?;
                            Ok((
                                json!({"removed":input.notebook_id}),
                                Some(input.notebook_id),
                            ))
                        }
                        "create_poc" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct Input {
                                name: String,
                                package: Option<String>,
                            }
                            let input: Input = serde_json::from_value(args)?;
                            self.require_poc_listing()?;
                            let package = tools::scoped(
                                session.package.as_deref(),
                                input.package.as_deref(),
                            )?
                            .map(str::to_owned);
                            let saved = session.workspace.create_poc(
                                &session.project,
                                &input.name,
                                package,
                            )?;
                            let id = saved.notebook.id;
                            session.note_poc_read(id)?;
                            Ok((saved_result(saved), Some(id)))
                        }
                        "put_poc_cell" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct Input {
                                notebook_id: u64,
                                revision: String,
                                cell_id: Option<u64>,
                                after_cell_id: Option<u64>,
                                cell: CellInput,
                            }
                            let input: Input = serde_json::from_value(args)?;
                            session.check_poc_scope(input.notebook_id)?;
                            session.require_poc_read(input.notebook_id)?;
                            session.require_poc_repair(input.notebook_id)?;
                            ensure!(
                                input.cell.source.len() <= 32768,
                                "AI cells are limited to 32 KiB"
                            );
                            let saved = session.workspace.edit_poc(
                                &session.project,
                                input.notebook_id,
                                &input.revision,
                                Edit::PutCell {
                                    id: input.cell_id,
                                    after: input.after_cell_id,
                                    cell: input.cell,
                                },
                            )?;
                            Ok((saved_result(saved), Some(input.notebook_id)))
                        }
                        "edit_poc" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct Input {
                                notebook_id: u64,
                                revision: String,
                                edit: Edit,
                            }
                            let mut input: Input = serde_json::from_value(args)?;
                            session.check_poc_scope(input.notebook_id)?;
                            session.require_poc_read(input.notebook_id)?;
                            session.require_poc_repair(input.notebook_id)?;
                            ensure!(
                                !matches!(input.edit, Edit::PutCell { .. }),
                                "Use put_poc_cell to save code"
                            );
                            if let Edit::SetPackage { package } = &mut input.edit {
                                *package =
                                    tools::scoped(session.package.as_deref(), package.as_deref())?
                                        .map(str::to_owned);
                            }
                            let saved = session.workspace.edit_poc(
                                &session.project,
                                input.notebook_id,
                                &input.revision,
                                input.edit,
                            )?;
                            Ok((saved_result(saved), Some(input.notebook_id)))
                        }
                        "export_poc" => {
                            let input: Book = serde_json::from_value(args)?;
                            session.check_poc_scope(input.notebook_id)?;
                            let path = session
                                .workspace
                                .export_poc(&session.project, input.notebook_id)?;
                            Ok((json!({"path":path}), None))
                        }
                        _ => anyhow::bail!("Unknown PoC tool"),
                    }
                }
            }
        }
        pub(in crate::ai) async fn invoke_poc(
            self: &Arc<Self>,
            name: &str,
            args: Value,
        ) -> Result<Value> {
            self.check()?;
            if name == "run_poc_cell" {
                ensure!(self.writable, "This AI profile is read-only");
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    notebook_id: u64,
                    cell_id: u64,
                    cell_hash: String,
                }
                let input: Input = serde_json::from_value(args)?;
                let book = self.check_poc_scope(input.notebook_id)?;
                self.require_poc_read(input.notebook_id)?;
                let failed_cell = book
                    .notebook
                    .cells
                    .iter()
                    .find(|c| c.id == input.cell_id)
                    .context("PoC cell not found")?
                    .clone();
                ensure!(
                    poc::cell_hash(&failed_cell) == input.cell_hash,
                    "PoC cell changed; read it again before running"
                );
                ensure!(
                    failed_cell.input.kind.executable(),
                    "Markdown and snippet cells are evidence, not executable steps"
                );
                self.poc_access
                    .lock()
                    .map_err(|_| anyhow::anyhow!("PoC access lock failed"))?
                    .repair_allowed
                    .remove(&input.notebook_id);
                let session = self.clone();
                let plan = tokio::task::spawn_blocking(move || {
                    session.workspace.prepare_poc_run(
                        &session.project,
                        input.notebook_id,
                        input.cell_id,
                        &input.cell_hash,
                        session.device.as_deref(),
                    )
                })
                .await?;
                let plan = match plan {
                    Ok(plan) => plan,
                    Err(error) => {
                        self.check()?;
                        let error = format!("{error:#}");
                        let repair_allowed =
                            self.offer_poc_repair(&book, &failed_cell, &error).await?;
                        return Ok(
                            json!({"executed":false,"error":error,"repair_allowed":repair_allowed,"notebook_id":book.notebook.id,"instruction":if repair_allowed {"Read the notebook and relevant source, repair this notebook with put_poc_cell, then use run_poc_cell and the configured execution policy for reruns."} else {"Stop. User declined repairs; report the failure without modifying or retrying."}}),
                        );
                    }
                };
                let reply = self
                    .approve(
                        format!(
                            "Run PoC {} · {} ({})?",
                            plan.notebook_name,
                            plan.cell.input.title,
                            plan.cell.input.kind.label()
                        ),
                        plan.description(),
                    )
                    .await?;
                if !matches!(reply, Response::Approve) {
                    return Ok(
                        json!({"executed":false,"declined":true,"instruction":"Do not retry this cell without a new user request."}),
                    );
                }
                self.check()?;
                let session = self.clone();
                let id = plan.notebook_id;
                let cell = plan.cell.id;
                let record = tokio::task::spawn_blocking(move || {
                    session.workspace.execute_poc(plan, |event| {
                        let _ = session.events.tx.try_send(Event::PocOutput {
                            notebook_id: id,
                            cell_id: cell,
                            event,
                        });
                    })
                })
                .await??;
                self.events
                    .send(Event::PocChanged { notebook_id: id })
                    .await?;
                let output = poc::OutputPage::from_run(&record, 0, 4);
                let repair_allowed = if matches!(
                    record.status,
                    poc::RunStatus::Failed | poc::RunStatus::TimedOut
                ) {
                    let output = record
                        .output
                        .iter()
                        .map(|e| e.message.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.offer_poc_repair(
                        &book,
                        &failed_cell,
                        &format!(
                            "{:?}, exit code {:?}\n{}",
                            record.status,
                            record.exit_code,
                            output.chars().take(4096).collect::<String>()
                        ),
                    )
                    .await?
                } else {
                    false
                };
                return Ok(
                    json!({"executed":true,"repair_allowed":repair_allowed,"instruction":if repair_allowed {"Repair consent granted for this notebook only. Read its latest revision and source; use put_poc_cell to save fixes. Reruns use run_poc_cell and the configured execution policy."} else if record.status != poc::RunStatus::Succeeded {"Stop on this failure/cancellation; do not modify or retry."} else {"Inspect output, then continue the next saved step."},"result":{"id":record.id,"notebook_id":record.notebook_id,"cell_id":record.cell_id,"cell_hash":record.cell_hash,"status":record.status,"exit_code":record.exit_code,"package":record.package,"serial":record.serial,"output":output.events,"next_output_offset":output.next_offset,"output_total":output.total,"truncated":record.truncated}}),
                );
            }
            let session = self.clone();
            let name = name.to_owned();
            let (value, changed) =
                tokio::task::spawn_blocking(move || session.poc_command(&name, args)).await??;
            if let Some(id) = changed {
                self.events
                    .send(Event::PocChanged { notebook_id: id })
                    .await?;
            }
            Ok(value)
        }
    }
}
