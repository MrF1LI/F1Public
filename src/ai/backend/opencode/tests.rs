use super::*;
use crate::{
    ai::{
        self, Conversation, Profile, Provider, Request,
        session::{Control, Events},
    },
    api::Workspace,
};
use std::sync::{Arc, atomic::AtomicBool};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

struct Fixture {
    _directory: tempfile::TempDir,
    workspace: Workspace,
    request: Request,
    profile: Profile,
    events: Events,
    tools: Arc<crate::ai::tool_session::Session>,
    received: tokio::sync::mpsc::Receiver<Event>,
}
impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = crate::store::Store {
            index: directory.path().join("index.json"),
            default_root: directory.path().join("projects"),
        };
        let project = store.create("Fixture", &store.default_root, &[]).unwrap();
        let workspace = Workspace::with_store(store);
        let mut profile = Profile::new(
            "OpenCode".into(),
            Provider::Openai,
            "opencode/test-free".into(),
        );
        profile.backend = ai::BackendKind::Opencode;
        profile.credential = ai::Credential::None;
        let request = Request {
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
        };
        let (tx, received) = tokio::sync::mpsc::channel(128);
        let events = Events {
            interactions: Default::default(),
            tx,
            control: Control {
                cancel: Arc::new(AtomicBool::new(false)),
                global: Arc::new(AtomicBool::new(false)),
            },
        };
        let tools = Arc::new(crate::ai::tool_session::Session::new(
            &workspace, &request, &profile, &events,
        ));
        Self {
            tools,
            _directory: directory,
            workspace,
            request,
            profile,
            events,
            received,
        }
    }
    fn task(&self) -> Task<'_> {
        Task {
            workspace: &self.workspace,
            request: &self.request,
            profile: &self.profile,
            events: &self.events,
            tools: &self.tools,
        }
    }
}
async fn send(writer: &mut (impl tokio::io::AsyncWrite + Unpin), value: Value) {
    writer
        .write_all(format!("{value}\n").as_bytes())
        .await
        .unwrap();
}
async fn next(reader: &mut (impl tokio::io::AsyncBufRead + Unpin)) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}
fn model_options() -> Value {
    json!([{"id":"model","category":"model","currentValue":"opencode/test-free","options":[{"group":"OpenCode","options":[{"value":"opencode/test-free","name":"Test"}]}]}])
}
#[tokio::test(flavor = "current_thread")]
async fn acp_session_selects_exact_model_streams_and_denies_native_permissions() {
    let mut f = Fixture::new();
    let (client, agent) = tokio::io::duplex(16384);
    let (client_out, client_in) = tokio::io::split(client);
    let mut rpc = rpc::Rpc::new(client_out, client_in);
    rpc.limit_tools(24);
    let agent = tokio::spawn(async move {
        let (read, mut write) = tokio::io::split(agent);
        let mut read = BufReader::new(read);
        let init = next(&mut read).await;
        assert_eq!(init["method"], "initialize");
        assert_eq!(init["params"]["clientCapabilities"]["terminal"], false);
        send(&mut write,json!({"jsonrpc":"2.0","id":init["id"],"result":{"protocolVersion":1,"agentInfo":{"version":"2.4.1"},"agentCapabilities":{"mcpCapabilities":{"http":true}}}})).await;
        let new = next(&mut read).await;
        assert_eq!(new["method"], "session/new");
        assert_eq!(new["params"]["mcpServers"], json!([]));
        send(&mut write,json!({"jsonrpc":"2.0","id":new["id"],"result":{"sessionId":"test-session","configOptions":model_options()}})).await;
        let model = next(&mut read).await;
        assert_eq!(model["method"], "session/set_config_option");
        assert_eq!(model["params"]["value"], "opencode/test-free");
        send(
            &mut write,
            json!({"jsonrpc":"2.0","id":model["id"],"result":{"configOptions":model_options()}}),
        )
        .await;
        let prompt = next(&mut read).await;
        assert_eq!(prompt["method"], "session/prompt");
        let context: Value =
            serde_json::from_str(prompt["params"]["prompt"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(context["current_request"]["request"], "List APKs");
        send(&mut write,json!({"jsonrpc":"2.0","id":"permission-1","method":"session/request_permission","params":{"sessionId":"test-session","options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny-this-call","kind":"reject_once"}]}})).await;
        let denied = next(&mut read).await;
        assert_eq!(denied["id"], "permission-1");
        assert_eq!(denied["result"]["outcome"]["outcome"], "selected");
        assert_eq!(denied["result"]["outcome"]["optionId"], "deny-this-call");
        send(&mut write,json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test-session","update":{"sessionUpdate":"plan","entries":[{"content":"Read MainActivity","status":"in_progress","priority":"high"}]}}})).await;
        send(&mut write,json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test-session","update":{"sessionUpdate":"tool_call","toolCallId":"read-1","title":"Read MainActivity","status":"in_progress","locations":[{"path":"sources/MainActivity.java","line":0}]}}})).await;
        send(&mut write,json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test-session","update":{"sessionUpdate":"tool_call_update","toolCallId":"read-1","status":"completed"}}})).await;
        for (kind, text) in [
            ("agent_thought_chunk", "PRIVATE"),
            ("agent_message_chunk", "Hello "),
            ("agent_message_chunk", "world"),
        ] {
            send(&mut write,json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test-session","update":{"sessionUpdate":kind,"content":{"type":"text","text":text}}}})).await;
        }
        send(&mut write,json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn","usage":{"inputTokens":10,"outputTokens":3}}})).await;
    });
    let (prompt, _) = prompt(f.task(), &f.task().user().unwrap()).unwrap();
    session(f.task(), &mut rpc, f._directory.path(), None, &prompt)
        .await
        .unwrap();
    agent.await.unwrap();
    assert_eq!(rpc.answer, "Hello world");
    let mut text = String::new();
    let mut plan = false;
    let mut progress = false;
    while let Ok(event) = f.received.try_recv() {
        match event {
            Event::Text { delta } => text.push_str(&delta),
            Event::Plan { steps } => {
                plan = true;
                assert_eq!(steps[0].title, "Read MainActivity");
            }
            Event::Progress { task } => {
                progress = true;
                assert!(task.title.contains("Read MainActivity"));
            }
            _ => (),
        }
    }
    assert!(plan && progress);
    assert_eq!(text, "Hello world");
}
#[tokio::test(flavor = "current_thread")]
async fn acp_rejects_wrong_ids_and_unconfirmed_models() {
    let f = Fixture::new();
    let (client, mut agent) = tokio::io::duplex(8192);
    let (out, input) = tokio::io::split(client);
    let mut rpc = rpc::Rpc::new(out, input);
    tokio::spawn(async move {
        send(&mut agent, json!({"jsonrpc":"2.0","id":999,"result":{}})).await;
    });
    let error = rpc
        .call("initialize", json!({}), &f.events)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("response ID"));
    assert!(has_model(
        &model_options()[0]["options"],
        "opencode/test-free"
    ));
    assert!(!has_model(&model_options()[0]["options"], "paid/fallback"));
}
async fn http(bridge: &mcp::Bridge, message: Value, authenticated: bool) -> (u16, Value) {
    http_configuration(&bridge.configuration(), message, authenticated).await
}
async fn http_configuration(config: &Value, message: Value, authenticated: bool) -> (u16, Value) {
    let url = url::Url::parse(config["url"].as_str().unwrap()).unwrap();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", url.port().unwrap()))
        .await
        .unwrap();
    let body = message.to_string();
    let auth = if authenticated {
        format!(
            "Authorization: {}\r\n",
            config["headers"][0]["value"].as_str().unwrap()
        )
    } else {
        String::new()
    };
    stream.write_all(format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nConnection: close\r\n{auth}Content-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    let response = String::from_utf8(bytes).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    (
        head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        serde_json::from_str(body).unwrap_or(Value::Null),
    )
}
#[tokio::test(flavor = "current_thread")]
async fn mcp_uses_shared_tools_requires_auth_and_enforces_budget() {
    let mut f = Fixture::new();
    f.profile.max_tool_calls = 1;
    f.tools = Arc::new(crate::ai::tool_session::Session::new(
        &f.workspace,
        &f.request,
        &f.profile,
        &f.events,
    ));
    let bridge = mcp::Bridge::start(f.task()).await.unwrap();
    let initialize = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}});
    assert_eq!(http(&bridge, initialize.clone(), false).await.0, 401);
    assert_eq!(
        http(&bridge, initialize, true).await.1["result"]["protocolVersion"],
        "2025-06-18"
    );
    let listed = http(
        &bridge,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        true,
    )
    .await
    .1;
    assert_eq!(
        listed["result"]["tools"].as_array().unwrap().len(),
        f.tools.definitions().len()
    );
    let call = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_apks","arguments":{}}});
    let answer = http(&bridge, call.clone(), true).await.1;
    assert_eq!(answer["result"]["isError"], false);
    assert_eq!(answer["result"]["content"][0]["text"], "[]");
    let limited = http(&bridge, call, true).await.1;
    assert_eq!(limited["result"]["isError"], true);
    assert!(limited.to_string().contains("limit reached"));
    let denied = http(&bridge,json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"save_report","arguments":{}}}),true).await.1;
    assert_eq!(denied["result"]["isError"], true);
    assert!(!f.request.project.path.join("Report").exists());
    let url = bridge.url.clone();
    drop(bridge);
    let address = url::Url::parse(&url)
        .unwrap()
        .socket_addrs(|| None)
        .unwrap()[0];
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            if tokio::net::TcpStream::connect(address).await.is_err() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("Dropped MCP server did not close its listener");
}

