use super::session::{Control, Events};
use super::*;
use crate::{
    annotations::{Category, Origin},
    api::Workspace,
    store::{Apk, Store as ProjectStore},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};
const PACKAGE: &str = "com.mobilehackinglab.challenge";
const MAIN: &str = include_str!("../../tests/fixtures/ai_annotations/MainActivity.java");
const ACTIVITY: &str = include_str!("../../tests/fixtures/ai_annotations/Activity2.java");
const HELPER: &str = include_str!("../../tests/fixtures/ai_annotations/Activity2Kt.java");
pub(super) struct Fixture {
    _temp: tempfile::TempDir,
    pub(super) ws: Workspace,
    pub(super) request: Request,
    pub(super) profile: Profile,
    pub(super) events: Events,
    pub(super) received: tokio::sync::mpsc::Receiver<Event>,
}
impl Fixture {
    pub(super) fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = ProjectStore {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store.create("CTF", &store.default_root, &[]).unwrap();
        let base = project
            .path
            .join(format!("Android/{PACKAGE}/Decompiler/sources"));
        fs::create_dir_all(&base).unwrap();
        for (file, text) in [
            ("MainActivity.java", MAIN),
            ("Activity2.java", ACTIVITY),
            ("Activity2Kt.java", HELPER),
        ] {
            fs::write(base.join(file), text).unwrap();
        }
        project.apks.push(Apk {
            name: "fixture.apk".into(),
            package: PACKAGE.into(),
            file: PathBuf::from(format!("Android/{PACKAGE}/file.apk")),
            size: 0,
        });
        let request = Request {
            task: Default::default(),
            skills: Vec::new(),
            device: None,
            project,
            package: Some(PACKAGE.into()),
            profile: None,
            execution: None,
            prompt: ANALYZE_PROMPT.into(),
            selection: None,
            conversation: Conversation::default(),
            tools: true,
        };
        let profile = Profile::new("Fixture".into(), Provider::Ollama, "fixture".into());
        let (tx, received) = tokio::sync::mpsc::channel(128);
        let events = Events {
            interactions: Default::default(),
            tx,
            control: Control {
                cancel: Arc::new(AtomicBool::new(false)),
                global: Arc::new(AtomicBool::new(false)),
            },
        };
        Self {
            _temp: temp,
            ws: Workspace::with_store(store),
            request,
            profile,
            events,
            received,
        }
    }
    pub(super) fn session(&self) -> Arc<tool_session::Session> {
        Arc::new(tool_session::Session::new(
            &self.ws,
            &self.request,
            &self.profile,
            &self.events,
        ))
    }
    fn input(&self, file: &str, quote: &str, description: &str) -> Value {
        let app = self
            .ws
            .application(&self.request.project, Some(PACKAGE))
            .unwrap();
        let source = self.ws.source(&app, std::path::Path::new(file)).unwrap();
        json!({"package":null,"file":file,"source_hash":source.source_hash(),"quote":quote,"category":"interesting","description":description})
    }
}
async fn read(session: &Arc<tool_session::Session>, file: &str) -> Value {
    session
        .invoke(
            "read_file",
            json!({"package":null,"file":file,"start_line":1,"end_line":100}),
        )
        .await
        .unwrap()
}
#[tokio::test(flavor = "current_thread")]
async fn semantic_renames_require_writable_access_and_observed_source() {
    let mut f = Fixture::new();
    let app = f.ws.application(&f.request.project, Some(PACKAGE)).unwrap();
    let file = "sources/MainActivity.java";
    let input = json!({"package":null,"file":file,"line":1,"column":1,"source_hash":f.ws.source(&app,std::path::Path::new(file)).unwrap().source_hash(),"new_name":"Readable"});
    let session = f.session();
    assert!(
        session
            .definitions()
            .iter()
            .any(|d| d.name == "rename_symbol" && !d.read_only)
    );
    assert!(
        session
            .invoke("rename_symbol", input.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("Read this source")
    );
    f.profile.access = Access::ReadOnly;
    let session = f.session();
    assert!(
        !session
            .definitions()
            .iter()
            .any(|d| d.name == "rename_symbol")
    );
    assert!(
        session
            .invoke("rename_symbol", input)
            .await
            .unwrap_err()
            .to_string()
            .contains("read-only")
    );
}
#[tokio::test(flavor = "current_thread")]
async fn selected_function_and_related_files_use_one_store_preserve_sources_and_undo() {
    let mut f = Fixture::new();
    let app = f.ws.application(&f.request.project, Some(PACKAGE)).unwrap();
    let main =
        f.ws.source(&app, std::path::Path::new("sources/MainActivity.java"))
            .unwrap();
    let quote = MAIN[MAIN.find("    public final void KLOW").unwrap()..MAIN.rfind("\n}").unwrap()]
        .trim_end()
        .to_string();
    let (start, end) = crate::annotations::locate(&main.code, &quote).unwrap();
    f.request.selection = Some(
        f.ws.ai_selection(
            &app,
            std::path::Path::new("sources/MainActivity.java"),
            start,
            end,
        )
        .unwrap(),
    );
    let session = f.session();
    let explanation = "KLOW writes the current date in dd/MM/yyyy format to SharedPreferences DAD4 under UUU0133 using apply(). No direct call is present in MainActivity.onCreate; reflection or instrumentation may still invoke it.";
    let saved = session
        .invoke(
            "annotate_code",
            f.input("sources/MainActivity.java", &quote, explanation),
        )
        .await
        .unwrap();
    assert_eq!(saved["created"], true);
    assert_eq!(saved["annotation"]["origin"], "ai");
    for query in [
        "-annotations DAD4",
        "-highlights DAD4",
        "--annotations DAD4",
    ] {
        let results = session
            .invoke(
                "search_project",
                json!({"package":null,"query":query,"filenames":false}),
            )
            .await
            .unwrap();
        let hits = results["results"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["decompiler_file"], "sources/MainActivity.java");
        assert_eq!(hits[0]["package"], PACKAGE);
        assert_eq!(hits[0]["annotation_id"], saved["annotation"]["id"]);
        assert_eq!(hits[0]["category"], "interesting");
        assert!(hits[0]["text"].as_str().unwrap().contains("DAD4"));
    }
    let duplicate = session
        .invoke(
            "annotate_code",
            f.input("sources/MainActivity.java", &quote, explanation),
        )
        .await
        .unwrap();
    assert_eq!(duplicate["created"], false);
    let decrypt = "    public final String decrypt(String algorithm, String cipherText, SecretKeySpec key) {\n        Cipher cipher = Cipher.getInstance(algorithm);\n        byte[] bytes = Activity2Kt.fixedIV.getBytes(Charsets.UTF_8);\n        cipher.init(2, key, new IvParameterSpec(bytes));\n        return new String(cipher.doFinal(Base64.decode(cipherText, 0)), Charsets.UTF_8);\n    }";
    assert!(
        session
            .invoke(
                "annotate_code",
                f.input(
                    "sources/Activity2.java",
                    decrypt,
                    "Decrypts base64 ciphertext using the supplied key and the helper's IV."
                )
            )
            .await
            .is_err()
    );
    read(&session, "sources/Activity2.java").await;
    let search = session
        .invoke(
            "search_project",
            json!({"package":null,"query":"Activity2Kt","filenames":true}),
        )
        .await
        .unwrap();
    assert!(!search["results"].as_array().unwrap().is_empty());
    read(&session, "sources/Activity2Kt.java").await;
    session.invoke("annotate_code",f.input("sources/Activity2.java",decrypt,"AES decryption with a caller-provided algorithm/key and Activity2Kt.fixedIV; decodes base64 before doFinal. The onCreate caller selects CBC and uses an embedded key.")).await.unwrap();
    let mut helper=f.input("sources/Activity2Kt.java","    public static final String fixedIV = \"0123456789abcdef\";","Static IV reused by Activity2.decrypt; review the CBC caller and integrity protection. This value is from the inspected synthetic fixture.");
    helper["category"] = json!("potential_issue");
    session.invoke("annotate_code", helper).await.unwrap();
    assert_eq!(
        f.ws.annotations(&app, std::path::Path::new("sources/MainActivity.java"))
            .unwrap()[0]
            .description,
        explanation
    );
    assert_eq!(
        f.ws.annotations(&app, std::path::Path::new("sources/Activity2Kt.java"))
            .unwrap()[0]
            .category,
        Category::PotentialIssue
    );
    assert!(
        f.ws.undo_annotations(&app, std::path::Path::new("sources/Activity2Kt.java"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fs::read_to_string(app.decompiler().join("sources/MainActivity.java")).unwrap(),
        MAIN
    );
    assert_eq!(
        fs::read_to_string(app.decompiler().join("sources/Activity2.java")).unwrap(),
        ACTIVITY
    );
    let mut saved_events = 0;
    while let Ok(event) = f.received.try_recv() {
        if matches!(event, Event::AnnotationSaved { .. }) {
            saved_events += 1;
        }
    }
    assert_eq!(saved_events, 3);
}
#[tokio::test(flavor = "current_thread")]
async fn guards_reject_unread_stale_ambiguous_out_of_scope_and_readonly_writes() {
    let mut f = Fixture::new();
    let session = f.session();
    let file = "sources/Activity2Kt.java";
    let quote = "    public static final String fixedIV = \"0123456789abcdef\";";
    let input = f.input(file, quote, "Inspect a fixed IV.");
    assert!(
        session
            .invoke("annotate_code", input.clone())
            .await
            .is_err()
    );
    session
        .invoke(
            "read_file",
            json!({"package":null,"file":file,"start_line":1,"end_line":2}),
        )
        .await
        .unwrap();
    assert!(
        session
            .invoke("annotate_code", input.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("entire")
    );
    read(&session, file).await;
    let mut bad = input.clone();
    bad["package"] = json!("com.other");
    assert!(session.invoke("annotate_code", bad).await.is_err());
    let mut bad = input.clone();
    bad["file"] = json!("../../outside");
    assert!(session.invoke("annotate_code", bad).await.is_err());
    let mut bad = input.clone();
    bad["quote"] = json!("cu_d");
    assert!(session.invoke("annotate_code", bad).await.is_ok());
    let app = f.ws.application(&f.request.project, Some(PACKAGE)).unwrap();
    let original = f.ws.source(&app, std::path::Path::new(file)).unwrap();
    let (start, end) = crate::annotations::locate(&original.code, quote).unwrap();
    f.ws.annotate(
        &app,
        std::path::Path::new(file),
        Category::NeedsReview,
        start,
        end,
        "Manual evidence".into(),
    )
    .unwrap();
    assert!(
        session
            .invoke("annotate_code", input.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("preserved")
    );
    assert_eq!(
        f.ws.annotations(&app, std::path::Path::new(file))
            .unwrap()
            .iter()
            .find(|a| a.start == start)
            .unwrap()
            .origin,
        Origin::User
    );
    fs::write(app.decompiler().join(file), format!("// changed\n{HELPER}")).unwrap();
    assert!(
        session
            .invoke("annotate_code", input)
            .await
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    f.profile.access = Access::ReadOnly;
    let readonly = f.session();
    assert!(
        !readonly
            .definitions()
            .iter()
            .any(|d| d.name == "annotate_code")
    );
    assert!(
        readonly
            .invoke("annotate_code", f.input(file, quote, "Denied"))
            .await
            .is_err()
    );
    f.request.tools = false;
    let disabled = f.session();
    assert!(disabled.definitions().is_empty());
    assert!(disabled.invoke("read_file", json!({})).await.is_err());
    session.close();
    assert!(session.invoke("list_apks", json!({})).await.is_err());
}
#[test]
fn excerpt_coordinates_are_unicode_safe_and_ambiguous_text_is_rejected() {
    let code = crate::annotations::normalize("class 🔎 {\n    String name = \"café\";\n}\n");
    let (start, end) = crate::annotations::locate(&code, "café").unwrap();
    assert_eq!(
        crate::annotations::quote(&code, start, end).unwrap(),
        "café"
    );
    assert!(crate::annotations::locate(&crate::annotations::normalize("aaa"), "aa").is_err());
}

#[test]
#[ignore = "requires OpenCode v2 and network access to a tool-capable model"]
fn real_opencode_analyzes_related_classes_and_saves_verified_annotations() {
    let mut f = Fixture::new();
    f.profile.backend = BackendKind::Opencode;
    f.profile.credential = Credential::None;
    f.profile.executable =
        std::env::var("F1_TEST_OPENCODE").expect("Set F1_TEST_OPENCODE to the official executable");
    f.profile.model = std::env::var("F1_TEST_OPENCODE_MODEL")
        .unwrap_or_else(|_| "opencode/deepseek-v4.1-flash-free".into());
    f.profile.timeout_seconds = 240;
    f.profile.max_tool_calls = 48;
    f.profile.context_tokens = 65536;
    f.request.prompt="Analyze sources/MainActivity.java and sources/Activity2.java. Annotate the full KLOW function with its behavior, preference file/key, date format and observed callers. Follow Activity2's referenced project helper class and annotate the decrypt function and helper IV definition after reading them. Use only F1 MCP tools and finish with a concise summary. All files are synthetic test fixtures.".into();
    let app = f.ws.application(&f.request.project, Some(PACKAGE)).unwrap();
    let mut settings = Settings::default();
    settings.upsert(f.profile).unwrap();
    f.ws.ai_settings().save(&settings).unwrap();
    let mut run = f.ws.ai_run(f.request).unwrap();
    let start = std::time::Instant::now();
    let mut changed = 0;
    loop {
        let (events, result) = run.poll();
        for event in events {
            match event {
                Event::Status { message } => eprintln!("{message}"),
                Event::Tool { name, status } => eprintln!("{name}: {status}"),
                Event::AnnotationSaved { file, .. } => {
                    changed += 1;
                    eprintln!("Saved: {}", file.display());
                }
                _ => (),
            }
        }
        if let Some(result) = result {
            result.expect("OpenCode annotation smoke test failed");
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(250));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        changed >= 3,
        "The agent must annotate KLOW, the decrypt class and its helper"
    );
    for file in [
        "sources/MainActivity.java",
        "sources/Activity2.java",
        "sources/Activity2Kt.java",
    ] {
        let annotations = f.ws.annotations(&app, std::path::Path::new(file)).unwrap();
        assert!(!annotations.is_empty(), "No annotation in {file}");
        assert!(
            annotations
                .iter()
                .all(|a| a.active && a.origin == Origin::Ai && !a.description.trim().is_empty())
        );
    }
}
