//! HTTP notebooks exercise only loopback fixtures, never APKs or external hosts.
use f1tool::{
    api::Workspace,
    endpoints::http::Request,
    poc::{self, CellInput, Kind, RunStatus},
    store::{Project, Store},
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
fn fixture() -> (tempfile::TempDir, Workspace, Project) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        index: temp.path().join("index"),
        default_root: temp.path().join("projects"),
    };
    let project = store
        .create("HTTP fixture", &store.default_root, &[])
        .unwrap();
    (temp, Workspace::with_store(store), project)
}
fn plan(ws: &Workspace, project: &Project, source: String, timeout: u32) -> poc::Prepared {
    let book = ws.create_poc(project, "Request notebook", None).unwrap();
    let mut cell = CellInput::new("Server check", Kind::Http, source);
    cell.timeout_seconds = timeout;
    let book = ws
        .append_poc_cell(project, book.notebook.id, &book.revision, cell)
        .unwrap();
    let cell = &book.notebook.cells[0];
    ws.prepare_poc_run(
        project,
        book.notebook.id,
        cell.id,
        &poc::cell_hash(cell),
        None,
    )
    .unwrap()
}
#[test]
fn documents_roundtrip_method_url_headers_and_body_without_execution() {
    let (_temp, ws, _project) = fixture();
    let input=Request{target:"https://example.test/base".into(),raw:"POST /v1/check?value=a%27 HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 999\r\n\r\n{\"check\":true}".into()};
    let cell = ws.http_poc_cell("Check", &input).unwrap();
    assert_eq!(cell.kind, Kind::Http);
    assert!(
        cell.source
            .starts_with("POST https://example.test/v1/check?value=a%27 HTTP/1.1\n")
    );
    let restored = Request::from_document(&cell.source).unwrap();
    assert_eq!(
        restored.summary().unwrap().url,
        input.summary().unwrap().url
    );
    assert!(restored.raw.ends_with("{\"check\":true}"));
    for bad in [
        "GET /relative HTTP/1.1\n\n",
        "GET file:///etc/passwd HTTP/1.1\n\n",
        "GET https://example.test/{id} HTTP/1.1\n\n",
        "GET https://example.test/ HTTP/1.1\nBadHeader\n\n",
    ] {
        assert!(Request::from_document(bad).is_err(), "{bad}");
    }
}
#[test]
#[cfg(feature = "api-http")]
fn http_cell_sends_request_and_saves_pageable_response_without_android() {
    let (_temp, ws, project) = fixture();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let n = stream.read(&mut buffer).unwrap();
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..n]);
            if data.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        assert!(
            String::from_utf8_lossy(&data).starts_with("GET /check?q=%27%20OR%201%3D1-- HTTP/1.1")
        );
        let body = format!("fixture-observed:{}", "x".repeat(300_000));
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let prepared = plan(
        &ws,
        &project,
        format!("GET http://{address}/check?q=%27%20OR%201%3D1-- HTTP/1.1\nAccept: text/plain\n\n"),
        5,
    );
    assert!(prepared.serial.is_none());
    let record = ws.execute_poc(prepared, |_| {}).unwrap();
    server.join().unwrap();
    assert_eq!(record.status, RunStatus::Succeeded);
    assert!(record.truncated);
    let output = record
        .output
        .iter()
        .map(|e| e.message.as_str())
        .collect::<String>();
    assert!(output.contains("200 OK") && output.contains("fixture-observed:"));
    let page = ws
        .poc_output(&project, record.notebook_id, &record.id, 0, 10)
        .unwrap();
    assert!(page.next_offset.is_some());
}
#[test]
#[cfg(feature = "api-http")]
fn http_cell_timeout_and_cancellation_are_recorded() {
    for cancel in [false, true] {
        let (_temp, ws, project) = fixture();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let release = Arc::new(AtomicBool::new(false));
        let stop = release.clone();
        let server = std::thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            seen_tx.send(()).unwrap();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let prepared = plan(
            &ws,
            &project,
            format!("GET http://{address}/slow HTTP/1.1\n\n"),
            1,
        );
        let worker_ws = ws.clone();
        let runner = std::thread::spawn(move || worker_ws.execute_poc(prepared, |_| {}).unwrap());
        seen_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        if cancel {
            ws.cancel.store(true, Ordering::Relaxed);
        }
        let record = runner.join().unwrap();
        release.store(true, Ordering::Relaxed);
        server.join().unwrap();
        assert_eq!(
            record.status,
            if cancel {
                RunStatus::Cancelled
            } else {
                RunStatus::TimedOut
            }
        );
    }
}