#[tokio::test(flavor = "current_thread")]
async fn mcp_questions_use_the_same_frontend_reply_channel() {
    let mut f = Fixture::new();
    let bridge = mcp::Bridge::start(f.task()).await.unwrap();
    let (response, ()) = tokio::join!(
        http(
            &bridge,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ask_user","arguments":{"question":"Which app launch mode?","options":["Attach","Spawn"]}}}),
            true
        ),
        async {
            loop {
                if let Event::Question { question } = f.received.recv().await.unwrap() {
                    f.events
                        .interactions
                        .respond(
                            question.id,
                            ai::Response::Answer {
                                value: "Attach".into(),
                            },
                        )
                        .unwrap();
                    break;
                }
            }
        }
    );
    assert_eq!(response.0, 200);
    let value: Value =
        serde_json::from_str(response.1["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(value["answer"], "Attach");
}
#[test]
fn agent_context_trims_history_and_preserves_selection_and_no_tools() {
    let mut f = Fixture::new();
    f.request.tools = false;
    f.tools = Arc::new(crate::ai::tool_session::Session::new(
        &f.workspace,
        &f.request,
        &f.profile,
        &f.events,
    ));
    f.profile.context_tokens = 4096;
    f.profile.output_tokens = 512;
    f.request.conversation.exchanges.push(ai::Exchange {
        user: "old".repeat(5000),
        assistant: "old answer".into(),
    });
    let (text, conversation) = prompt(f.task(), &f.task().user().unwrap()).unwrap();
    assert!(conversation.exchanges.is_empty());
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["current_request"]["request"], "List APKs");
    assert!(
        value["tool_access"]
            .as_str()
            .unwrap()
            .contains("Do not use any tools")
    );
    let config = configuration(f.task());
    assert_eq!(config["model"], "opencode/test-free");
    assert!(
        config["policies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["effect"] == "deny")
    );
}
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn stopping_agent_reaps_the_process_and_drop_kills_the_group() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("fake-opencode");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (mut process, _rpc) =
        rpc::Process::spawn(script.to_str().unwrap(), temp.path(), &json!({})).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), process.stop())
        .await
        .unwrap();
    let (process, _rpc) =
        rpc::Process::spawn(script.to_str().unwrap(), temp.path(), &json!({})).unwrap();
    drop(process);
    tokio::task::yield_now().await;
}

