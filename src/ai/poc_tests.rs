use super::{annotation_tests::Fixture, *};
use serde_json::json;
use std::fs;
#[tokio::test(flavor = "current_thread")]
async fn poc_tools_save_without_execution_and_require_snapshot_approval() {
    let mut f = Fixture::new();
    f.request.prompt = "Create a PoC notebook".into();
    let session = f.session();
    session.invoke("list_pocs", json!({})).await.unwrap();
    let created = session
        .invoke(
            "create_poc",
            json!({"name":"CTF reproduction","package":null}),
        )
        .await
        .unwrap();
    let id = created["notebook"]["id"].as_u64().unwrap();
    let cell = crate::poc::CellInput::new(
        "Proof marker",
        crate::poc::Kind::Bash,
        "printf approved > proof.txt",
    );
    let saved=session.invoke("put_poc_cell",json!({"notebook_id":id,"revision":created["revision"],"cell_id":null,"after_cell_id":null,"cell":cell})).await.unwrap();
    let marker = f
        .request
        .project
        .path
        .join(format!("PoC/work/{id}/proof.txt"));
    assert!(!marker.exists());
    let read = session
        .invoke("read_poc", json!({"notebook_id":id,"offset":0,"limit":20}))
        .await
        .unwrap();
    let args =
        json!({"notebook_id":id,"cell_id":1,"cell_hash":read["cell_hashes"][0]["cell_hash"]});
    assert!(session.invoke("put_poc_cell",json!({"notebook_id":id,"revision":created["revision"],"cell_id":1,"after_cell_id":null,"cell":cell})).await.is_err());
    for approve in [false, true] {
        let events = f.events.clone();
        let run = session.invoke("run_poc_cell", args.clone());
        let answer = async {
            loop {
                if let Event::Question { question } = f.received.recv().await.unwrap() {
                    assert_eq!(question.kind, QuestionKind::Approval);
                    assert!(question.details.contains("printf approved > proof.txt"));
                    assert!(question.details.contains("PoC/work"));
                    assert!(
                        events
                            .interactions
                            .respond(
                                question.id,
                                Response::Answer {
                                    value: "yes".into()
                                }
                            )
                            .is_err()
                    );
                    if approve {
                        // Editing after preparation cannot substitute unreviewed code in the approved run.
                        let input = crate::poc::CellInput::new(
                            "Changed step",
                            crate::poc::Kind::Bash,
                            "printf unapproved > proof.txt",
                        );
                        f.ws.edit_poc(
                            &f.request.project,
                            id,
                            saved["revision"].as_str().unwrap(),
                            crate::poc::Edit::PutCell {
                                id: Some(1),
                                cell: input,
                                after: None,
                            },
                        )
                        .unwrap();
                    }
                    events
                        .interactions
                        .respond(
                            question.id,
                            if approve {
                                Response::Approve
                            } else {
                                Response::Decline
                            },
                        )
                        .unwrap();
                    break;
                }
            }
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(run, answer)
        })
        .await
        .unwrap();
        let result = result.unwrap();
        if approve {
            assert_eq!(result["executed"], true);
            assert_eq!(fs::read_to_string(&marker).unwrap(), "approved");
        } else {
            assert_eq!(result["declined"], true);
            assert!(!marker.exists());
        }
    }
    let runs = f.ws.poc_runs(&f.request.project, id).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        runs[0].cell_snapshot.input.source,
        "printf approved > proof.txt"
    );
}
#[tokio::test(flavor = "current_thread")]
async fn readonly_profiles_cannot_mutate_pocs_and_other_apks_are_rejected() {
    let mut f = Fixture::new();
    f.request.prompt = "Create a PoC notebook".into();
    let book =
        f.ws.create_poc(&f.request.project, "Read only", f.request.package.clone())
            .unwrap();
    f.profile.access = Access::ReadOnly;
    let session = f.session();
    assert!(
        session
            .definitions()
            .iter()
            .all(|d| !matches!(d.name, "create_poc" | "run_poc_cell" | "put_poc_cell"))
    );
    assert!(
        session
            .invoke("create_poc", json!({"name":"Forbidden","package":null}))
            .await
            .is_err()
    );
    assert!(
        session
            .invoke(
                "run_poc_cell",
                json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":"x"})
            )
            .await
            .is_err()
    );
    assert!(session.invoke("list_pocs", json!({})).await.is_ok());
    let mut f = Fixture::new();
    f.request.prompt = "Create a PoC notebook".into();
    f.profile.access = Access::TrustedProject;
    let session = f.session();
    assert!(
        session
            .invoke(
                "create_poc",
                json!({"name":"Other app","package":"com.other"})
            )
            .await
            .is_err()
    );
}

