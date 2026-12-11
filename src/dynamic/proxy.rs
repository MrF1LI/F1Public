//! Transactional Android HTTP proxy setup. No desktop proxy server is started.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
const KEYS: [&str; 5] = [
    "global_http_proxy_host",
    "global_http_proxy_port",
    "global_http_proxy_exclusion_list",
    "global_proxy_pac_url",
    "http_proxy",
];
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub serial: String,
    pub host: String,
    pub port: u16,
    pub previous: Vec<String>,
    pub reverse_owned: bool,
    pub installed: bool,
}
pub fn validate(host: &str, port: u16) -> Result<()> {
    ensure!(port > 0, "Port must be between 1 and 65535");
    let valid = host == "::1"
        || (!host.is_empty()
            && host.len() <= 253
            && host.split('.').all(|part| {
                !part.is_empty()
                    && part.len() <= 63
                    && part.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && part.ends_with(|c: char| c.is_ascii_alphanumeric())
                    && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            }));
    ensure!(
        valid,
        "Enter a hostname or IPv4 address without scheme or port (IPv6 loopback ::1 is also supported)"
    );
    Ok(())
}
pub fn journal(serial: &str) -> Result<PathBuf> {
    let root = dirs::data_local_dir().context("Cannot locate application data directory")?;
    Ok(root
        .join("f1tool/device-proxy")
        .join(format!("{:x}.json", Sha256::digest(serial.as_bytes()))))
}
fn run(adb: &Path, serial: &str, args: &[&str], cancel: &AtomicBool) -> Result<String> {
    let mut all = vec!["-s".to_owned(), serial.to_owned()];
    all.extend(args.iter().map(|s| s.to_string()));
    let bytes = crate::device::output(adb, &all, cancel)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}
fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}
pub fn start(serial: Option<&str>, host: &str, port: u16, cancel: &AtomicBool) -> Result<State> {
    validate(host, port)?;
    let serial = crate::device::connected_serial_for(serial, cancel)?;
    start_at(
        &crate::device::adb_path(),
        &journal(&serial)?,
        &serial,
        host,
        port,
        cancel,
    )
}
pub fn stop(serial: Option<&str>, cancel: &AtomicBool) -> Result<State> {
    let serial = crate::device::connected_serial_for(serial, cancel)?;
    stop_at(
        &crate::device::adb_path(),
        &journal(&serial)?,
        &serial,
        cancel,
    )
}
pub fn status(serial: Option<&str>, cancel: &AtomicBool) -> Result<Option<State>> {
    let serial = crate::device::connected_serial_for(serial, cancel)?;
    let path = journal(&serial)?;
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
}
fn start_at(
    adb: &Path,
    path: &Path,
    serial: &str,
    host: &str,
    port: u16,
    cancel: &AtomicBool,
) -> Result<State> {
    let _lock = crate::locking::Guard::acquire(&path.with_extension("transaction.lock"))?;
    ensure!(
        !path.exists(),
        "F1 already manages a proxy for {serial}; stop it before starting another"
    );
    let mut state = State {
        serial: serial.into(),
        host: host.into(),
        port,
        previous: vec![],
        reverse_owned: false,
        installed: false,
    };
    for key in KEYS {
        state.previous.push(run(
            adb,
            serial,
            &["shell", "settings", "get", "global", key],
            cancel,
        )?);
    }
    ensure!(
        [2, 3]
            .iter()
            .all(|&index| matches!(state.previous[index].as_str(), "null" | "")),
        "Existing global PAC/exclusion proxy cannot be safely restored through Android's shell API; remove that global proxy first"
    );
    let local = matches!(host, "localhost" | "127.0.0.1" | "::1");
    let socket = format!("tcp:{port}");
    if local {
        let mappings = run(adb, serial, &["reverse", "--list"], cancel)?;
        for line in mappings.lines() {
            let words: Vec<_> = line.split_whitespace().collect();
            if words.len() >= 3 && words[words.len() - 2] == socket {
                ensure!(
                    words[words.len() - 1] == socket,
                    "Existing ADB reverse for {socket} points somewhere else"
                );
                state.reverse_owned = false;
                crate::api::write_json(path, &state)?;
                return apply(adb, path, state, local, false, cancel);
            }
        }
    }
    crate::api::write_json(path, &state)?;
    apply(adb, path, state, local, local, cancel)
}
fn apply(
    adb: &Path,
    path: &Path,
    mut state: State,
    local: bool,
    add_reverse: bool,
    cancel: &AtomicBool,
) -> Result<State> {
    let result = (|| -> Result<()> {
        if add_reverse {
            let socket = format!("tcp:{}", state.port);
            run(
                adb,
                &state.serial,
                &["reverse", "--no-rebind", &socket, &socket],
                cancel,
            )?;
            state.reverse_owned = true;
            crate::api::write_json(path, &state)?;
        }
        let host = if local { "127.0.0.1" } else { &state.host };
        let port = state.port.to_string();
        let value = endpoint(host, state.port);
        for (key, value) in KEYS.into_iter().zip([host, &port, "", "", &value]) {
            run(
                adb,
                &state.serial,
                &[
                    "shell",
                    "settings",
                    "put",
                    "global",
                    key,
                    &crate::device::quote(value),
                ],
                cancel,
            )?;
        }
        state.installed = true;
        crate::api::write_json(path, &state)?;
        Ok(())
    })();
    if let Err(error) = result {
        let cleanup = restore(adb, path, &state, &AtomicBool::new(false));
        return match cleanup {
            Ok(()) => Err(error),
            Err(e) => Err(error.context(format!(
                "Proxy rollback failed: {e:#}. Retry dynamic proxy stop for {}",
                state.serial
            ))),
        };
    }
    Ok(state)
}
fn stop_at(adb: &Path, path: &Path, serial: &str, cancel: &AtomicBool) -> Result<State> {
    let _lock = crate::locking::Guard::acquire(&path.with_extension("transaction.lock"))?;
    let state: State =
        serde_json::from_slice(&fs::read(path).context("No F1 proxy to restore on this device")?)?;
    ensure!(
        state.serial == serial,
        "Proxy recovery record belongs to a different device"
    );
    ensure!(
        state.previous.len() == KEYS.len(),
        "Invalid proxy recovery record"
    );
    if state.installed {
        let current = run(
            adb,
            &state.serial,
            &["shell", "settings", "get", "global", "http_proxy"],
            cancel,
        )?;
        let host = if matches!(state.host.as_str(), "localhost" | "127.0.0.1" | "::1") {
            "127.0.0.1"
        } else {
            &state.host
        };
        if current != endpoint(host, state.port) {
            bail!(
                "Device proxy changed outside F1; recovery record retained at {}",
                path.display()
            );
        }
    }
    restore(adb, path, &state, &AtomicBool::new(false))?;
    Ok(state)
}
fn restore(adb: &Path, path: &Path, state: &State, cancel: &AtomicBool) -> Result<()> {
    // A partially completed restoration is retryable. Its legacy endpoint may
    // already be restored, so it must no longer be checked as an active session.
    let mut recovering = state.clone();
    recovering.installed = false;
    crate::api::write_json(path, &recovering)?;
    // Deleting http_proxy alone does not clear Android's in-memory proxy. Apply
    // an explicit disabled/previous endpoint before restoring the exact keys.
    let previous = if !matches!(state.previous[4].as_str(), "null" | "") {
        state.previous[4].clone()
    } else if !matches!(state.previous[0].as_str(), "null" | "") {
        format!("{}:{}", state.previous[0], state.previous[1])
    } else {
        ":0".into()
    };
    run(
        adb,
        &state.serial,
        &[
            "shell",
            "settings",
            "put",
            "global",
            "http_proxy",
            &crate::device::quote(&previous),
        ],
        cancel,
    )?;
    // Wait for the settings observer before restoring the persisted snapshot.
    let expected_host = previous.split(':').next().unwrap_or("");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let host = run(
            adb,
            &state.serial,
            &[
                "shell",
                "settings",
                "get",
                "global",
                "global_http_proxy_host",
            ],
            cancel,
        )?;
        if host == expected_host || (expected_host.is_empty() && host == "null") {
            break;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "Android did not apply proxy restoration; recovery record retained"
        );
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    for (key, value) in KEYS.into_iter().zip(&state.previous) {
        if value == "null" {
            run(
                adb,
                &state.serial,
                &["shell", "settings", "delete", "global", key],
                cancel,
            )?;
        } else {
            run(
                adb,
                &state.serial,
                &[
                    "shell",
                    "settings",
                    "put",
                    "global",
                    key,
                    &crate::device::quote(value),
                ],
                cancel,
            )?;
        }
    }
    if state.reverse_owned {
        let socket = format!("tcp:{}", state.port);
        let mappings = run(adb, &state.serial, &["reverse", "--list"], cancel)?;
        if mappings.lines().any(|s| {
            let v: Vec<_> = s.split_whitespace().collect();
            v.len() >= 3 && v[v.len() - 2] == socket && v[v.len() - 1] == socket
        }) {
            run(
                adb,
                &state.serial,
                &["reverse", "--remove", &socket],
                cancel,
            )?;
        }
    }
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let adb = dir.path().join("adb.py");
        let state = dir.path().join("device.json");
        let journal = dir.path().join("proxy.json");
        fs::write(&adb, include_str!("../../tests/fixtures/dynamic_adb.py")).unwrap();
        fs::set_permissions(&adb, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(&state, r#"{"settings":{},"reverse":{}}"#).unwrap();
        (dir, adb, state, journal)
    }
    fn data(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }
    #[test]
    fn loopback_restore_and_rollback() {
        let (_dir, adb, state, journal) = fixture();
        let cancel = AtomicBool::new(false);
        let running = start_at(&adb, &journal, "fixture", "127.0.0.1", 8080, &cancel).unwrap();
        assert!(running.reverse_owned);
        assert_eq!(data(&state)["settings"]["http_proxy"], "127.0.0.1:8080");
        assert!(start_at(&adb, &journal, "fixture", "127.0.0.1", 8081, &cancel).is_err());
        stop_at(&adb, &journal, "fixture", &cancel).unwrap();
        assert!(!journal.exists());
        assert_eq!(data(&state)["settings"], serde_json::json!({}));
        assert_eq!(data(&state)["reverse"], serde_json::json!({}));
        let mut value = data(&state);
        value["fail"] = serde_json::json!("global_http_proxy_port");
        fs::write(&state, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(start_at(&adb, &journal, "fixture", "127.0.0.1", 8080, &cancel).is_err());
        assert!(!journal.exists());
        assert_eq!(data(&state)["settings"], serde_json::json!({}));
        assert_eq!(data(&state)["reverse"], serde_json::json!({}));
    }
    #[test]
    fn preserves_existing_proxy_and_reverse_and_refuses_external_changes() {
        let (_dir, adb, state, journal) = fixture();
        let cancel = AtomicBool::new(false);
        fs::write(&state,r#"{"settings":{"http_proxy":"old.proxy:8888","global_http_proxy_host":"old.proxy","global_http_proxy_port":"8888"},"reverse":{"tcp:8080":"tcp:8080"}}"#).unwrap();
        let before = data(&state);
        let running = start_at(&adb, &journal, "fixture", "localhost", 8080, &cancel).unwrap();
        assert!(!running.reverse_owned);
        let mut changed = data(&state);
        changed["settings"]["http_proxy"] = serde_json::json!("other:9000");
        fs::write(&state, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(stop_at(&adb, &journal, "fixture", &cancel).is_err());
        assert!(journal.exists());
        changed["settings"]["http_proxy"] = serde_json::json!("127.0.0.1:8080");
        fs::write(&state, serde_json::to_vec(&changed).unwrap()).unwrap();
        changed["fail"] = serde_json::json!("global_http_proxy_port");
        fs::write(&state, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(stop_at(&adb, &journal, "fixture", &cancel).is_err());
        assert_eq!(data(&journal)["installed"], false);
        stop_at(&adb, &journal, "fixture", &cancel).unwrap();
        assert_eq!(data(&state)["settings"], before["settings"]);
        assert_eq!(data(&state)["reverse"], before["reverse"]);
    }
    #[test]
    fn validates_endpoint() {
        for host in [
            "",
            "https://proxy",
            "host:8080",
            "bad host",
            "-host",
            "host..com",
            "2001:db8::1",
        ] {
            assert!(validate(host, 8080).is_err(), "{host}");
        }
        for host in [
            "localhost",
            "127.0.0.1",
            "192.168.1.5",
            "burp.example",
            "::1",
        ] {
            validate(host, 8080).unwrap();
        }
        assert!(validate("localhost", 0).is_err());
    }
}