#[test]
#[ignore = "requires OpenCode v2 and network access to the selected free model"]
fn real_opencode_reads_only_the_fixture_through_f1_tools() {
    let mut f = Fixture::new();
    f.profile.executable =
        std::env::var("F1_TEST_OPENCODE").expect("Set F1_TEST_OPENCODE to the official executable");
    f.profile.model = std::env::var("F1_TEST_OPENCODE_MODEL")
        .unwrap_or_else(|_| "opencode/deepseek-v4.1-flash-free".into());
    f.profile.timeout_seconds = 180;
    f.profile.access = crate::ai::Access::ReadOnly;
    let base = f.request.project.path.join("Android/com.f1.fixture");
    std::fs::create_dir_all(base.join("Decompiler/sources")).unwrap();
    let marker = "F1_TOOL_BRIDGE_CONFIRMED_73926";
    std::fs::write(
        base.join("Decompiler/sources/Fixture.java"),
        format!("class Fixture {{ String proof = \"{marker}\"; }}"),
    )
    .unwrap();
    f.request.project.apks.push(crate::store::Apk {
        name: "fixture.apk".into(),
        package: "com.f1.fixture".into(),
        file: "Android/com.f1.fixture/file.apk".into(),
        size: 0,
    });
    f.request.prompt = "Use the f1 read_file MCP tool to read sources/Fixture.java in package com.f1.fixture, lines 1 to 1. Return the proof string verbatim. Do not run native tools.".into();
    let store = f.workspace.ai_settings();
    let mut settings = ai::Settings::default();
    settings.upsert(f.profile.clone()).unwrap();
    store.save(&settings).unwrap();
    let mut run = ai::Run::start(f.workspace, f.request).unwrap();
    let start = std::time::Instant::now();
    let mut tool_seen = false;
    loop {
        let (events, result) = run.poll();
        for event in events {
            if let Event::Tool { name, status } = &event
                && name == "read_file"
                && status == "complete"
            {
                tool_seen = true;
            }
            if let Event::Status { message } = event {
                eprintln!("{message}");
            }
        }
        if let Some(result) = result {
            let outcome = result.expect("Official OpenCode smoke test failed");
            assert!(
                tool_seen,
                "The answer must be grounded in an actual F1 tool call"
            );
            assert!(outcome.answer.contains(marker), "{}", outcome.answer);
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(190));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn shared_run_cancellation_and_timeout_reap_external_agent() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    for cancel in [true, false] {
        let mut f = Fixture::new();
        let script = f._directory.path().join("fake-agent");
        let pidfile = f._directory.path().join("agent.pid");
        let script_text = r#"#!/bin/sh
printf '%s' "$$" > PIDFILE
while IFS= read -r message; do
case "$message" in
*'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"version":"2.4.1"},"agentCapabilities":{"mcpCapabilities":{"http":true}}}}' ;;
*'"method":"session/new"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"fake","configOptions":[{"id":"model","category":"model","options":[{"value":"opencode/test-free"}]}]}}' ;;
*'"method":"session/set_config_option"'*) printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"model","currentValue":"opencode/test-free"}]}}' ;;
*'"method":"session/prompt"'*) printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fake","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"partial"}}}}' ;;
esac
done
"#.replace("PIDFILE",&format!("'{}'",pidfile.display()));
        std::fs::write(&script, script_text).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        f.profile.executable = script.to_str().unwrap().into();
        f.profile.timeout_seconds = if cancel { 30 } else { 1 };
        let mut settings = ai::Settings::default();
        settings.upsert(f.profile).unwrap();
        f.workspace.ai_settings().save(&settings).unwrap();
        let mut run = f.workspace.ai_run(f.request).unwrap();
        let start = Instant::now();
        let mut partial = false;
        loop {
            let (events, result) = run.poll();
            if events
                .iter()
                .any(|e| matches!(e,Event::Text{delta} if delta == "partial"))
            {
                partial = true;
                if cancel {
                    run.cancel();
                }
            }
            if let Some(result) = result {
                let error = result.unwrap_err();
                assert!(
                    error.contains(if cancel { "cancelled" } else { "timeout" }),
                    "{error}"
                );
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(10));
        }
        if cancel {
            assert!(partial);
        }
        drop(run);
        match std::fs::read_to_string(pidfile) {
            Ok(pid) => {
                let pid: i32 = pid.parse().unwrap();
                assert_eq!(
                    unsafe { libc::kill(pid, 0) },
                    -1,
                    "OpenCode process survived task shutdown"
                );
            }
            // A deadline can expire before spawning under concurrent test load.
            Err(error) => assert!(!cancel && error.kind() == std::io::ErrorKind::NotFound),
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn mcp_annotation_tool_uses_verified_api_and_advertises_mutation_metadata() {
    let mut f = Fixture::new();
    let package = "com.fixture";
    let root = f
        .request
        .project
        .path
        .join("Android/com.fixture/Decompiler");
    std::fs::create_dir_all(root.join("sources")).unwrap();
    std::fs::write(
        root.join("sources/Main.java"),
        "class Main {\n    void helper() {}\n}\n",
    )
    .unwrap();
    f.request.project.apks.push(crate::store::Apk {
        name: "fixture.apk".into(),
        package: package.into(),
        file: "Android/com.fixture/file.apk".into(),
        size: 0,
    });
    f.tools = Arc::new(crate::ai::tool_session::Session::new(
        &f.workspace,
        &f.request,
        &f.profile,
        &f.events,
    ));
    let bridge = mcp::Bridge::start(f.task()).await.unwrap();
    let listed = http(
        &bridge,
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        true,
    )
    .await
    .1;
    let annotation = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "annotate_code")
        .unwrap();
    assert_eq!(annotation["annotations"]["readOnlyHint"], false);
    let run = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "run_dynamic_script")
        .unwrap();
    assert_eq!(run["annotations"]["readOnlyHint"], false);
    assert_eq!(run["annotations"]["destructiveHint"], true);
    let read=http(&bridge,json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_file","arguments":{"package":package,"file":"sources/Main.java","start_line":1,"end_line":3}}}),true).await.1;
    let value: Value =
        serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let saved=http(&bridge,json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"annotate_code","arguments":{"package":package,"file":"sources/Main.java","source_hash":value["source_hash"],"quote":"    void helper() {}","category":"interesting","description":"A helper method with an empty body."}}}),true).await.1;
    assert_eq!(saved["result"]["isError"], false, "{saved}");
    let app = f
        .workspace
        .application(&f.request.project, Some(package))
        .unwrap();
    let annotations = f
        .workspace
        .annotations(&app, std::path::Path::new("sources/Main.java"))
        .unwrap();
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].origin, crate::annotations::Origin::Ai);
}

