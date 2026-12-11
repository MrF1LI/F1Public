//! Full workflow with a real JADX dependency graph and a local fake streaming model.
use f1tool::{
    ai,
    api::{Application, Workspace},
    deobfuscation::{Options, Status},
    store::{Apk, Store},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
struct Server {
    endpoint: String,
    stop: Arc<AtomicBool>,
    slow: Arc<AtomicBool>,
    calls: Arc<Mutex<Vec<String>>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Server {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let slow = Arc::new(AtomicBool::new(true));
        let calls = Arc::new(Mutex::new(vec![]));
        let (s, delay, log) = (stop.clone(), slow.clone(), calls.clone());
        let worker = thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        handle(&mut stream, &delay, &log);
                    }
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Self {
            endpoint,
            stop,
            slow,
            calls,
            worker: Some(worker),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn handle(stream: &mut TcpStream, slow: &AtomicBool, calls: &Mutex<Vec<String>>) {
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    let (header, length) = loop {
        let Ok(n) = stream.read(&mut buf) else {
            return;
        };
        if n == 0 {
            return;
        }
        bytes.extend_from_slice(&buf[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&bytes[..at]);
            let length = headers
                .lines()
                .find_map(|l| {
                    l.to_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap();
            break (at + 4, length);
        }
    };
    while bytes.len() < header + length {
        let n = stream.read(&mut buf).unwrap();
        if n == 0 {
            return;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    let body: Value = serde_json::from_slice(&bytes[header..header + length]).unwrap();
    assert!(body.get("tools").is_none());
    let user: Value = serde_json::from_str(
        body["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let input: Value = serde_json::from_str(user["request"].as_str().unwrap()).unwrap();
    let class = input["class"].as_str().unwrap();
    calls.lock().unwrap().push(class.to_string());
    if slow.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(1200));
    }
    let proposals:Vec<_>=input["candidates"].as_array().unwrap().iter().filter_map(|c|{
        let (kind,name)=(c["kind"].as_str().unwrap(),c["name"].as_str().unwrap());
        let rename=match(kind,name){("method","a")=>"calculateValue",("method","c")=>"incrementValue",("variable","b"|"d")=>"inputValue",_=>return None};
        Some(json!({"symbol":c["id"],"new_name":rename,"reason":"The code passes/increments the integer input","confidence":0.99}))
    }).collect();
    let reply = json!({"summary":"Integer calculation helper","renames":proposals}).to_string();
    let data =
        json!({"choices":[{"index":0,"delta":{"content":reply},"finish_reason":null}]}).to_string();
    let finish = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}).to_string();
    let body = format!("data: {data}\n\ndata: {finish}\n\ndata: [DONE]\n\n");
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}
fn java(name: &str) -> String {
    for base in [
        std::env::var("JAVA_HOME").ok(),
        Some("/opt/homebrew/opt/openjdk".into()),
    ]
    .into_iter()
    .flatten()
    {
        let p = Path::new(&base).join("bin").join(name);
        if p.is_file() {
            return p.to_string_lossy().into();
        }
    }
    name.into()
}
fn cmd(program: &str, args: &[&str]) {
    let output = Command::new(program).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn finish(run: &mut f1tool::deobfuscation::Run) -> f1tool::deobfuscation::Checkpoint {
    let start = Instant::now();
    loop {
        let (_, result) = run.poll();
        if let Some(result) = result {
            return result.unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(120));
        thread::sleep(Duration::from_millis(20));
    }
}
#[test]
#[ignore = "requires local JADX 1.5.6, a JDK, and loopback test sockets; never calls a real AI provider"]
fn recursive_naming_stop_resume_and_stale_coordinate_resolution() {
    let server = Server::new();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let store = Store {
        index: root.join("index.json"),
        default_root: root.join("projects"),
    };
    let mut project = store.create("AI naming", &store.default_root, &[]).unwrap();
    let base = project.path.join("Android/ctf");
    fs::create_dir_all(base.join("Decompiler/resources")).unwrap();
    let src = root.join("src/ctf");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("Entry.java"),
        "package ctf; public class Entry { public int a(int b) { return Helper.c(b); } }",
    )
    .unwrap();
    fs::write(
        src.join("Helper.java"),
        "package ctf; public class Helper { public static int c(int d) { return d+1; } }",
    )
    .unwrap();
    let classes = root.join("classes");
    fs::create_dir(&classes).unwrap();
    cmd(
        &java("javac"),
        &[
            "-g",
            "-d",
            classes.to_str().unwrap(),
            src.join("Entry.java").to_str().unwrap(),
            src.join("Helper.java").to_str().unwrap(),
        ],
    );
    let apk = base.join("file.apk");
    cmd(
        &java("jar"),
        &[
            "cf",
            apk.to_str().unwrap(),
            "-C",
            classes.to_str().unwrap(),
            ".",
        ],
    );
    f1tool::analysis::decompile(&apk, &base.join("Decompiler")).unwrap();
    fs::write(base.join("Decompiler/resources/AndroidManifest.xml"),r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="ctf"><application><activity android:name=".Entry" android:exported="true"><intent-filter><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity></application></manifest>"#).unwrap();
    project.apks.push(Apk {
        name: "fixture.apk".into(),
        package: "ctf".into(),
        file: "Android/ctf/file.apk".into(),
        size: fs::metadata(&apk).unwrap().len(),
    });
    let app = Application {
        apk: project.apks[0].clone(),
        project,
        base,
    };
    let ws = Workspace::with_store(store);
    let mut settings = ws.ai_settings().load().unwrap();
    let mut profile = ai::Profile::new(
        "Mock naming".into(),
        ai::Provider::OpenaiCompatible,
        "fixture".into(),
    );
    profile.endpoint = server.endpoint.clone();
    profile.credential = ai::Credential::None;
    profile.save_history = false;
    settings.upsert(profile).unwrap();
    ws.ai_settings().save(&settings).unwrap();
    let options = Options {
        max_depth: 1,
        max_classes: 2,
        max_renames: 8,
        ..Default::default()
    };
    let plan = ws.plan_deobfuscation(&app, &options).unwrap();
    assert_eq!(
        plan.tasks
            .iter()
            .map(|t| t.class.as_str())
            .collect::<Vec<_>>(),
        vec!["ctf.Entry", "ctf.Helper"]
    );
    let mut run = ws.start_deobfuscation(&app, options.clone()).unwrap();
    let start = Instant::now();
    while server.calls.lock().unwrap().is_empty() {
        run.poll();
        assert!(start.elapsed() < Duration::from_secs(25));
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ws.start_deobfuscation(&app, options).is_err());
    ws.stop_deobfuscation(&app).unwrap();
    let stopped = finish(&mut run);
    assert_eq!(stopped.status, Status::Cancelled);
    assert_eq!(stopped.decisions.len(), 0);
    drop(run);
    server.slow.store(false, Ordering::Relaxed);
    let mut run = ws
        .start_deobfuscation(
            &app,
            Options {
                resume: true,
                ..Default::default()
            },
        )
        .unwrap();
    let state = finish(&mut run);
    assert!(
        matches!(state.status, Status::Complete | Status::Limited),
        "{} {:?}",
        state.message,
        state.tasks
    );
    assert_eq!(
        state.decisions.iter().filter(|d| d.applied).count(),
        4,
        "{:?}",
        state.decisions
    );
    let entry = fs::read_to_string(app.decompiler().join("sources/ctf/Entry.java")).unwrap();
    let helper = fs::read_to_string(app.decompiler().join("sources/ctf/Helper.java")).unwrap();
    assert!(
        entry.contains("calculateValue(int inputValue)")
            && entry.contains("Helper.incrementValue(inputValue)"),
        "{entry}"
    );
    assert!(
        helper.contains("incrementValue(int inputValue)")
            && helper.contains("return inputValue + 1;"),
        "{helper}"
    );
    assert_eq!(
        ws.deobfuscation_status(&app)
            .unwrap()
            .unwrap()
            .decisions
            .len(),
        4
    );
}
