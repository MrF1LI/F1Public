//! Semantic aliases backed by JADX code-data. No source text substitution occurs here.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const STATE: &str = ".f1-renames";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameRequest {
    pub file: PathBuf,
    /// 1-based Unicode character coordinates in the displayed source.
    pub line: usize,
    pub column: usize,
    pub source_hash: String,
    /// An empty name resets this symbol's user alias.
    pub new_name: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Symbol {
    pub line: usize,
    pub column: usize,
    pub name: String,
    pub kind: String,
    pub full_name: String,
    pub renamable: bool,
    pub target: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Symbols {
    pub file: PathBuf,
    pub source_hash: String,
    pub jadx_version: String,
    pub symbols: Vec<Symbol>,
    pub methods: Vec<MethodContext>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MethodContext {
    pub target: Value,
    pub code: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Class {
    pub name: String,
    pub file: PathBuf,
    pub dependencies: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Graph {
    pub jadx_version: String,
    pub apk_hash: String,
    pub classes: Vec<Class>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Change {
    pub file: PathBuf,
    pub source_hash: String,
    pub new_name: String,
    pub symbol: Option<Symbol>,
    pub paths: BTreeMap<PathBuf, PathBuf>,
    pub jadx_version: String,
    pub errors: usize,
    pub warnings: Vec<String>,
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    version: u32,
    jadx_version: String,
    apk_hash: String,
    renames: Vec<Value>,
    #[serde(default)]
    classes: BTreeMap<String, PathBuf>,
}
fn state(root: &Path) -> Result<State> {
    let path = root.join(STATE).join("renames.json");
    if !path.exists() {
        return Ok(State {
            version: 1,
            ..Default::default()
        });
    }
    ensure!(
        fs::symlink_metadata(root.join(STATE))?.is_dir(),
        "Rename metadata must be a real directory"
    );
    ensure!(
        fs::symlink_metadata(&path)?.is_file() && fs::metadata(&path)?.len() <= 4 * 1024 * 1024,
        "Invalid rename metadata"
    );
    let state: State = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        state.version == 1 && state.renames.len() <= 10000,
        "Unsupported rename metadata"
    );
    Ok(state)
}
pub fn list(root: &Path) -> Result<Vec<Value>> {
    Ok(state(root)?.renames)
}
pub fn has_state(root: &Path) -> bool {
    root.join(STATE).join("renames.json").is_file()
}
pub fn class_file(root: &Path, name: &str) -> Option<PathBuf> {
    let state = state(root).ok()?;
    state
        .classes
        .get(name)
        .cloned()
        .filter(|p| safe_relative(p))
}
fn safe_relative(p: &Path) -> bool {
    !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}
fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "JADX rename cancelled");
    Ok(())
}
fn sha(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut input = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub fn graph(apk: &Path, root: &Path, cancel: &AtomicBool) -> Result<Graph> {
    let _guard =
        crate::locking::Guard::acquire_cancellable(&root.join(".f1-analysis.lock"), cancel)?;
    let saved = state(root)?;
    let hash = sha(apk)?;
    ensure!(
        saved.apk_hash.is_empty() || saved.apk_hash == hash,
        "APK changed; rename metadata belongs to other bytecode"
    );
    let temp = tempfile::Builder::new()
        .prefix(".f1-jadx-")
        .tempdir_in(root)?;
    let result = invoke(temp.path(), &request(apk, &saved, "graph")?, cancel)?;
    ensure!(hash == sha(apk)?, "APK changed while indexing dependencies");
    Ok(Graph {
        jadx_version: result["jadx_version"].as_str().unwrap_or_default().into(),
        apk_hash: hash,
        classes: serde_json::from_value(result["classes"].clone())?,
    })
}
fn executable(name: &std::ffi::OsStr) -> Option<PathBuf> {
    if Path::new(name).components().count() > 1 {
        return fs::canonicalize(name).ok();
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .and_then(|p| fs::canonicalize(p).ok())
}
fn runtime() -> Result<(PathBuf, std::ffi::OsString)> {
    let classpath = if let Some(cp) = std::env::var_os("F1_JADX_CLASSPATH") {
        cp
    } else {
        let launcher = executable(&std::env::var_os("F1_JADX").unwrap_or_else(|| "jadx".into()))
            .context(
                "Cannot locate JADX; install JADX or set F1_JADX_CLASSPATH to its lib/* directory",
            )?;
        let mut candidates = Vec::new();
        for base in launcher.ancestors().skip(1).take(3) {
            candidates.push(base.join("lib"));
            candidates.push(base.join("libexec/lib"));
        }
        let lib=candidates.into_iter().find(|p|fs::read_dir(p).is_ok_and(|entries|entries.flatten().any(|e|e.file_name().to_string_lossy().starts_with("jadx") && e.path().extension().is_some_and(|v|v=="jar")))).context("Cannot locate JADX jars; set F1_JADX_CLASSPATH=/path/to/jadx/lib/* (JADX 1.5.6 API)")?;
        lib.join("*").into_os_string()
    };
    let java = std::env::var_os("F1_JAVA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("JAVA_HOME").map(|p| PathBuf::from(p).join("bin/java")))
        .or_else(|| {
            [
                "/opt/homebrew/opt/openjdk/bin/java",
                "/usr/local/opt/openjdk/bin/java",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("java"));
    Ok((java, classpath))
}
fn invoke(temp: &Path, request: &Value, cancel: &AtomicBool) -> Result<Value> {
    check(cancel)?;
    let (java, cp) = runtime()?;
    fs::write(
        temp.join("F1Jadx.java"),
        include_str!("../assets/jadx/F1Jadx.java"),
    )?;
    fs::write(temp.join("request.json"), serde_json::to_vec(request)?)?;
    let log = fs::File::create(temp.join("jadx.log"))?;
    let mut cmd = Command::new(java);
    cmd.args(["--class-path"])
        .arg(cp)
        .arg(temp.join("F1Jadx.java"))
        .arg(temp.join("request.json"))
        .arg(temp.join("result.json"))
        .arg(temp.join("output"))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child=crate::analysis::JadxChild(cmd.spawn().context("Cannot start JADX symbol adapter; a JDK (17+) is required. Set F1_JAVA if Java is not on PATH")?);
    let start = Instant::now();
    let status = loop {
        check(cancel)?;
        ensure!(
            start.elapsed() < Duration::from_secs(900),
            "JADX symbol operation exceeded 15 minutes"
        );
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    let response = fs::read(temp.join("result.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if !status.success() || response.as_ref().is_some_and(|v| v.get("error").is_some()) {
        if let Some(error) = response.as_ref().and_then(|v| v["error"].as_str()) {
            bail!("JADX: {error}");
        }
        let bytes = fs::read(temp.join("jadx.log")).unwrap_or_default();
        let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(6000)..]);
        bail!(
            "JADX symbol adapter failed. Use JADX 1.5.6+ and a compatible JDK, or set F1_JADX_CLASSPATH / F1_JAVA.\n{tail}"
        );
    }
    response.context("JADX symbol adapter did not return a result")
}
fn request(apk: &Path, state: &State, operation: &str) -> Result<Value> {
    Ok(
        json!({"apk":fs::canonicalize(apk)?,"apk_hash":sha(apk)?,"renames":state.renames,"operation":operation}),
    )
}
fn source_request(
    root: &Path,
    apk: &Path,
    file: &Path,
    operation: &str,
) -> Result<(Value, crate::source::File)> {
    let source = crate::source::read(root, file)?;
    let relative = source
        .path
        .strip_prefix(fs::canonicalize(root)?)?
        .to_path_buf();
    ensure!(
        relative.starts_with("sources") && relative.extension().is_some_and(|e| e == "java"),
        "JADX symbol operations require a decompiled Java file"
    );
    let saved = state(root)?;
    ensure!(
        saved.apk_hash.is_empty() || saved.apk_hash == sha(apk)?,
        "APK changed; rename mappings belong to different bytecode"
    );
    let mut req = request(apk, &saved, operation)?;
    req["file"] = json!(relative);
    req["expected_code"] = json!(source.code.join("\n"));
    Ok((req, source))
}
pub(crate) fn inspect_cursor(
    apk: &Path,
    root: &Path,
    input: &crate::definitions::Request,
    operation: &str,
    cancel: &AtomicBool,
) -> Result<Value> {
    ensure!(
        input.line > 0 && input.column > 0,
        "Line and column are 1-based"
    );
    let _guard =
        crate::locking::Guard::acquire_cancellable(&root.join(".f1-analysis.lock"), cancel)?;
    let (mut req, source) = source_request(root, apk, &input.file, operation)?;
    ensure!(
        source.source_hash() == input.source_hash,
        "Source changed; reload it before resolving this symbol"
    );
    req["line"] = json!(input.line);
    req["column"] = json!(input.column);
    let temp = tempfile::Builder::new()
        .prefix(".f1-jadx-")
        .tempdir_in(root)?;
    let result = invoke(temp.path(), &req, cancel)?;
    ensure!(
        req["apk_hash"].as_str() == Some(sha(apk)?.as_str()),
        "APK changed while JADX was resolving the symbol"
    );
    ensure!(
        crate::source::read(root, &input.file)?.source_hash() == input.source_hash,
        "Source changed while JADX was resolving the symbol"
    );
    Ok(result)
}
pub fn symbols(apk: &Path, root: &Path, file: &Path, cancel: &AtomicBool) -> Result<Symbols> {
    let _guard =
        crate::locking::Guard::acquire_cancellable(&root.join(".f1-analysis.lock"), cancel)?;
    let (req, source) = source_request(root, apk, file, "symbols")?;
    let temp = tempfile::Builder::new()
        .prefix(".f1-jadx-")
        .tempdir_in(root)?;
    let result = invoke(temp.path(), &req, cancel)?;
    ensure!(
        req["apk_hash"].as_str() == Some(sha(apk)?.as_str()),
        "APK changed while JADX was running; retry with the original bytecode"
    );
    Ok(Symbols {
        file: source.path.strip_prefix(fs::canonicalize(root)?)?.into(),
        source_hash: source.source_hash(),
        jadx_version: result["jadx_version"].as_str().unwrap_or_default().into(),
        symbols: serde_json::from_value(result["symbols"].clone())?,
        methods: serde_json::from_value(result["methods"].clone())?,
    })
}
fn snapshot(root: &Path, cancel: &AtomicBool) -> Result<BTreeMap<PathBuf, String>> {
    fn walk(
        base: &Path,
        dir: &Path,
        out: &mut BTreeMap<PathBuf, String>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        ensure!(
            dir.strip_prefix(base)?.components().count() <= 64,
            "Source tree is too deep"
        );
        for entry in fs::read_dir(dir)? {
            check(cancel)?;
            let entry = entry?;
            let kind = entry.file_type()?;
            ensure!(
                !kind.is_symlink(),
                "Source tree contains a symlink; refusing to replace it"
            );
            if kind.is_dir() {
                walk(base, &entry.path(), out, cancel)?;
            } else {
                ensure!(
                    kind.is_file() && out.len() < 100000,
                    "Source tree limit exceeded"
                );
                out.insert(entry.path().strip_prefix(base)?.into(), sha(&entry.path())?);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    if root.exists() {
        ensure!(
            fs::symlink_metadata(root)?.is_dir(),
            "Source tree must be a real directory"
        );
        walk(root, root, &mut out, cancel)?;
    }
    Ok(out)
}
fn stage_metadata(apk: &Path, root: &Path, temp: &Path, result: &Value) -> Result<PathBuf> {
    let previous = state(root)?;
    let saved = State {
        version: 1,
        jadx_version: result["jadx_version"]
            .as_str()
            .context("Missing JADX version")?
            .into(),
        apk_hash: sha(apk)?,
        renames: serde_json::from_value(result["renames"].clone())?,
        classes: serde_json::from_value(result["classes"].clone())?,
    };
    ensure!(
        previous.jadx_version.is_empty() || previous.jadx_version == saved.jadx_version,
        "JADX version changed; use the original version before editing persisted aliases"
    );
    let metadata = temp.join("metadata");
    fs::create_dir(&metadata)?;
    fs::write(
        metadata.join("renames.json"),
        serde_json::to_vec_pretty(&saved)?,
    )?;
    Ok(metadata)
}
/// Caller holds the shared analysis lock. Generate in isolation; retain old sources on any failure.
fn commit(
    apk: &Path,
    root: &Path,
    temp: &Path,
    result: &Value,
    old: &BTreeMap<PathBuf, String>,
    cancel: &AtomicBool,
) -> Result<()> {
    ensure!(
        snapshot(&root.join("sources"), cancel)? == *old,
        "Source files changed while JADX was running; retry"
    );
    let sources = temp.join("output/after/sources");
    ensure!(sources.is_dir(), "JADX did not produce a source tree");
    let _ = snapshot(&sources, cancel)?;
    let metadata = stage_metadata(apk, root, temp, result)?;
    let old_sources = temp.join("old-sources");
    let old_state = temp.join("old-state");
    let had_sources = root.join("sources").exists();
    let had_state = root.join(STATE).exists();
    if had_state {
        ensure!(
            fs::symlink_metadata(root.join(STATE))?.is_dir(),
            "Rename metadata must be a real directory"
        );
    }
    check(cancel)?;
    if had_sources {
        fs::rename(root.join("sources"), &old_sources)?;
    }
    if let Err(e) = fs::rename(&sources, root.join("sources")) {
        if had_sources {
            fs::rename(&old_sources, root.join("sources"))?;
        }
        return Err(e.into());
    }
    let update = (|| -> Result<()> {
        if had_state {
            fs::rename(root.join(STATE), &old_state)?;
        }
        fs::rename(&metadata, root.join(STATE))?;
        Ok(())
    })();
    if let Err(e) = update {
        fs::rename(root.join("sources"), &sources)?;
        if had_sources {
            fs::rename(&old_sources, root.join("sources"))?;
        }
        if old_state.exists() {
            fs::rename(&old_state, root.join(STATE))?;
        }
        return Err(e);
    }
    Ok(())
}
/// A rename replaces only files whose symbol owners/users JADX identified.
/// Unrelated decompiler output (including partial/error output and user edits) stays intact.
fn commit_rename(
    apk: &Path,
    root: &Path,
    temp: &Path,
    result: &Value,
    original: &BTreeMap<PathBuf, String>,
    cancel: &AtomicBool,
) -> Result<()> {
    let changes: BTreeMap<PathBuf, PathBuf> = serde_json::from_value(result["changes"].clone())?;
    ensure!(
        !changes.is_empty(),
        "JADX did not return any affected sources"
    );
    let source_path = |file: &Path| -> Result<PathBuf> {
        ensure!(
            safe_relative(file)
                && file.starts_with("sources")
                && file.extension().is_some_and(|v| v == "java"),
            "Invalid affected source path"
        );
        let path = root.join(file);
        let mut ancestor = Some(path.as_path());
        while let Some(p) = ancestor {
            if p.exists() {
                ensure!(
                    !fs::symlink_metadata(p)?.file_type().is_symlink(),
                    "Source path contains a symlink: {}",
                    file.display()
                );
            }
            if p == root {
                break;
            }
            ancestor = p.parent();
        }
        Ok(path)
    };
    let before = temp.join("output/before");
    let after = temp.join("output/after");
    let mut touched = std::collections::BTreeSet::new();
    let mut destinations = std::collections::BTreeSet::new();
    for (old, new) in &changes {
        check(cancel)?;
        let path = source_path(old)?;
        source_path(new)?;
        let relative = old.strip_prefix("sources")?;
        let initial = original.get(relative);
        let current = if path.exists() {
            Some(sha(&path)?)
        } else {
            None
        };
        ensure!(
            current.as_ref() == initial,
            "Affected source changed while JADX was running: {}",
            old.display()
        );
        if path.exists() {
            let actual = crate::source::read(root, old)?;
            let generated = crate::source::read(&before, old)?;
            ensure!(
                actual.code == generated.code,
                "Affected source differs from JADX output: {}. Preserve its edits before re-decompiling this class.",
                old.display()
            );
        }
        ensure!(
            after.join(new).is_file(),
            "JADX did not generate affected source: {}",
            new.display()
        );
        ensure!(
            destinations.insert(new.clone()),
            "JADX produced conflicting source destinations"
        );
        touched.insert(old.clone());
        touched.insert(new.clone());
    }
    for new in changes.values() {
        ensure!(
            changes.contains_key(new) || !root.join(new).exists(),
            "Rename destination already exists: {}",
            new.display()
        );
    }
    let metadata = stage_metadata(apk, root, temp, result)?;
    let backup = temp.join("original-files");
    fs::create_dir(&backup)?;
    let old_state = temp.join("old-state");
    if root.join(STATE).exists() {
        ensure!(
            fs::symlink_metadata(root.join(STATE))?.is_dir(),
            "Rename metadata must be a real directory"
        );
    }
    let mut originals = Vec::new();
    let mut installed = Vec::new();
    let mut state_installed = false;
    check(cancel)?;
    let update = (|| -> Result<()> {
        for file in &touched {
            let from = root.join(file);
            if from.exists() {
                let to = backup.join(file);
                fs::create_dir_all(to.parent().unwrap())?;
                fs::rename(from, to)?;
                originals.push(file.clone());
            }
        }
        for file in changes.values() {
            let to = root.join(file);
            fs::create_dir_all(to.parent().unwrap())?;
            fs::rename(after.join(file), to)?;
            installed.push(file.clone());
        }
        if root.join(STATE).exists() {
            fs::rename(root.join(STATE), &old_state)?;
        }
        fs::rename(metadata, root.join(STATE))?;
        state_installed = true;
        Ok(())
    })();
    if let Err(error) = update {
        // Keep recovery files if rollback itself fails; never drop the only originals.
        let rollback = (|| -> Result<()> {
            if state_installed {
                fs::remove_dir_all(root.join(STATE))?;
            }
            if old_state.exists() {
                fs::rename(&old_state, root.join(STATE))?;
            }
            for file in installed.iter().rev() {
                fs::remove_file(root.join(file))?;
            }
            for file in originals.iter().rev() {
                fs::rename(backup.join(file), root.join(file))?;
            }
            Ok(())
        })();
        if let Err(rollback) = rollback {
            let recovery = root.join(format!(".f1-rename-recovery-{}", std::process::id()));
            fs::rename(temp, &recovery).context("Cannot retain rename recovery files")?;
            bail!(
                "Rename failed: {error:#}; rollback needs attention: {rollback:#}. Original source recovery: {}",
                recovery.display()
            );
        }
        return Err(error);
    }
    Ok(())
}
pub fn rename(
    apk: &Path,
    root: &Path,
    input: &RenameRequest,
    cancel: &AtomicBool,
) -> Result<Change> {
    ensure!(
        input.line > 0 && input.column > 0 && input.new_name.chars().count() <= 128,
        "Invalid rename coordinates or name length"
    );
    let _guard =
        crate::locking::Guard::acquire_cancellable(&root.join(".f1-analysis.lock"), cancel)?;
    let (mut req, source) = source_request(root, apk, &input.file, "rename")?;
    ensure!(
        source.source_hash() == input.source_hash,
        "Source changed; read it again before renaming"
    );
    req["line"] = json!(input.line);
    req["column"] = json!(input.column);
    req["new_name"] = json!(input.new_name);
    let before = snapshot(&root.join("sources"), cancel)?;
    let temp = tempfile::Builder::new()
        .prefix(".f1-jadx-")
        .tempdir_in(root)?;
    let result = invoke(temp.path(), &req, cancel)?;
    ensure!(
        req["apk_hash"].as_str() == Some(sha(apk)?.as_str()),
        "APK changed while JADX was running; rename was not applied"
    );
    let paths: BTreeMap<PathBuf, PathBuf> = serde_json::from_value(result["paths"].clone())?;
    let session = crate::editor_session::load(root);
    commit_rename(apk, root, temp.path(), &result, &before, cancel)?;
    let mut warnings = Vec::new();
    if let Err(e) = crate::annotations::remap_files(root, &paths) {
        warnings.push(format!(
            "Alias saved; annotation paths need attention: {e:#}"
        ));
    }
    let remap = (|| -> Result<()> {
        let mut session = session?;
        for buffer in &mut session.buffers {
            if let Some(new) = paths.get(&buffer.file) {
                buffer.file = new.clone();
            }
        }
        if let Some(active) = &mut session.active
            && let Some(new) = paths.get(active)
        {
            *active = new.clone();
        }
        crate::editor_session::save_checked(
            root,
            &session.buffers,
            session.active,
            session.fingerprint.as_deref(),
        )?;
        Ok(())
    })();
    if let Err(e) = remap {
        warnings.push(format!(
            "Alias saved; open-file state was not updated: {e:#}"
        ));
    }
    let relative = source
        .path
        .strip_prefix(fs::canonicalize(root)?)?
        .to_path_buf();
    let file = paths.get(&relative).unwrap_or(&relative).clone();
    let hash = crate::source::read(root, &file)?.source_hash();
    Ok(Change {
        file,
        source_hash: hash,
        new_name: input.new_name.clone(),
        symbol: serde_json::from_value(result["symbol"].clone())?,
        paths,
        jadx_version: result["jadx_version"].as_str().unwrap_or_default().into(),
        errors: result["errors"].as_u64().unwrap_or_default() as usize,
        warnings,
    })
}
/// Caller holds the shared analysis lock. Resources remain untouched.
pub(crate) fn regenerate_locked(apk: &Path, root: &Path, cancel: &AtomicBool) -> Result<()> {
    let saved = state(root)?;
    ensure!(
        saved.apk_hash == sha(apk)?,
        "APK changed; persisted rename mappings require the original bytecode"
    );
    let old = snapshot(&root.join("sources"), cancel)?;
    let temp = tempfile::Builder::new()
        .prefix(".f1-jadx-")
        .tempdir_in(root)?;
    let req = request(apk, &saved, "generate")?;
    let result = invoke(temp.path(), &req, cancel)?;
    ensure!(
        req["apk_hash"].as_str() == Some(sha(apk)?.as_str()),
        "APK changed while JADX was running; sources were not replaced"
    );
    commit(apk, root, temp.path(), &result, &old, cancel)?;
    fs::write(root.join("status.txt"), "complete")?;
    Ok(())
}