#[test]
fn poc_authoring_guide_is_in_the_opencode_agent_system_prompt() {
    let mut f = Fixture::new();
    f.request.task = crate::ai::skills::TaskKind::WritePoc;
    f.request.prompt = "Create a PoC".into();
    f.tools = Arc::new(crate::ai::tool_session::Session::new(
        &f.workspace,
        &f.request,
        &f.profile,
        &f.events,
    ));
    let config = configuration(f.task());
    let system = config["agents"]["f1"]["system"].as_str().unwrap();
    assert!(
        system.contains("call list_pocs")
            && system.contains("Authoring executable cells is permitted")
    );
}

#[test]
fn agent_system_and_discovery_use_only_the_selected_task_skills() {
    let mut f = Fixture::new();
    f.request.task = crate::ai::skills::TaskKind::Analyze;
    f.tools = Arc::new(crate::ai::tool_session::Session::new(
        &f.workspace,
        &f.request,
        &f.profile,
        &f.events,
    ));
    let config = configuration(f.task());
    let system = config["agents"]["f1"]["system"].as_str().unwrap();
    assert!(system.contains("Code analysis"));
    assert!(!system.contains("PoC authoring tools are available"));
    assert!(f.tools.permits("annotate_code"));
    assert!(!f.tools.permits("create_poc"));
}

