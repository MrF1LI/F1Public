//! Regression coverage for the public AI task contract after backend extraction.
use super::*;
use crate::{api::Workspace, store::Store as ProjectStore};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

#[test]
fn public_run_answers_a_question_then_saves_a_dynamic_script() {
    let f = super::annotation_tests::Fixture::new();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for step in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let body = request_body(&mut stream);
            let delta = match step {
                0 => {
                    json!({"tool_calls":[{"index":0,"id":"ask","function":{"name":"ask_user","arguments":json!({"question":"Which URI?","options":["mhl://labs/example"]}).to_string()}}]})
                }
                1 => {
                    assert!(
                        body["messages"].as_array().unwrap().last().unwrap()["content"]
                            .as_str()
                            .unwrap()
                            .contains("mhl://labs/example")
                    );
                    json!({"tool_calls":[{"index":0,"id":"save","function":{"name":"save_dynamic_script","arguments":json!({"package":null,"tab_id":0,"component":null,"name":"ctf-helper","source":"console.log('synthetic test');","expected_source_hash":null,"intent":null,"spawn":null}).to_string()}}]})
                }
                _ => {
                    let result: Value = serde_json::from_str(
                        body["messages"].as_array().unwrap().last().unwrap()["content"]
                            .as_str()
                            .unwrap(),
                    )
                    .unwrap();
                    assert_eq!(result["saved"], true);
                    json!({"content":"Saved the helper in Dynamic."})
                }
            };
            let payload = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":delta}]}),
                json!({"choices":[{"delta":{},"finish_reason":if step==2 {"stop"} else {"tool_calls"}}]})
            );
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    let mut profile = Profile::new(
        "Fixture".into(),
        Provider::OpenaiCompatible,
        "fixture".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    profile.timeout_seconds = 1;
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    f.ws.ai_settings().save(&settings).unwrap();
    let app =
        f.ws.application(&f.request.project, f.request.package.as_deref())
            .unwrap();
    let mut run = f.ws.ai_run(f.request).unwrap();
    let mut questioned = false;
    let mut saved = false;
    let started = Instant::now();
    loop {
        let (events, done) = run.poll();
        for event in events {
            match event {
                Event::Question { question } => {
                    questioned = true;
                    // Longer than the whole profile budget: answering must not time out the task.
                    std::thread::sleep(Duration::from_millis(1150));
                    run.respond(
                        question.id,
                        Response::Answer {
                            value: "mhl://labs/example".into(),
                        },
                    )
                    .unwrap();
                }
                Event::DynamicSaved { .. } => saved = true,
                _ => (),
            }
        }
        if let Some(done) = done {
            assert_eq!(done.unwrap().answer, "Saved the helper in Dynamic.");
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(6));
        std::thread::sleep(Duration::from_millis(5));
    }
    server.join().unwrap();
    assert!(questioned && saved);
    assert_eq!(
        f.ws.dynamic(&app).unwrap().0.tabs[0].scripts[1].name,
        "ctf-helper.js"
    );
}
fn request_body(stream: &mut std::net::TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut data = Vec::new();
    let end = loop {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        data.push(byte[0]);
        if data.ends_with(b"\r\n\r\n") {
            break data.len();
        }
        assert!(data.len() < 16384);
    };
    let header = String::from_utf8(data).unwrap();
    let length = header
        .lines()
        .find_map(|l| {
            l.to_lowercase()
                .strip_prefix("content-length:")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap();
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    assert!(end > 0);
    serde_json::from_slice(&body).unwrap()
}
#[test]
fn public_api_direct_backend_still_streams_executes_shared_tools_and_completes_history() {
    let temp = tempfile::tempdir().unwrap();
    let store = ProjectStore {
        index: temp.path().join("index.json"),
        default_root: temp.path().join("projects"),
    };
    let project = store.create("Fixture", &store.default_root, &[]).unwrap();
    let workspace = Workspace::with_store(store);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for step in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let body = request_body(&mut stream);
            assert_eq!(body["model"], "fixture-model");
            let delta = if step == 0 {
                json!({"tool_calls":[{"index":0,"id":"call1","function":{"name":"list_apks","arguments":"{}"}}]})
            } else {
                let tool = body["messages"].as_array().unwrap().last().unwrap();
                assert_eq!(tool["role"], "tool");
                assert_eq!(tool["content"], "[]");
                json!({"content":"Shared API works"})
            };
            let payload = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":delta}]}),
                json!({"choices":[{"delta":{},"finish_reason":if step == 0 {"tool_calls"} else {"stop"}}]})
            );
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    let mut profile = Profile::new(
        "Direct".into(),
        Provider::OpenaiCompatible,
        "fixture-model".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    profile.save_history = true;
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    workspace.ai_settings().save(&settings).unwrap();
    let mut run = workspace
        .ai_run(Request {
            task: Default::default(),
            skills: Vec::new(),
            device: None,
            project,
            package: None,
            profile: None,
            execution: None,
            prompt: "List APKs".into(),
            selection: None,
            conversation: Conversation::default(),
            tools: true,
        })
        .unwrap();
    let start = Instant::now();
    let mut streamed = String::new();
    let mut tool_seen = false;
    loop {
        let (events, result) = run.poll();
        for event in events {
            match event {
                Event::Text { delta } => streamed.push_str(&delta),
                Event::Tool { name, status } if name == "list_apks" && status == "complete" => {
                    tool_seen = true
                }
                _ => (),
            }
        }
        if let Some(result) = result {
            let outcome = result.unwrap();
            assert_eq!(outcome.answer, "Shared API works");
            assert_eq!(outcome.conversation.exchanges.len(), 1);
            assert!(outcome.history.unwrap().is_file());
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(tool_seen);
    assert_eq!(streamed, "Shared API works");
    server.join().unwrap();
}

#[test]
fn model_follows_related_sources_and_saves_annotations_through_public_api() {
    let temp = tempfile::tempdir().unwrap();
    let store = ProjectStore {
        index: temp.path().join("index"),
        default_root: temp.path().join("projects"),
    };
    let mut project = store.create("CTF", &store.default_root, &[]).unwrap();
    let package = "com.mobilehackinglab.challenge";
    let base = project
        .path
        .join(format!("Android/{package}/Decompiler/sources"));
    std::fs::create_dir_all(&base).unwrap();
    let activity = include_str!("../../tests/fixtures/ai_annotations/Activity2.java");
    let helper = include_str!("../../tests/fixtures/ai_annotations/Activity2Kt.java");
    std::fs::write(base.join("Activity2.java"), activity).unwrap();
    std::fs::write(base.join("Activity2Kt.java"), helper).unwrap();
    project.apks.push(crate::store::Apk {
        name: "fixture.apk".into(),
        package: package.into(),
        file: format!("Android/{package}/file.apk").into(),
        size: 0,
    });
    let ws = Workspace::with_store(store);
    let app = ws.application(&project, Some(package)).unwrap();
    let activity_hash = ws
        .source(&app, std::path::Path::new("sources/Activity2.java"))
        .unwrap()
        .source_hash();
    let helper_hash = ws
        .source(&app, std::path::Path::new("sources/Activity2Kt.java"))
        .unwrap()
        .source_hash();
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let calls = [
            (
                "read_file",
                json!({"package":null,"file":"sources/Activity2.java","start_line":1,"end_line":100}),
            ),
            (
                "search_project",
                json!({"package":null,"query":"Activity2Kt","filenames":true}),
            ),
            (
                "read_file",
                json!({"package":null,"file":"sources/Activity2Kt.java","start_line":1,"end_line":100}),
            ),
            (
                "annotate_code",
                json!({"package":null,"file":"sources/Activity2.java","source_hash":activity_hash,"quote":"        byte[] bytes = Activity2Kt.fixedIV.getBytes(Charsets.UTF_8);","category":"interesting","description":"The decrypt helper obtains its UTF-8 IV bytes from Activity2Kt.fixedIV. The inspected caller selects AES/CBC/PKCS5Padding."}),
            ),
            (
                "annotate_code",
                json!({"package":null,"file":"sources/Activity2Kt.java","source_hash":helper_hash,"quote":"    public static final String fixedIV = \"0123456789abcdef\";","category":"potential_issue","description":"A fixed IV is used by the CBC decrypt helper. Review key handling and authenticated integrity checks in the caller; static inspection does not establish runtime exploitability."}),
            ),
        ];
        for step in 0..=calls.len() {
            let (mut stream, _) = listener.accept().unwrap();
            let body = request_body(&mut stream);
            if step > 0 {
                let result: Value = serde_json::from_str(
                    body["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap(),
                )
                .unwrap();
                assert!(result.get("error").is_none(), "{result}");
                if step == 2 {
                    assert_eq!(
                        result["results"][0]["decompiler_file"],
                        "sources/Activity2Kt.java"
                    );
                }
                if step >= 4 {
                    assert_eq!(result["created"], true);
                }
            }
            let (delta, reason) = if let Some((name, args)) = calls.get(step) {
                (
                    json!({"tool_calls":[{"index":0,"id":format!("call{step}"),"function":{"name":name,"arguments":args.to_string()}}]}),
                    "tool_calls",
                )
            } else {
                (
                    json!({"content":"Saved annotations in Activity2 and Activity2Kt after inspecting both files."}),
                    "stop",
                )
            };
            let payload = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":delta}]}),
                json!({"choices":[{"delta":{},"finish_reason":reason}]})
            );
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    let mut profile = Profile::new(
        "Direct annotations".into(),
        Provider::OpenaiCompatible,
        "fixture-model".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    ws.ai_settings().save(&settings).unwrap();
    let mut run = ws
        .ai_run(Request {
            task: skills::TaskKind::Analyze,
            skills: Vec::new(),
            device: None,
            project,
            package: Some(package.into()),
            profile: None,
            execution: None,
            prompt: "Analyze Activity2 and annotate the relevant code and related helper.".into(),
            selection: None,
            conversation: Conversation::default(),
            tools: true,
        })
        .unwrap();
    let start = Instant::now();
    let mut saved = 0;
    loop {
        let (events, result) = run.poll();
        for event in events {
            if matches!(event, Event::AnnotationSaved { .. }) {
                saved += 1;
            }
        }
        if let Some(result) = result {
            assert!(result.unwrap().answer.contains("Saved annotations"));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(saved, 2);
    server.join().unwrap();
    for file in ["sources/Activity2.java", "sources/Activity2Kt.java"] {
        let annotations = ws.annotations(&app, std::path::Path::new(file)).unwrap();
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].origin, crate::annotations::Origin::Ai);
    }
    assert_eq!(
        std::fs::read_to_string(base.join("Activity2.java")).unwrap(),
        activity
    );
}

#[test]
fn prepared_poc_task_saves_runtime_steps_then_resumes_the_same_notebook() {
    let mut f = super::annotation_tests::Fixture::new();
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
    let evidence = context.selection.as_ref().unwrap().code.clone();
    f.request.task = context.task;
    f.request.prompt = context.prompt;
    f.request.selection = context.selection;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut id = 0;
        for step in 0..15 {
            let (mut stream, _) = listener.accept().unwrap();
            let body = request_body(&mut stream);
            let last = || {
                serde_json::from_str::<Value>(
                    body["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap(),
                )
                .unwrap()
            };
            let append = |id: u64, revision: Value, cell: crate::poc::CellInput| json!({"notebook_id":id,"revision":revision,"cell_id":null,"after_cell_id":null,"cell":cell});
            let call = match step {
                0 | 10 => {
                    let instructions = body["messages"][0]["content"].as_str().unwrap();
                    assert!(
                        instructions.contains("call list_pocs")
                            && instructions
                                .contains("Evidence-only snippets are not reproduction steps")
                    );
                    Some(("list_pocs", json!({})))
                }
                1 => {
                    assert!(last()["notebooks"].as_array().unwrap().is_empty());
                    Some((
                        "create_poc",
                        json!({"name":"Model-generated reproduction","package":null}),
                    ))
                }
                2 => {
                    let saved = last();
                    id = saved["notebook"]["id"].as_u64().unwrap();
                    Some((
                        "put_poc_cell",
                        append(
                            id,
                            saved["revision"].clone(),
                            crate::poc::CellInput::new(
                                "Source evidence",
                                crate::poc::Kind::Snippet,
                                evidence.clone(),
                            ),
                        ),
                    ))
                }
                3 => {
                    let saved = last();
                    assert_eq!(saved["authoring"]["executable_cells"], 0);
                    Some((
                        "put_poc_cell",
                        append(
                            id,
                            saved["revision"].clone(),
                            crate::poc::CellInput::new(
                                "Inspect application",
                                crate::poc::Kind::Frida,
                                "Java.perform(function () { console.log('fixture'); });",
                            ),
                        ),
                    ))
                }
                4 => {
                    let saved = last();
                    Some((
                        "put_poc_cell",
                        append(
                            id,
                            saved["revision"].clone(),
                            crate::poc::CellInput::new(
                                "Observe device",
                                crate::poc::Kind::Adb,
                                "shell echo fixture-poc",
                            ),
                        ),
                    ))
                }
                5 | 8 | 13 => Some(("read_poc", json!({"notebook_id":id,"offset":0,"limit":20}))),
                6 | 12 => {
                    let saved = last();
                    Some((
                        "put_poc_cell",
                        json!({"notebook_id":id,"revision":saved["revision"],"cell_id":2,"after_cell_id":null,"cell":crate::poc::CellInput::new("Inspect application",crate::poc::Kind::Frida,if step==6 {"Java.perform(function () { console.log('revised'); });"}else{"Java.perform(function () { console.log('continued'); });"})}),
                    ))
                }
                7 => {
                    let saved = last();
                    assert_eq!(saved["authoring"]["executable_cells"], 2);
                    Some((
                        "edit_poc",
                        json!({"notebook_id":id,"revision":saved["revision"],"edit":{"operation":"move_cell","id":3,"index":0}}),
                    ))
                }
                11 => {
                    let catalog = last();
                    assert_eq!(catalog["notebooks"].as_array().unwrap().len(), 1);
                    assert_eq!(catalog["notebooks"][0]["id"], id);
                    Some(("read_poc", json!({"notebook_id":id,"offset":0,"limit":20})))
                }
                _ => {
                    assert_eq!(last()["notebook"]["cells"][0]["id"], 3);
                    None
                }
            };
            let done = call.is_none();
            let delta = if let Some((name, args)) = call {
                json!({"tool_calls":[{"index":0,"id":format!("poc-{step}"),"function":{"name":name,"arguments":args.to_string()}}]})
            } else {
                json!({"content":if step==9 {"Saved and updated the PoC for review."} else {"Continued existing PoC."}})
            };
            let payload = format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":delta}]}),
                json!({"choices":[{"delta":{},"finish_reason":if done {"stop"} else {"tool_calls"}}]})
            );
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    let mut profile = Profile::new(
        "PoC fixture".into(),
        Provider::OpenaiCompatible,
        "fixture".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    profile.context_tokens = 65536;
    profile.timeout_seconds = 15;
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    f.ws.ai_settings().save(&settings).unwrap();
    let project = f.request.project.clone();
    let mut saved = 0;
    for phase in 0..2 {
        let mut run = f.ws.ai_run(f.request.clone()).unwrap();
        let started = Instant::now();
        loop {
            let (events, result) = run.poll();
            for event in events {
                if matches!(event, Event::PocChanged { .. }) {
                    saved += 1;
                }
                assert!(!matches!(
                    event,
                    Event::Question { .. } | Event::PocOutput { .. }
                ));
            }
            if let Some(result) = result {
                let answer = result.unwrap().answer;
                assert!(answer.contains(if phase == 0 {
                    "Saved and updated"
                } else {
                    "Continued existing"
                }));
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(f.ws.pocs(&project).unwrap().notebooks.len(), 1);
    }
    server.join().unwrap();
    assert_eq!(saved, 7);
    let book = f.ws.poc(&project, 1).unwrap();
    assert_eq!(
        book.notebook.cells.iter().map(|c| c.id).collect::<Vec<_>>(),
        [3, 1, 2]
    );
    assert_eq!(book.notebook.cells[0].input.kind, crate::poc::Kind::Adb);
    assert_eq!(book.notebook.cells[1].input.kind, crate::poc::Kind::Snippet);
    assert_eq!(book.notebook.cells[2].input.kind, crate::poc::Kind::Frida);
    assert!(book.notebook.cells[2].input.source.contains("continued"));
    assert!(f.ws.poc_runs(&project, 1).unwrap().is_empty());
}

#[test]
fn text_only_analysis_reports_zero_annotations_and_history_keeps_operation_receipts() {
    let mut f = super::annotation_tests::Fixture::new();
    f.request.task = skills::TaskKind::Analyze;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let body = request_body(&mut stream);
        let user: Value = serde_json::from_str(
            body["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(user["tool_budget"]["annotation_reserve"], 6);
        let payload = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":"I analyzed the code, but did not save highlights."},"finish_reason":"stop"}]})
        );
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
    });
    let mut profile = Profile::new(
        "Fixture".into(),
        Provider::OpenaiCompatible,
        "fixture".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    profile.save_history = true;
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    f.ws.ai_settings().save(&settings).unwrap();
    let mut run = f.ws.ai_run(f.request).unwrap();
    let started = Instant::now();
    let outcome = loop {
        let (_, result) = run.poll();
        if let Some(result) = result {
            break result.unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    server.join().unwrap();
    assert!(
        outcome
            .answer
            .contains("the model did not call annotate_code")
    );
    assert!(
        outcome
            .diagnostics
            .annotation_status(true)
            .contains("0 annotations saved")
    );
    let history: Value =
        serde_json::from_slice(&std::fs::read(outcome.history.unwrap()).unwrap()).unwrap();
    assert_eq!(history["version"], 2);
    assert_eq!(history["diagnostics"]["annotations_created"], 0);
    assert!(history["failure"].is_null());
    assert!(
        history["diagnostics"]["tool_calls"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn failed_tasks_save_the_reason_and_tool_receipts_when_history_is_enabled() {
    let f = super::annotation_tests::Fixture::new();
    let project = f.request.project.clone();
    let expected_request = json!({"task":f.request.task,"package":f.request.package,"prompt":f.request.prompt,"selection":f.request.selection});
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        request_body(&mut stream);
        let payload = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"id":"one","function":{"name":"list_apks","arguments":"{}"}},
            {"index":1,"id":"two","function":{"name":"list_apks","arguments":"{}"}}
        ]},"finish_reason":"tool_calls"}]})
        );
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
    });
    let mut profile = Profile::new(
        "Fixture".into(),
        Provider::OpenaiCompatible,
        "fixture".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    profile.save_history = true;
    profile.max_tool_calls = 1;
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    f.ws.ai_settings().save(&settings).unwrap();
    let mut run = f.ws.ai_run(f.request).unwrap();
    let started = Instant::now();
    let error = loop {
        let (_, result) = run.poll();
        if let Some(result) = result {
            break result.unwrap_err();
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    server.join().unwrap();
    assert!(error.contains("limit reached") && error.contains("Task diagnostics saved"));
    let files: Vec<_> = std::fs::read_dir(project.path.join("AI/Conversations"))
        .unwrap()
        .collect();
    assert_eq!(files.len(), 1);
    let history: Value =
        serde_json::from_slice(&std::fs::read(files[0].as_ref().unwrap().path()).unwrap()).unwrap();
    assert!(
        history["failure"]
            .as_str()
            .unwrap()
            .contains("limit reached")
    );
    assert_eq!(history["pending_request"], expected_request);
    assert_eq!(history["diagnostics"]["budget"]["used"], 1);
    assert_eq!(history["diagnostics"]["tool_calls"][0]["name"], "list_apks");
}

#[test]
fn rejected_annotations_finish_as_partial_and_history_records_the_failure() {
    let mut f = super::annotation_tests::Fixture::new();
    f.request.task = skills::TaskKind::Analyze;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for step in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let body = request_body(&mut stream);
            let delta = if step == 0 {
                json!({"tool_calls":[{"index":0,"id":"invalid-annotation","function":{"name":"annotate_code","arguments":"{}"}}]})
            } else {
                assert!(
                    body["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap()
                        .contains("Annotation arguments")
                );
                json!({"content":"Static analysis finished."})
            };
            let payload = format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":delta,"finish_reason":if step==0 {"tool_calls"} else {"stop"}}]})
            );
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    let mut profile = Profile::new(
        "Fixture".into(),
        Provider::OpenaiCompatible,
        "fixture".into(),
    );
    profile.credential = Credential::None;
    profile.endpoint = format!("http://{address}");
    profile.save_history = true;
    let mut settings = Settings::default();
    settings.upsert(profile).unwrap();
    f.ws.ai_settings().save(&settings).unwrap();
    let mut run = f.ws.ai_run(f.request).unwrap();
    let started = Instant::now();
    let mut partial = false;
    let outcome = loop {
        let (events, result) = run.poll();
        for event in events {
            if let Event::Finished { status } = event {
                partial |= status == "partial";
            }
        }
        if let Some(result) = result {
            break result.unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    server.join().unwrap();
    assert!(partial && outcome.diagnostics.annotations_incomplete());
    assert!(outcome.answer.contains("annotation work is incomplete"));
    let history: Value =
        serde_json::from_slice(&std::fs::read(outcome.history.unwrap()).unwrap()).unwrap();
    assert_eq!(history["diagnostics"]["annotation_failures"], 1);
    assert_eq!(history["diagnostics"]["annotations_created"], 0);
    assert_eq!(
        history["diagnostics"]["tool_calls"][0]["name"],
        "annotate_code"
    );
    assert!(
        history["diagnostics"]["tool_calls"][0]["error"]
            .as_str()
            .unwrap()
            .contains("schema")
    );
}
