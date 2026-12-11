//! Shared Frida Python environment discovery.
use anyhow::{Result, ensure};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
pub fn python(cancel: &AtomicBool) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("F1_FRIDA_PYTHON") {
        return Ok(path.into());
    }
    let mut candidates = vec![];
    if let Some(path) = std::env::var_os("PATH") {
        for folder in std::env::split_paths(&path) {
            let script = folder.join("frida");
            if let Ok(text) = std::fs::read_to_string(script)
                && let Some(line) = text.lines().next().and_then(|s| s.strip_prefix("#!"))
            {
                let words: Vec<_> = line.split_whitespace().collect();
                if let Some(word) = if words.first() == Some(&"/usr/bin/env") {
                    words.get(1)
                } else {
                    words.first()
                } {
                    candidates.push(PathBuf::from(word));
                }
            }
        }
    }
    candidates.extend([PathBuf::from("python3"), PathBuf::from("python")]);
    for candidate in candidates {
        ensure!(!cancel.load(Ordering::Relaxed), "Frida operation cancelled");
        let Ok(mut child) = Command::new(&candidate)
            .args(["-c", "import frida"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait()? {
                if status.success() {
                    return Ok(candidate);
                }
                break;
            }
            if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    anyhow::bail!(
        "Frida Python module not found. Install frida or set F1_FRIDA_PYTHON to an interpreter with frida"
    )
}
