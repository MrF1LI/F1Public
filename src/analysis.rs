use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppInfo {
    #[serde(rename = "appIcon")]
    pub app_icon: Option<String>,
    pub name: String,
    pub package: String,
    pub launcher: Option<String>,
    pub version: String,
    #[serde(rename = "minSDK")]
    pub min_sdk: Option<String>,
    #[serde(rename = "targetSDK")]
    pub target_sdk: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FileInfo {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    #[serde(rename = "MD5")]
    pub md5: String,
    #[serde(rename = "SHA-1")]
    pub sha1: String,
    #[serde(rename = "SHA-256")]
    pub sha256: String,
}
fn attribute(line: &str, key: &str) -> Option<String> {
    line.split_once(&format!("{key}='"))
        .and_then(|(_, rest)| rest.split_once('\'').map(|(v, _)| v.to_owned()))
}
pub fn parse_badging(text: &str) -> Result<AppInfo> {
    let mut info = AppInfo::default();
    for line in text.lines() {
        if line.starts_with("package:") {
            info.package = attribute(line, "name").unwrap_or_default();
            info.version = attribute(line, "versionName").unwrap_or_default();
        } else if line.starts_with("application:") {
            info.name = attribute(line, "label").unwrap_or_default();
            info.app_icon = attribute(line, "icon").filter(|s| !s.is_empty());
        } else if line.starts_with("application-label:") && info.name.is_empty() {
            info.name = line
                .trim_start_matches("application-label:")
                .trim_matches('\'')
                .into();
        } else if line.starts_with("launchable-activity:") {
            info.launcher = attribute(line, "name");
        } else if let Some(value) = line
            .strip_prefix("sdkVersion:")
            .or_else(|| line.strip_prefix("minSdkVersion:"))
        {
            info.min_sdk = Some(value.trim_matches('\'').into());
        } else if let Some(value) = line.strip_prefix("targetSdkVersion:") {
            info.target_sdk = Some(value.trim_matches('\'').into());
        }
    }
    if info.package.is_empty()
        || !info
            .package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
        || info.package == "."
        || info.package == ".."
    {
        bail!("APK has no valid Android package name");
    }
    if info.name.is_empty() {
        info.name = info.package.clone();
    }
    Ok(info)
}
pub fn aapt2() -> PathBuf {
    if let Some(path) = std::env::var_os("F1_AAPT2") {
        return path.into();
    }
    let mut roots: Vec<PathBuf> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    if let Some(home) = dirs::home_dir() {
        roots.extend([home.join("Library/Android/sdk"), home.join("Android/Sdk")]);
    }
    for root in roots {
        if let Ok(entries) = fs::read_dir(root.join("build-tools")) {
            let mut candidates: Vec<_> = entries
                .flatten()
                .map(|e| e.path().join("aapt2"))
                .filter(|p| p.is_file())
                .collect();
            candidates.sort();
            if let Some(path) = candidates.pop() {
                return path;
            }
        }
    }
    "aapt2".into()
}
pub fn inspect(apk: &Path) -> Result<AppInfo> {
    let output = Command::new(aapt2())
        .args(["dump", "badging"])
        .arg(apk)
        .output()
        .context("Cannot run aapt2. Install Android SDK build-tools or set F1_AAPT2")?;
    if !output.status.success() {
        bail!(
            "aapt2 rejected APK: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    parse_badging(&String::from_utf8_lossy(&output.stdout))
}
pub fn file_info(apk: &Path, final_path: PathBuf, name: String) -> Result<FileInfo> {
    let mut file = fs::File::open(apk)?;
    let mut md5 = md5::Md5::new();
    let mut sha1 = sha1::Sha1::new();
    let mut sha256 = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut size = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        md5.update(&buffer[..n]);
        sha1.update(&buffer[..n]);
        sha256.update(&buffer[..n]);
    }
    Ok(FileInfo {
        name,
        path: final_path,
        size,
        md5: format!("{:x}", md5.finalize()),
        sha1: format!("{:x}", sha1.finalize()),
        sha256: format!("{:x}", sha256.finalize()),
    })
}
pub fn prepare(source: &Path, directory: &Path, final_dir: &Path, info: AppInfo) -> Result<String> {
    prepare_progress(source, directory, final_dir, info, &|_, _| {})
}
pub fn prepare_progress(
    source: &Path,
    directory: &Path,
    final_dir: &Path,
    mut info: AppInfo,
    progress: &dyn Fn(u8, &str),
) -> Result<String> {
    progress(10, "Copying APK and calculating hashes");
    for folder in ["Static", "Decompiler", "Dynamic", "Device"] {
        fs::create_dir_all(directory.join(folder))?;
    }
    let apk = directory.join("file.apk");
    fs::copy(source, &apk)?;
    let file = file_info(
        &apk,
        final_dir.join("file.apk"),
        source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
    )?;
    if let Some(icon) = &info.app_icon {
        let mut archive = zip::ZipArchive::new(fs::File::open(&apk)?)?;
        if let Ok(mut entry) = archive.by_name(icon)
            && entry.size() <= 8 * 1024 * 1024
        {
            let extension = Path::new(icon)
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or("bin");
            let relative = format!("Static/app-icon.{extension}");
            let mut output = fs::File::create(directory.join(&relative))?;
            std::io::copy(&mut entry, &mut output)?;
            info.app_icon = Some(relative);
        }
    }
    progress(35, "Saving application metadata");
    fs::write(
        directory.join("Static/app_info.json"),
        serde_json::to_vec_pretty(&info)?,
    )?;
    fs::write(
        directory.join("Static/file_info.json"),
        serde_json::to_vec_pretty(&file)?,
    )?;
    progress(40, "Decompiling with JADX");
    decompile_progress(
        &apk,
        &directory.join("Decompiler"),
        &std::sync::atomic::AtomicBool::new(false),
        &|percent| {
            progress(
                40 + (percent as u16 * 55 / 100) as u8,
                "Decompiling with JADX",
            )
        },
    )?;
    progress(100, "APK ready");
    Ok(info.package)
}
pub fn decompile(apk: &Path, output_dir: &Path) -> Result<()> {
    decompile_cancellable(apk, output_dir, &std::sync::atomic::AtomicBool::new(false))
}
pub fn decompile_cancellable(
    apk: &Path,
    output_dir: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    decompile_progress(apk, output_dir, cancel, &|_| {})
}
fn decompile_progress(
    apk: &Path,
    output_dir: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &dyn Fn(u8),
) -> Result<()> {
    use std::{sync::atomic::Ordering, time::Duration};
    let _lock =
        crate::locking::Guard::acquire_cancellable(&output_dir.join(".f1-analysis.lock"), cancel)?;
    if crate::renames::has_state(output_dir) {
        progress(0);
        crate::renames::regenerate_locked(apk, output_dir, cancel)?;
        if let Some(base) = output_dir.parent() {
            crate::webviews::analyze(base, cancel)?;
        }
        progress(100);
        return Ok(());
    }
    let log = fs::File::create(output_dir.join("jadx.log"))?;
    let mut command = Command::new(std::env::var_os("F1_JADX").unwrap_or_else(|| "jadx".into()));
    command
        .arg("-d")
        .arg(output_dir)
        .arg(apk)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut cancelled = false;
    let status = match command.spawn() {
        Ok(child) => {
            let mut child = JadxChild(child);
            let mut last = std::time::Instant::now();
            let mut percentage = 0;
            let progress_pattern = regex::Regex::new(r"(\d{1,3})%").unwrap();
            loop {
                if last.elapsed() > Duration::from_millis(500) {
                    use std::io::{Seek, SeekFrom};
                    if let Ok(mut log) = fs::File::open(output_dir.join("jadx.log")) {
                        let _ = log.seek(SeekFrom::End(-8192));
                        let mut text = String::new();
                        let _ = log.take(8192).read_to_string(&mut text);
                        for capture in progress_pattern.captures_iter(&text) {
                            if let Ok(value) = capture[1].parse::<u8>()
                                && value <= 100
                            {
                                percentage = percentage.max(value.min(99));
                            }
                        }
                        progress(percentage);
                    }
                    last = std::time::Instant::now();
                }
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    child.terminate();
                    break "JADX cancelled; partial output preserved. See jadx.log.".to_string();
                }
                if let Some(status) = child.0.try_wait()? {
                    break if status.success() {
                        "complete".to_string()
                    } else {
                        format!(
                            "JADX exited with {status}; partial output may be available. See jadx.log."
                        )
                    };
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        Err(error) => format!(
            "Cannot run JADX: {error}. Install jadx and a compatible Java runtime, then press r in Decompiler to retry."
        ),
    };
    let mut state = fs::File::create(output_dir.join("status.txt"))?;
    state.write_all(status.as_bytes())?;
    if cancelled {
        bail!("JADX cancelled");
    }
    if let Some(base) = output_dir.parent()
        && output_dir.join("resources/AndroidManifest.xml").is_file()
        && let Err(error) = crate::manifest::analyze(base)
    {
        let mut state = fs::OpenOptions::new()
            .append(true)
            .open(output_dir.join("status.txt"))?;
        writeln!(state, "\nStatic manifest analysis failed: {error:#}")?;
    }
    if let Some(base) = output_dir.parent() {
        crate::webviews::analyze(base, cancel)?;
    }
    Ok(())
}
// The process owns a separate group so wrapper scripts and their JVM children
// are stopped together. Keep the leader unreaped until the group is killed.
pub(crate) struct JadxChild(pub(crate) std::process::Child);
impl JadxChild {
    fn terminate(&mut self) {
        #[cfg(unix)]
        {
            let group = -(self.0.id() as libc::pid_t);
            // SAFETY: process_group(0) assigned this owned child's PID as PGID.
            unsafe {
                libc::kill(group, libc::SIGTERM);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            // The child has not been reaped, so its PID/PGID cannot be reused.
            unsafe {
                libc::kill(group, libc::SIGKILL);
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Drop for JadxChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            self.terminate();
        }
    }
}
/// A background task is owned by its frontend and cancels/joins on shutdown.
pub struct DecompileTask {
    pub apk: PathBuf,
    pub output: PathBuf,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    result: std::sync::mpsc::Receiver<Result<(), String>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl DecompileTask {
    pub fn start(apk: PathBuf, output: PathBuf) -> Self {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, result) = std::sync::mpsc::channel();
        let input = apk.clone();
        let dest = output.clone();
        let worker = std::thread::spawn(move || {
            let result = decompile_cancellable(&input, &dest, &stop).map_err(|e| format!("{e:#}"));
            let _ = tx.send(result);
        });
        Self {
            apk,
            output,
            cancel,
            result,
            worker: Some(worker),
        }
    }
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        match self.result.try_recv() {
            Ok(result) => {
                if let Some(worker) = self.worker.take() {
                    let _ = worker.join();
                }
                Some(result)
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("JADX worker stopped unexpectedly".into()))
            }
            Err(_) => None,
        }
    }
    pub fn shutdown(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Drop for DecompileTask {
    fn drop(&mut self) {
        self.shutdown();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn badging_and_hashes() {
        let info = parse_badging("package: name='com.test.app' versionCode='1' versionName='2.0'\nsdkVersion:'23'\ntargetSdkVersion:'35'\napplication: label='Test' icon='res/icon.png'\nlaunchable-activity: name='com.test.app.Main'").unwrap();
        assert_eq!(info.package, "com.test.app");
        assert_eq!(info.min_sdk.as_deref(), Some("23"));
        assert!(parse_badging("package: name='../escape'").is_err());
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test.apk");
        fs::write(&path, b"abc").unwrap();
        let file = file_info(&path, path.clone(), "test.apk".into()).unwrap();
        assert_eq!(file.md5, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(file.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            file.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[test]
    fn cancelling_while_waiting_for_another_analysis_lock_is_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("Decompiler");
        fs::create_dir_all(&output).unwrap();
        let _lock = crate::locking::Guard::acquire(&output.join(".f1-analysis.lock")).unwrap();
        let mut task = DecompileTask::start(temp.path().join("file.apk"), output.clone());
        let start = std::time::Instant::now();
        task.shutdown();
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        assert!(!output.join("jadx.log").exists());
    }
}