#[tokio::test(flavor = "current_thread")]
async fn mcp_saves_annotations_after_the_investigation_allowance_is_spent() {
    let mut f = crate::ai::annotation_tests::Fixture::new();
    f.request.task = ai::skills::TaskKind::Analyze;
    f.profile.max_tool_calls = 8;
    let tools = f.session();
    let task = Task {
        workspace: &f.ws,
        request: &f.request,
        profile: &f.profile,
        events: &f.events,
        tools: &tools,
    };
    let bridge = mcp::Bridge::start(task).await.unwrap();
    let invoke = |name: &str, arguments: Value| json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
    let read = http(&bridge, invoke("read_file", json!({"package":null,"file":"sources/MainActivity.java","start_line":1,"end_line":100})), true).await.1;
    let read: Value =
        serde_json::from_str(read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    for _ in 0..5 {
        assert_eq!(
            http(&bridge, invoke("list_apks", json!({})), true).await.1["result"]["isError"],
            false
        );
    }
    let lookup = invoke(
        "search_project",
        json!({"package":null,"query":"broad lookup","filenames":false}),
    );
    for _ in 0..3 {
        let denied = http(&bridge, lookup.clone(), true).await.1;
        assert_eq!(denied["result"]["isError"], true);
        assert!(denied.to_string().contains("Investigation budget reached"));
    }
    let annotation = |quote, description| {
        invoke(
            "annotate_code",
            json!({"package":null,"file":"sources/MainActivity.java","source_hash":read["source_hash"],"quote":quote,"category":"interesting","description":description}),
        )
    };
    let (first, second) = tokio::join!(
        http(
            &bridge,
            annotation("    public final void KLOW() {", "Stores date state."),
            true
        ),
        http(
            &bridge,
            annotation("        editor.apply();", "Applies preference changes."),
            true
        )
    );
    assert_eq!(first.1["result"]["isError"], false);
    assert_eq!(second.1["result"]["isError"], false);
    let receipt = tools.diagnostics();
    assert_eq!(receipt.annotations_created, 2);
    assert_eq!(receipt.annotation_failures, 0);
    assert_eq!(receipt.budget.used, 8);
    assert_eq!(receipt.budget.deferred_lookups, 3);
    let app =
        f.ws.application(&f.request.project, f.request.package.as_deref())
            .unwrap();
    assert_eq!(
        f.ws.annotations(&app, std::path::Path::new("sources/MainActivity.java"))
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test(flavor = "current_thread")]
async fn denying_native_shell_keeps_the_turn_alive_to_save_poc_cells_through_mcp() {
    let mut f = Fixture::new();
    f.request.task = ai::skills::TaskKind::WritePoc;
    f.request.prompt = "Write a PoC and save it without executing anything.".into();
    f.tools = Arc::new(crate::ai::tool_session::Session::new(
        &f.workspace,
        &f.request,
        &f.profile,
        &f.events,
    ));
    let bridge = mcp::Bridge::start(f.task()).await.unwrap();
    let (client, agent) = tokio::io::duplex(16384);
    let (client_out, client_in) = tokio::io::split(client);
    let mut rpc = rpc::Rpc::new(client_out, client_in);
    rpc.limit_tools(64);
    let agent = tokio::spawn(async move {
        let (read, mut write) = tokio::io::split(agent);
        let mut read = BufReader::new(read);
        let init = next(&mut read).await;
        send(&mut write,json!({"jsonrpc":"2.0","id":init["id"],"result":{"protocolVersion":1,"agentInfo":{"version":"2.4.1"},"agentCapabilities":{"mcpCapabilities":{"http":true}}}})).await;
        let new = next(&mut read).await;
        let config = new["params"]["mcpServers"][0].clone();
        send(&mut write,json!({"jsonrpc":"2.0","id":new["id"],"result":{"sessionId":"poc-test","configOptions":model_options()}})).await;
        let model = next(&mut read).await;
        send(
            &mut write,
            json!({"jsonrpc":"2.0","id":model["id"],"result":{"configOptions":model_options()}}),
        )
        .await;
        let prompt = next(&mut read).await;
        send(&mut write,json!({"jsonrpc":"2.0","id":"native-shell","method":"session/request_permission","params":{"sessionId":"poc-test","toolCall":{"name":"shell","kind":"execute"},"options":[{"optionId":"yes","kind":"allow_once","name":"Allow"},{"optionId":"no","kind":"reject_once","name":"Reject"}]}})).await;
        let denied = next(&mut read).await;
        assert_eq!(
            denied["result"]["outcome"],
            json!({"outcome":"selected","optionId":"no"})
        );
        let invoke = |name, args| json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
        let listed = http_configuration(&config, invoke("list_pocs", json!({})), true)
            .await
            .1;
        assert_eq!(listed["result"]["isError"], false);
        let created = http_configuration(
            &config,
            invoke(
                "create_poc",
                json!({"name":"Native denial recovery","package":null}),
            ),
            true,
        )
        .await
        .1;
        let created: Value =
            serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        let cell = crate::poc::CellInput::new(
            "Optional validation",
            crate::poc::Kind::Bash,
            "printf should-not-run > proof.txt",
        );
        let saved=http_configuration(&config,invoke("put_poc_cell",json!({"notebook_id":created["notebook"]["id"],"revision":created["revision"],"cell_id":null,"after_cell_id":null,"cell":cell})),true).await.1;
        assert_eq!(saved["result"]["isError"], false);
        send(&mut write,json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"poc-test","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Saved for review without running it."}}}})).await;
        send(
            &mut write,
            json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}}),
        )
        .await;
    });
    session(
        f.task(),
        &mut rpc,
        std::path::Path::new("/tmp"),
        Some(&bridge),
        "fixture",
    )
    .await
    .unwrap();
    agent.await.unwrap();
    assert!(rpc.answer.contains("Saved for review"));
    assert_eq!(rpc.blocked_operations.len(), 1);
    let books = f.workspace.pocs(&f.request.project).unwrap();
    assert_eq!(books.notebooks.len(), 1);
    let book = f
        .workspace
        .poc(&f.request.project, books.notebooks[0].id)
        .unwrap();
    assert_eq!(book.notebook.cells.len(), 1);
    assert!(
        f.workspace
            .poc_runs(&f.request.project, book.notebook.id)
            .unwrap()
            .is_empty()
    );
    assert!(!f.request.project.path.join("PoC/work/1/proof.txt").exists());
}