#[test]
#[cfg(feature = "ai-model-api")]
fn default_model_context_fits_notebook_tools_without_displacing_the_request() {
    let mut f = Fixture::new();
    let app =
        f.ws.application(&f.request.project, f.request.package.as_deref())
            .unwrap();
    let context =
        f.ws.ai_poc_context(
            &app,
            std::path::Path::new("sources/MainActivity.java"),
            crate::api::AiPocScope::File,
            None,
            "",
        )
        .unwrap();
    f.request.task = context.task;
    f.request.prompt = context.prompt;
    f.request.selection = context.selection;
    for task_kind in [
        skills::TaskKind::Chat,
        skills::TaskKind::WritePoc,
        skills::TaskKind::RunPoc,
        skills::TaskKind::Analyze,
        skills::TaskKind::ScanVulnerabilities,
    ] {
        f.request.task = task_kind;
        let session = f.session();
        let mut client = super::provider::Client::new(&f.profile, None).unwrap();
        let task = super::backend::Task {
            workspace: &f.ws,
            request: &f.request,
            profile: &f.profile,
            events: &f.events,
            tools: &session,
        };
        client.begin(
            &task.instructions(),
            &f.request.conversation,
            &task.user().unwrap(),
        );
        let size = client.size(&session.definitions()).unwrap();
        let budget = (f.profile.context_tokens - f.profile.output_tokens) as usize;
        assert!(
            size + 8192 < budget,
            "{task_kind:?} catalog/context uses {size} bytes of {budget}; keep 8 KiB for investigation results"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn notebooks_must_be_listed_before_creation_and_read_before_resuming() {
    let mut f = Fixture::new();
    f.request.prompt = "Continue the PoC".into();
    let session = f.session();
    let error = session
        .invoke(
            "create_poc",
            json!({"name":"Should not exist","package":null}),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("list_pocs"));
    assert!(f.ws.pocs(&f.request.project).unwrap().notebooks.is_empty());
    let mut book =
        f.ws.create_poc(
            &f.request.project,
            "Existing issue",
            f.request.package.clone(),
        )
        .unwrap();
    for input in [
        crate::poc::CellInput::new(
            "Existing evidence",
            crate::poc::Kind::Snippet,
            "void existing() {}",
        ),
        crate::poc::CellInput::new("User notes", crate::poc::Kind::Markdown, "Keep these notes"),
    ] {
        book =
            f.ws.append_poc_cell(&f.request.project, book.notebook.id, &book.revision, input)
                .unwrap();
    }
    let id = book.notebook.id;
    let input = crate::poc::CellInput::new(
        "Runtime verification",
        crate::poc::Kind::Frida,
        "Java.perform(function () { console.log('verification'); });",
    );
    let args = json!({"notebook_id":id,"revision":book.revision,"cell_id":null,"after_cell_id":null,"cell":input});
    assert!(
        session
            .invoke("put_poc_cell", args.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("read_poc")
    );
    let listed = session.invoke("list_pocs", json!({})).await.unwrap();
    assert_eq!(listed["notebooks"][0]["id"], id);
    session
        .invoke("read_poc", json!({"notebook_id":id,"offset":0,"limit":20}))
        .await
        .unwrap();
    let added = session.invoke("put_poc_cell", args).await.unwrap();
    assert_eq!(added["authoring"]["executable_cells"], 1);
    assert_eq!(added["authoring"]["has_frida"], true);
    let session = f.session(); // A later request resumes from persisted data, not task memory.
    session.invoke("list_pocs", json!({})).await.unwrap();
    let read = session
        .invoke("read_poc", json!({"notebook_id":id,"offset":0,"limit":20}))
        .await
        .unwrap();
    let result=session.invoke("put_poc_cell",json!({"notebook_id":id,"revision":read["revision"],"cell_id":3,"after_cell_id":null,"cell":crate::poc::CellInput::new("Runtime verification",crate::poc::Kind::Frida,"Java.perform(function () { console.log('continued'); });")})).await.unwrap();
    assert_eq!(result["notebook"]["cells"].as_array().unwrap().len(), 3);
    let saved = f.ws.poc(&f.request.project, id).unwrap();
    assert_eq!(saved.notebook.cells[0].input.source, "void existing() {}");
    assert_eq!(saved.notebook.cells[1].input.source, "Keep these notes");
    assert!(saved.notebook.cells[2].input.source.contains("continued"));
    assert_eq!(f.ws.pocs(&f.request.project).unwrap().notebooks.len(), 1);
    assert!(f.ws.poc_runs(&f.request.project, id).unwrap().is_empty());
    crate::poc::create(
        &f.request.project.path,
        "Other APK",
        Some("com.other".into()),
    )
    .unwrap();
    let listed = session.invoke("list_pocs", json!({})).await.unwrap();
    assert!(listed["active"].is_null());
    assert_eq!(listed["notebooks"].as_array().unwrap().len(), 1);
}
#[tokio::test(flavor = "current_thread")]
async fn evidence_only_saves_report_missing_actions_without_running_anything() {
    let mut f = Fixture::new();
    f.request.prompt = "Write a PoC".into();
    let session = f.session();
    session.invoke("list_pocs", json!({})).await.unwrap();
    let book = session
        .invoke(
            "create_poc",
            json!({"name":"Incomplete issue","package":null}),
        )
        .await
        .unwrap();
    let result=session.invoke("put_poc_cell",json!({"notebook_id":book["notebook"]["id"],"revision":book["revision"],"cell_id":null,"after_cell_id":null,"cell":crate::poc::CellInput::new("Evidence",crate::poc::Kind::Snippet,"class Evidence {}" )})).await.unwrap();
    assert_eq!(result["authoring"]["executable_cells"], 0);
    assert!(
        result["authoring"]["next"]
            .as_str()
            .unwrap()
            .contains("No executable cells yet")
    );
    assert!(serde_json::to_string(&result).unwrap().len() < 2048);
    let error = session
        .invoke(
            "create_poc",
            json!({"name":"Duplicate attempt","package":null}),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("list_pocs"));
    assert_eq!(f.ws.pocs(&f.request.project).unwrap().notebooks.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn execution_skill_runs_saved_steps_and_pages_output_after_approval() {
    let mut f = Fixture::new();
    let project = f.request.project.clone();
    let mut book =
        f.ws.create_poc(&project, "PoC4", f.request.package.clone())
            .unwrap();
    for (kind, title, code) in [
        (crate::poc::Kind::Markdown, "Evidence", "# Evidence only"),
        (
            crate::poc::Kind::Bash,
            "Prepare token",
            "printf 'HTB{fixture}' > token.txt; printf prepared",
        ),
        (
            crate::poc::Kind::Bash,
            "Read token",
            "printf '%6000s' x; cat token.txt",
        ),
    ] {
        book =
            f.ws.append_poc_cell(
                &project,
                book.notebook.id,
                &book.revision,
                crate::poc::CellInput::new(title, kind, code),
            )
            .unwrap();
    }
    let context =
        f.ws.ai_poc_run_context(
            &project,
            f.request.package.as_deref(),
            Some("PoC4"),
            "Find the flag",
        )
        .unwrap();
    assert_eq!(context.task, skills::TaskKind::RunPoc);
    assert!(context.prompt.contains("Find the flag"));
    f.request.task = context.task;
    f.request.prompt = context.prompt;
    let session = f.session();
    assert!(
        !session
            .definitions()
            .iter()
            .any(|t| matches!(t.name, "create_poc" | "rename_symbol"))
    );
    session.invoke("list_pocs", json!({})).await.unwrap();
    let read = session
        .invoke(
            "read_poc",
            json!({"notebook_id":book.notebook.id,"offset":0,"limit":20}),
        )
        .await
        .unwrap();
    let evidence = json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":read["cell_hashes"][0]["cell_hash"]});
    assert!(
        session
            .invoke("run_poc_cell", evidence)
            .await
            .unwrap_err()
            .to_string()
            .contains("evidence")
    );
    let mut run_id = String::new();
    for index in [1, 2] {
        let args = json!({"notebook_id":book.notebook.id,"cell_id":index+1,"cell_hash":read["cell_hashes"][index]["cell_hash"]});
        let run = session.invoke("run_poc_cell", args);
        tokio::pin!(run);
        let result = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                tokio::select! {
                    result = &mut run => break result,
                    event = f.received.recv() => {
                        if let Some(Event::Question { question }) = event {
                            assert_eq!(question.kind, QuestionKind::Approval);
                            f.events.interactions.respond(question.id, Response::Approve).unwrap();
                        }
                    }
                }
            }
        })
        .await
        .unwrap();
        let result = result.unwrap();
        assert_eq!(result["result"]["status"], "succeeded");
        run_id = result["result"]["id"].as_str().unwrap().into();
        if index == 1 {
            assert!(result.to_string().contains("prepared"));
        } else {
            assert!(result["result"]["next_output_offset"].is_number());
        }
    }
    let mut offset = 0;
    let mut output = String::new();
    loop {
        let page = session
            .invoke(
                "read_poc_output",
                json!({"notebook_id":book.notebook.id,"run_id":run_id,"offset":offset,"limit":2}),
            )
            .await
            .unwrap();
        for event in page["events"].as_array().unwrap() {
            if event["kind"] == "stdout" {
                output.push_str(event["message"].as_str().unwrap());
            }
        }
        if let Some(next) = page["next_offset"].as_u64() {
            offset = next as usize;
        } else {
            break;
        }
    }
    assert!(output.ends_with("HTB{fixture}"));
    assert!(offset > 0);
    assert_eq!(
        f.ws.poc(&project, book.notebook.id).unwrap().revision,
        book.revision,
        "Execution must not edit cells"
    );
    assert_eq!(
        f.ws.poc_runs(&project, book.notebook.id).unwrap().len(),
        2,
        "Evidence must not produce a run"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn failed_poc_repairs_require_notebook_scoped_consent_and_fresh_rerun_approval() {
    for allow_repair in [false, true] {
        let mut f = Fixture::new();
        f.request.task = skills::TaskKind::RunPoc;
        let project = f.request.project.clone();
        let mut book =
            f.ws.create_poc(&project, "Broken PoC", f.request.package.clone())
                .unwrap();
        book =
            f.ws.append_poc_cell(
                &project,
                book.notebook.id,
                &book.revision,
                crate::poc::CellInput::new(
                    "Broken step",
                    crate::poc::Kind::Bash,
                    "printf setup-failed; exit 7",
                ),
            )
            .unwrap();
        let mut other =
            f.ws.create_poc(&project, "Other PoC", f.request.package.clone())
                .unwrap();
        other =
            f.ws.append_poc_cell(
                &project,
                other.notebook.id,
                &other.revision,
                crate::poc::CellInput::new("Unrelated", crate::poc::Kind::Bash, "printf unchanged"),
            )
            .unwrap();
        let session = f.session();
        for id in [book.notebook.id, other.notebook.id] {
            session
                .invoke("read_poc", json!({"notebook_id":id,"offset":0,"limit":20}))
                .await
                .unwrap();
        }
        let write = |b: &crate::poc::Snapshot| json!({"notebook_id":b.notebook.id,"revision":b.revision,"cell_id":1,"after_cell_id":null,"cell":crate::poc::CellInput::new("Repaired step",crate::poc::Kind::Bash,"printf repaired")});
        assert!(
            session
                .invoke("put_poc_cell", write(&book))
                .await
                .unwrap_err()
                .to_string()
                .contains("repair requires explicit")
        );
        let args = json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":crate::poc::cell_hash(&book.notebook.cells[0])});
        let run = session.invoke("run_poc_cell", args);
        tokio::pin!(run);
        let mut questions = 0;
        let result=tokio::time::timeout(std::time::Duration::from_secs(10),async {
            loop {
                tokio::select! {
                    result=&mut run=>break result.unwrap(),
                    event=f.received.recv()=>if let Some(Event::Question {question})=event {
                        questions+=1;
                        assert_eq!(question.kind,QuestionKind::Approval);
                        if questions==2 {
                            assert!(question.prompt.contains("Allow AI to modify"));
                            assert!(question.details.contains("setup-failed"));
                            assert!(question.details.contains("separate execution approval"));
                            assert_eq!(f.ws.poc(&project,book.notebook.id).unwrap().revision,book.revision);
                        }
                        f.events.interactions.respond(question.id,if questions==1 || allow_repair {Response::Approve} else {Response::Decline}).unwrap();
                    }
                }
            }
        }).await.unwrap();
        assert_eq!(questions, 2);
        assert_eq!(result["repair_allowed"], allow_repair);
        assert_eq!(result["result"]["status"], "failed");
        assert!(
            session.invoke("put_poc_cell", write(&other)).await.is_err(),
            "Repair permission must not affect another notebook"
        );
        let saved = session.invoke("put_poc_cell", write(&book)).await;
        if !allow_repair {
            assert!(saved.is_err());
            assert_eq!(
                f.ws.poc(&project, book.notebook.id).unwrap().revision,
                book.revision
            );
            continue;
        }
        assert!(saved.is_ok());
        assert_eq!(
            f.ws.poc_runs(&project, book.notebook.id).unwrap().len(),
            1,
            "Saving a repair must not rerun it"
        );
        let repaired = f.ws.poc(&project, book.notebook.id).unwrap();
        let retry=session.invoke("run_poc_cell",json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":crate::poc::cell_hash(&repaired.notebook.cells[0])}));
        tokio::pin!(retry);
        let mut approvals = 0;
        let result = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                tokio::select! {
                    result=&mut retry=>break result.unwrap(),
                    event=f.received.recv()=>if let Some(Event::Question {question})=event {
                        approvals+=1;assert!(question.details.contains("printf repaired"));
                        f.events.interactions.respond(question.id,Response::Approve).unwrap();
                    }
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(approvals, 1);
        assert_eq!(result["result"]["status"], "succeeded");
        assert!(result.to_string().contains("repaired"));
        assert_eq!(
            f.ws.poc(&project, other.notebook.id).unwrap().revision,
            other.revision
        );
        let mut readonly = f.profile.clone();
        readonly.access = Access::ReadOnly;
        let guarded = std::sync::Arc::new(tool_session::Session::new(
            &f.ws, &f.request, &readonly, &f.events,
        ));
        assert!(
            !guarded
                .definitions()
                .iter()
                .any(|d| matches!(d.name, "put_poc_cell" | "run_poc_cell"))
        );
    }
}

#[cfg(feature = "api-http")]
#[tokio::test(flavor = "current_thread")]
async fn http_cells_use_exact_request_consent_and_auto_is_explicit() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::Arc,
        sync::atomic::{AtomicUsize, Ordering},
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done = stop.clone();
    let worker = std::thread::spawn(move || {
        while !done.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                        .unwrap();
                    let mut request = [0; 4096];
                    let n = stream.read(&mut request).unwrap();
                    assert!(
                        String::from_utf8_lossy(&request[..n]).starts_with("GET /probe HTTP/1.1")
                    );
                    calls.fetch_add(1, Ordering::Relaxed);
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\nfixture-response").unwrap();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    for (mode, approve, expected) in [
        (ExecutionMode::Ask, false, 0),
        (ExecutionMode::Ask, true, 1),
        (ExecutionMode::Auto, true, 2),
    ] {
        let mut f = Fixture::new();
        f.request.task = skills::TaskKind::WritePoc;
        f.request.execution = Some(mode);
        let book =
            f.ws.create_poc(
                &f.request.project,
                "HTTP validation",
                f.request.package.clone(),
            )
            .unwrap();
        let cell = crate::poc::CellInput::new(
            "Probe",
            crate::poc::Kind::Http,
            format!("GET http://{address}/probe HTTP/1.1\nX-F1-Test: literal\n\n"),
        );
        let book =
            f.ws.append_poc_cell(&f.request.project, book.notebook.id, &book.revision, cell)
                .unwrap();
        let session = f.session();
        session
            .invoke(
                "read_poc",
                json!({"notebook_id":book.notebook.id,"offset":0,"limit":20}),
            )
            .await
            .unwrap();
        let args = json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":crate::poc::cell_hash(&book.notebook.cells[0])});
        let run = session.invoke("run_poc_cell", args);
        let events = f.events.clone();
        let value = if mode == ExecutionMode::Ask {
            let answer = async {
                loop {
                    if let Event::Question { question } = f.received.recv().await.unwrap() {
                        assert!(
                            question
                                .details
                                .contains(&format!("http://{address}/probe"))
                        );
                        assert!(question.details.contains("X-F1-Test: literal"));
                        assert_eq!(
                            count.load(Ordering::Relaxed),
                            expected - usize::from(approve)
                        );
                        events
                            .interactions
                            .respond(
                                question.id,
                                if approve {
                                    Response::Approve
                                } else {
                                    Response::Decline
                                },
                            )
                            .unwrap();
                        break;
                    }
                }
            };
            let (value, _) = tokio::join!(run, answer);
            value.unwrap()
        } else {
            tokio::time::timeout(std::time::Duration::from_secs(5), run)
                .await
                .unwrap()
                .unwrap()
        };
        assert_eq!(count.load(Ordering::Relaxed), expected);
        assert_eq!(value["executed"], approve);
        if approve {
            assert_eq!(value["result"]["status"], "succeeded");
            assert!(value.to_string().contains("fixture-response"));
        }
        if mode == ExecutionMode::Auto {
            let mut observed = false;
            while let Ok(event) = f.received.try_recv() {
                assert!(!matches!(event, Event::Question { .. }));
                if let Event::Progress { task } = event {
                    observed |= task.title.contains("Auto approved");
                }
            }
            assert!(observed);
        }
    }
    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap();
    let mut f = Fixture::new();
    f.profile.access = Access::ReadOnly;
    f.profile.execution = ExecutionMode::Auto;
    assert!(!f.session().permits("run_poc_cell"));
}

#[tokio::test(flavor = "current_thread")]
async fn auto_mode_repairs_and_host_commands_share_the_same_policy() {
    let mut f = Fixture::new();
    f.request.task = skills::TaskKind::WritePoc;
    f.profile.execution = ExecutionMode::Auto;
    let book =
        f.ws.create_poc(&f.request.project, "Repair check", None)
            .unwrap();
    let cell = crate::poc::CellInput::new(
        "Fail",
        crate::poc::Kind::Bash,
        "printf fixture-error; exit 2",
    );
    let book =
        f.ws.append_poc_cell(&f.request.project, book.notebook.id, &book.revision, cell)
            .unwrap();
    let session = f.session();
    session
        .invoke(
            "read_poc",
            json!({"notebook_id":book.notebook.id,"offset":0,"limit":20}),
        )
        .await
        .unwrap();
    let value=tokio::time::timeout(std::time::Duration::from_secs(5),session.invoke("run_poc_cell",json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":crate::poc::cell_hash(&book.notebook.cells[0])}))).await.unwrap().unwrap();
    assert_eq!(value["result"]["status"], "failed");
    assert_eq!(value["repair_allowed"], true);
    let replacement = crate::poc::CellInput::new(
        "Fixed",
        crate::poc::Kind::Python,
        "print('fixture-repaired')",
    );
    let _changed=session.invoke("put_poc_cell",json!({"notebook_id":book.notebook.id,"revision":book.revision,"cell_id":1,"after_cell_id":null,"cell":replacement})).await.unwrap();
    session
        .invoke(
            "read_poc",
            json!({"notebook_id":book.notebook.id,"offset":0,"limit":20}),
        )
        .await
        .unwrap();
    let cell =
        f.ws.poc(&f.request.project, book.notebook.id)
            .unwrap()
            .notebook
            .cells[0]
            .clone();
    let result=session.invoke("run_poc_cell",json!({"notebook_id":book.notebook.id,"cell_id":1,"cell_hash":crate::poc::cell_hash(&cell)})).await.unwrap();
    assert_eq!(result["result"]["status"], "succeeded");
    while let Ok(event) = f.received.try_recv() {
        assert!(!matches!(event, Event::Question { .. }));
    }
}
