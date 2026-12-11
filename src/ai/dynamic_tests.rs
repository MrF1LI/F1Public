use super::{annotation_tests::Fixture, *};
use serde_json::{Value, json};
use std::{
    fs,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

fn prepare(f: &Fixture) -> crate::api::Application {
    let app =
        f.ws.application(&f.request.project, f.request.package.as_deref())
            .unwrap();
    crate::api::write_json(
        &app.base.join("Static/app_info.json"),
        &crate::analysis::AppInfo::default(),
    )
    .unwrap();
    crate::api::write_json(
        &app.base.join("Static/file_info.json"),
        &crate::analysis::FileInfo::default(),
    )
    .unwrap();
    fs::create_dir_all(app.base.join("Decompiler/resources")).unwrap();
    fs::write(app.base.join("Decompiler/resources/AndroidManifest.xml"), format!(r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="{}"><application><activity android:name=".MainActivity" android:exported="true"/></application></manifest>"#, app.apk.package)).unwrap();
    app
}
fn save_args(package: &str) -> Value {
    json!({"package":null,"tab_id":null,"component":format!("{package}.MainActivity"),"name":"ctf-analysis","source":"Java.perform(function () { console.log('fixture'); });\n","expected_source_hash":null,"spawn":false,"intent":{"action":"android.intent.action.VIEW","uri":"mhl://labs/example","category":"","flags":"","extras":""}})
}
#[tokio::test(flavor = "current_thread")]
async fn visible_plans_and_tool_progress_share_the_task_gateway() {
    let mut f = Fixture::new();
    let session = f.session();
    session.invoke("update_plan",json!({"steps":[{"title":"Inspect MainActivity","status":"in-progress"},{"title":"Prepare a Frida script","status":"pending"}]})).await.unwrap();
    session
        .invoke(
            "read_file",
            json!({"package":null,"file":"sources/MainActivity.java","start_line":1,"end_line":20}),
        )
        .await
        .unwrap();
    let mut plan = false;
    let mut tasks = Vec::new();
    while let Ok(event) = f.received.try_recv() {
        match event {
            Event::Plan { steps } => {
                plan = true;
                assert_eq!(steps[0].status, TaskStatus::InProgress);
            }
            Event::Progress { task } => tasks.push(task),
            _ => (),
        }
    }
    assert!(plan);
    let read: Vec<_> = tasks
        .iter()
        .filter(|t| t.title.contains("sources/MainActivity.java"))
        .collect();
    assert_eq!(read.len(), 2);
    assert_eq!(read[0].id, read[1].id);
    assert_eq!(read[0].status, TaskStatus::InProgress);
    assert_eq!(read[1].status, TaskStatus::Completed);
    assert!(read[0].title.contains("1–20"));
    assert!(session.invoke("update_plan",json!({"steps":[{"title":"One","status":"in-progress"},{"title":"Two","status":"in-progress"}]})).await.is_err());
}
#[tokio::test(flavor = "current_thread")]
async fn scripts_reuse_real_tabs_and_hashes_prevent_overwriting_edits() {
    let mut f = Fixture::new();
    let app = prepare(&f);
    let session = f.session();
    let args = save_args(&app.apk.package);
    let saved = session
        .invoke("save_dynamic_script", args.clone())
        .await
        .unwrap();
    assert_eq!(saved["script"]["name"], "ctf-analysis.js");
    let path = saved["script"]["path"].as_str().unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        args["source"].as_str().unwrap()
    );
    let (config, _) = f.ws.dynamic(&app).unwrap();
    assert_eq!(config.tabs.len(), 2);
    assert_eq!(config.tabs[1].name, "MainActivity");
    assert_eq!(
        config.tabs[1].target.as_ref().unwrap().intent.uri,
        "mhl://labs/example"
    );
    let mut changed = false;
    while let Ok(event) = f.received.try_recv() {
        changed |= matches!(event, Event::DynamicSaved { .. });
    }
    assert!(changed);
    assert!(
        session
            .invoke("save_dynamic_script", args.clone())
            .await
            .is_err()
    );
    let read = session
        .invoke(
            "read_dynamic",
            json!({"package":null,"tab_id":config.tabs[1].id,"script":"ctf-analysis.js"}),
        )
        .await
        .unwrap();
    assert_eq!(read["source_hash"], saved["script"]["source_hash"]);
    let mut edited = args.clone();
    edited["source"] = json!("console.log('updated');");
    edited["expected_source_hash"] = read["source_hash"].clone();
    session
        .invoke("save_dynamic_script", edited.clone())
        .await
        .unwrap();
    assert!(session.invoke("save_dynamic_script", edited).await.is_err());
    assert_eq!(f.ws.dynamic(&app).unwrap().0.tabs.len(), 2);
    assert_eq!(fs::read_to_string(path).unwrap(), "console.log('updated');");
    let mut bad = args.clone();
    bad["component"] = json!("not.in.this.app.Activity");
    assert!(session.invoke("save_dynamic_script", bad).await.is_err());
    let mut bad = args.clone();
    bad["name"] = json!("../../escape.js");
    assert!(session.invoke("save_dynamic_script", bad).await.is_err());
    f.profile.access = Access::ReadOnly;
    let readonly = f.session();
    assert!(readonly.definitions().iter().any(|d| d.name == "ask_user"));
    assert!(
        !readonly
            .definitions()
            .iter()
            .any(|d| d.name == "run_dynamic_script" || d.name == "save_dynamic_script")
    );
    assert!(readonly.invoke("save_dynamic_script", args).await.is_err());
    assert!(
        readonly
            .invoke("run_dynamic_script", json!({}))
            .await
            .unwrap_err()
            .to_string()
            .contains("read-only")
    );
    f.profile.access = Access::TrustedProject;
    f.request.device = Some("selected-device".into());
    let scoped = f.session();
    let error = scoped.invoke("run_dynamic_script", json!({"package":null,"tab_id":0,"script":"custom.js","source_hash":"old","serial":"other-device","spawn":false,"wait_seconds":0,"duration_seconds":1,"send_intent":false})).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("bound to device selected-device")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn questions_validate_responses_pause_budget_and_cancel_cleanly() {
    let mut f = Fixture::new();
    let session = f.session();
    let started = Instant::now();
    let events = f.events.clone();
    let (result, ()) = tokio::join!(
        session.invoke(
            "ask_user",
            json!({"question":"Which URI should this use?","options":["mhl://labs/example"]})
        ),
        async {
            loop {
                if let Event::Question { question } = f.received.recv().await.unwrap() {
                    assert!(
                        events
                            .interactions
                            .respond(question.id + 1, Response::Decline)
                            .is_err()
                    );
                    assert!(
                        events
                            .interactions
                            .respond(question.id, Response::Approve)
                            .is_err()
                    );
                    assert!(
                        events
                            .interactions
                            .respond(question.id, Response::Answer { value: "".into() })
                            .is_err()
                    );
                    let elapsed = events.interactions.elapsed(started);
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    assert!(
                        events.interactions.elapsed(started).saturating_sub(elapsed)
                            < Duration::from_millis(15)
                    );
                    events
                        .interactions
                        .respond(
                            question.id,
                            Response::Answer {
                                value: "mhl://labs/example".into(),
                            },
                        )
                        .unwrap();
                    assert!(
                        events
                            .interactions
                            .respond(question.id, Response::Decline)
                            .is_err()
                    );
                    break;
                }
            }
        }
    );
    assert_eq!(result.unwrap()["answer"], "mhl://labs/example");
    let (result, ()) = tokio::join!(
        session.invoke(
            "ask_user",
            json!({"question":"Another detail?","options":[]})
        ),
        async {
            loop {
                if let Event::Question { .. } = f.received.recv().await.unwrap() {
                    f.events.control.cancel.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
    );
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    assert!(events.interactions.respond(2, Response::Decline).is_err());
}

#[cfg(unix)]
#[test]
fn dynamic_scripts_cannot_escape_through_symlinked_directories() {
    let f = Fixture::new();
    let app = prepare(&f);
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir_all(app.base.join("Dynamic")).unwrap();
    std::os::unix::fs::symlink(outside.path(), app.base.join("Dynamic/Scripts")).unwrap();
    let input = crate::api::DynamicScriptInput {
        tab_id: Some(0),
        component: None,
        name: "safe".into(),
        source: "console.log('test');".into(),
        expected_source_hash: None,
        intent: None,
        spawn: None,
    };
    assert!(
        f.ws.put_dynamic_script(&app, input)
            .unwrap_err()
            .to_string()
            .contains("outside")
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

// Fake executables are isolated in a subprocess; tests never alter global env or contact a device.
#[cfg(unix)]
#[test]
fn approved_execution_uses_exact_snapshot_and_decline_never_starts_frida() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    if std::env::var_os("F1_DYNAMIC_MOCK_CHILD").is_none() {
        let dir = tempfile::tempdir().unwrap();
        let adb = dir.path().join("adb");
        let python = dir.path().join("python");
        let trace = dir.path().join("trace");
        fs::write(&adb, "#!/bin/sh\nif [ \"$1\" = devices ]; then printf 'List of devices attached\\nemulator-fixture\\tdevice\\n'; else printf 'intent\\n' >> \"$F1_DYNAMIC_MOCK_TRACE\"; fi\n").unwrap();
        fs::write(&python, "#!/usr/bin/env python3\nimport json,os,sys\nr=json.loads(sys.stdin.readline())\nwith open(os.environ['F1_DYNAMIC_MOCK_TRACE'],'a') as f: f.write(json.dumps(r)+'\\n')\nprint(json.dumps(dict(kind='ready',message='mock ready')),flush=True)\nfor line in sys.stdin:\n if json.loads(line).get('cmd')=='stop':\n  with open(os.environ['F1_DYNAMIC_MOCK_TRACE'],'a') as f:f.write('stopped\\n')\n  print(json.dumps(dict(kind='stopped',message='mock detached')),flush=True)\n  break\n").unwrap();
        for path in [&adb, &python] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let output = Command::new(std::env::current_exe().unwrap()).args(["--exact", "ai::dynamic_tests::approved_execution_uses_exact_snapshot_and_decline_never_starts_frida", "--nocapture"]).env("F1_DYNAMIC_MOCK_CHILD","1").env("F1_DYNAMIC_MOCK_TRACE",&trace).env("F1_ADB",adb).env("F1_FRIDA_PYTHON",python).env_remove("F1_FRIDA_DEVICE").env_remove("ANDROID_SERIAL").output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let text = fs::read_to_string(trace).unwrap();
        let request: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(request["scripts"].as_array().unwrap().len(), 1);
        assert!(
            request["scripts"][0]["source"]
                .as_str()
                .unwrap()
                .contains("fixture")
        );
        assert!(text.contains("intent\n") && text.contains("stopped\n"));
        return;
    }
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let mut f = Fixture::new();
        f.request.device = Some("emulator-fixture".into());
        let app = prepare(&f);
        let session = f.session();
        let saved = session.invoke("save_dynamic_script", save_args(&app.apk.package)).await.unwrap();
        let args = json!({"package":null,"tab_id":saved["script"]["tab_id"],"script":"ctf-analysis.js","source_hash":saved["script"]["source_hash"],"serial":null,"spawn":false,"wait_seconds":1,"duration_seconds":1,"send_intent":true});
        for approve in [false, true] {
            let (result, ()) = tokio::join!(session.invoke("run_dynamic_script",args.clone()), async {
                loop { if let Event::Question { question } = f.received.recv().await.unwrap() {
                    assert_eq!(question.kind, QuestionKind::Approval);
                    assert!(question.details.contains("emulator-fixture") && question.details.contains("fixture") && question.details.contains("mhl://labs/example"));
                    assert!(f.events.interactions.respond(question.id, Response::Answer{value:"yes".into()}).is_err());
                    // Editing the disk while approving must never replace the approved code.
                    if approve {
                        let mut edit = save_args(&app.apk.package);
                        edit["source"] = json!("console.log('edited after approval');");
                        edit["expected_source_hash"] = saved["script"]["source_hash"].clone();
                        let mut fields = edit.as_object().unwrap().clone(); fields.remove("package");
                        f.ws.put_dynamic_script(&app, serde_json::from_value(Value::Object(fields)).unwrap()).unwrap();
                    }
                    f.events.interactions.respond(question.id, if approve {Response::Approve} else {Response::Decline}).unwrap(); break;
                }}
            });
            let result = result.unwrap();
            assert_eq!(result["executed"], approve);
            if !approve { assert!(!std::path::Path::new(&std::env::var_os("F1_DYNAMIC_MOCK_TRACE").unwrap()).exists()); }
            else { assert_eq!(result["result"]["ready"],true); assert_eq!(result["result"]["intent_sent"],true); assert_eq!(result["tested_script"]["source_hash"], args["source_hash"]); }
        }
    });
}