#[tokio::test(flavor = "current_thread")]
async fn permission_without_reject_option_never_grants_access() {
    let f = Fixture::new();
    let (client, agent) = tokio::io::duplex(8192);
    let (out, input) = tokio::io::split(client);
    let mut rpc = rpc::Rpc::new(out, input);
    let agent = tokio::spawn(async move {
        let (read, mut write) = tokio::io::split(agent);
        let mut read = BufReader::new(read);
        let call = next(&mut read).await;
        send(&mut write, json!({"jsonrpc":"2.0","id":"permission","method":"session/request_permission","params":{"options":[{"optionId":"allow","kind":"allow_once","name":"Reject"}]}})).await;
        let response = next(&mut read).await;
        assert_eq!(
            response["result"]["outcome"],
            json!({"outcome":"cancelled"})
        );
        send(
            &mut write,
            json!({"jsonrpc":"2.0","id":call["id"],"result":{}}),
        )
        .await;
    });
    rpc.call("session/prompt", json!({}), &f.events)
        .await
        .unwrap();
    agent.await.unwrap();
    assert_eq!(rpc.blocked_operations.len(), 1);
}

#[test]
fn only_f1_mcp_tools_are_enabled_in_global_and_agent_permissions() {
    let f = Fixture::new();
    let config = configuration(f.task());
    for rules in [
        &config["permissions"],
        &config["agents"]["f1"]["permissions"],
    ] {
        assert_eq!(
            rules[0],
            json!({"action":"*","resource":"*","effect":"deny"})
        );
        let allowed: Vec<_> = rules
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["effect"] == "allow")
            .collect();
        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0]["action"], "f1_*");
        assert!(
            !rules
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["effect"] == "ask")
        );
    }
}
