//! Matched official Frida server releases and device lifecycle.
use super::*;
#[cfg(feature = "device-download")]
use serde::Deserialize;
use std::{fs, path::Path};
const SERVER: &str = "/data/local/tmp/frida-server";
const PIDFILE: &str = "/data/local/tmp/f1-frida-server.pid";
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub host_version: Option<String>,
    pub host_error: Option<String>,
    pub abi: String,
    pub server_version: Option<String>,
    pub running: bool,
}
pub fn host_version(cancel: &AtomicBool) -> Result<String> {
    let cli = std::env::var_os("F1_FRIDA")
        .map(PathBuf::from)
        .unwrap_or_else(|| "frida".into());
    let out = crate::device::process_output(
        &cli,
        &["--version".into()],
        cancel,
        Duration::from_secs(15),
        16384,
        "Frida CLI",
    )?;
    let version = String::from_utf8(out)?.trim().to_owned();
    validate_version(&version)?;
    Ok(version)
}
fn validate_version(version: &str) -> Result<()> {
    let parts: Vec<_> = version.split('.').collect();
    ensure!(
        parts.len() == 3
            && parts
                .iter()
                .all(|s| !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit())),
        "Invalid Frida CLI version: {version}"
    );
    Ok(())
}
pub fn architecture(abi: &str) -> Result<&'static str> {
    match abi {
        "arm64-v8a" => Ok("arm64"),
        "armeabi" | "armeabi-v7a" => Ok("arm"),
        "x86" => Ok("x86"),
        "x86_64" => Ok("x86_64"),
        _ => anyhow::bail!("Unsupported Android ABI: {abi}"),
    }
}
pub fn status(target: &Target, cancel: &AtomicBool) -> Result<Status> {
    let host = host_version(cancel);
    let abi = target.shell("getprop ro.product.cpu.abi", cancel)?;
    let server_version = target
        .shell(
            &format!("if [ -x {SERVER} ]; then {SERVER} --version; fi"),
            cancel,
        )?
        .lines()
        .last()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let running = !target
        .shell("pidof frida-server || true", cancel)?
        .trim()
        .is_empty();
    check(cancel)?;
    Ok(Status {
        host_version: host.as_ref().ok().cloned(),
        host_error: host.err().map(|e| e.to_string()),
        abi,
        server_version,
        running,
    })
}
fn validate_elf(bytes: &[u8], arch: &str) -> Result<()> {
    ensure!(
        bytes.len() >= 64 && &bytes[..4] == b"\x7fELF" && bytes[5] == 1,
        "Frida server is not a little-endian Android ELF binary"
    );
    let machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    let (class, expected) = match arch {
        "arm64" => (2, 183),
        "arm" => (1, 40),
        "x86" => (1, 3),
        "x86_64" => (2, 62),
        _ => anyhow::bail!("Unsupported Frida architecture"),
    };
    ensure!(
        bytes[4] == class && machine == expected,
        "Frida server ELF architecture does not match selected device"
    );
    Ok(())
}
pub fn install(
    target: &Target,
    local: Option<&Path>,
    cancel: &AtomicBool,
    notify: Observer<'_>,
) -> Result<String> {
    let version = host_version(cancel)
        .context("Install the host frida-tools CLI first (pipx install frida-tools)")?;
    let abi = target.shell("getprop ro.product.cpu.abi", cancel)?;
    let arch = architecture(&abi)?;
    ensure!(
        target
            .shell("pidof frida-server || true", cancel)?
            .is_empty(),
        "Stop the running Frida server before replacing it"
    );
    progress(
        notify,
        format!("Preparing Frida {version} for {arch}"),
        Some(0.05),
    );
    let temp = tempfile::tempdir()?;
    let server = temp.path().join("frida-server");
    if let Some(local) = local {
        ensure!(
            fs::metadata(local)?.len() <= 128 * 1024 * 1024,
            "Frida server exceeds 128 MiB"
        );
        fs::copy(local, &server)?;
    } else {
        let archive = temp.path().join("server.xz");
        download(&version, arch, &archive, cancel, notify)?;
        progress(notify, "Decompressing and validating server", Some(0.7));
        let bytes = crate::device::process_output(
            Path::new("xz"),
            &["-dc".into(), archive.to_string_lossy().into_owned()],
            cancel,
            Duration::from_secs(60),
            128 * 1024 * 1024,
            "xz (install xz to extract Frida releases)",
        )?;
        fs::write(&server, bytes)?;
    }
    validate_elf(&fs::read(&server)?, arch)?;
    let stage = target.stage(cancel)?;
    let result = (|| {
        progress(notify, "Uploading server to selected device", Some(0.8));
        let remote = format!("{stage}/frida-server");
        target.push(&server, &remote, cancel)?;
        target.shell(&format!("chmod 755 {}", quote(&remote)), cancel)?;
        let reported = target.shell(&format!("{} --version", quote(&remote)), cancel)?;
        ensure!(
            reported == version,
            "Downloaded server reports {reported}; host CLI requires {version}"
        );
        check(cancel)?;
        let root = target.root(cancel).ok();
        check(cancel)?;
        let commit = format!(
            "set -e; if pidof frida-server >/dev/null; then echo 'Frida server started during installation; stop it first' >&2; exit 1; fi; mv {} {SERVER}; chmod 755 {SERVER}",
            quote(&remote)
        );
        if let Some(root) = root {
            target.privileged(root, &commit, cancel, Duration::from_secs(15))?;
        } else {
            target.shell(&commit, cancel)?;
        }
        progress(notify, "Frida server installed", Some(1.0));
        Ok(format!(
            "Installed Frida {version} ({arch}) at {SERVER} on {}. Use Start server; root is required for instrumentation.",
            target.serial
        ))
    })();
    target.cleanup(&stage);
    result
}
pub fn start(target: &Target, cancel: &AtomicBool) -> Result<String> {
    let root = target.root(cancel)?;
    let status = status(target, cancel)?;
    ensure!(!status.running, "A Frida server is already running");
    ensure!(
        status.host_version.is_some() && status.host_version == status.server_version,
        "Device server version must match the host Frida CLI; install the matching server first"
    );
    let script = format!(
        "set -e; test -x {SERVER}; nohup {SERVER} -l 127.0.0.1:27042 >/data/local/tmp/f1-frida-server.log 2>&1 </dev/null &\npid=$!; echo \"$pid\" >{PIDFILE}; sleep 1; kill -0 \"$pid\"; echo \"Started Frida server PID $pid (device loopback only)\""
    );
    target.privileged(root, &script, cancel, Duration::from_secs(10))
}
pub fn stop(target: &Target, cancel: &AtomicBool) -> Result<String> {
    let root = target.root(cancel)?;
    let script = format!(
        "set -e; test -f {PIDFILE} || {{ echo 'No F1-managed server PID; stop unmanaged servers manually' >&2; exit 1; }}; pid=$(cat {PIDFILE}); case \"$pid\" in ''|*[!0-9]*) exit 1;; esac; if [ -e /proc/$pid/exe ]; then test \"$(readlink /proc/$pid/exe)\" = {SERVER} || {{ echo 'PID belongs to another executable; refusing to stop it' >&2; exit 1; }}; kill \"$pid\"; fi; rm -f {PIDFILE}; echo 'F1 Frida server stopped'"
    );
    target.privileged(root, &script, cancel, Duration::from_secs(10))
}
#[cfg(feature = "device-download")]
fn download(
    version: &str,
    arch: &str,
    path: &Path,
    cancel: &AtomicBool,
    notify: Observer<'_>,
) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(download_async(version, arch, path, cancel, notify))
}
#[cfg(not(feature = "device-download"))]
fn download(_: &str, _: &str, _: &Path, _: &AtomicBool, _: Observer<'_>) -> Result<()> {
    anyhow::bail!(
        "This build has no device-download feature; supply --server with an extracted matching server"
    )
}
#[cfg(feature = "device-download")]
#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}
#[cfg(feature = "device-download")]
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}
#[cfg(feature = "device-download")]
async fn download_async(
    version: &str,
    arch: &str,
    path: &Path,
    cancel: &AtomicBool,
    notify: Observer<'_>,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let client = reqwest::Client::builder()
        .user_agent("F1Tool/0.1 (Android Frida installer)")
        .timeout(Duration::from_secs(180))
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            let host = url.host_str().unwrap_or("");
            if attempt.previous().len() >= 5
                || url.scheme() != "https"
                || !(host == "github.com" || host.ends_with(".githubusercontent.com"))
            {
                attempt.error("Unexpected Frida download redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()?;
    let response = cancellable(
        client
            .get(format!(
                "https://api.github.com/repos/frida/frida/releases/tags/{version}"
            ))
            .send(),
        cancel,
    )
    .await??
    .error_for_status()?;
    let mut response = response;
    let mut metadata = Vec::new();
    while let Some(chunk) = cancellable(response.chunk(), cancel).await?? {
        ensure!(
            metadata.len() + chunk.len() <= 4 * 1024 * 1024,
            "Frida release metadata exceeds 4 MiB"
        );
        metadata.extend_from_slice(&chunk);
    }
    let release: Release = serde_json::from_slice(&metadata)?;
    let name = format!("frida-server-{version}-android-{arch}.xz");
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == name)
        .context("No official Frida server release matches host version and device ABI")?;
    let expected = format!("https://github.com/frida/frida/releases/download/{version}/{name}");
    ensure!(
        asset.browser_download_url == expected && asset.size > 0 && asset.size <= 64 * 1024 * 1024,
        "Unexpected Frida release URL or size"
    );
    let mut response = cancellable(client.get(&expected).send(), cancel)
        .await??
        .error_for_status()?;
    let mut file = fs::File::create(path)?;
    let mut size = 0u64;
    let mut hash = Sha256::new();
    while let Some(chunk) = cancellable(response.chunk(), cancel).await?? {
        size += chunk.len() as u64;
        ensure!(size <= asset.size, "Frida download exceeds published size");
        file.write_all(&chunk)?;
        hash.update(&chunk);
        progress(
            notify,
            format!(
                "Downloading {name} · {} / {} KiB",
                size / 1024,
                asset.size / 1024
            ),
            Some(0.1 + 0.55 * size as f64 / asset.size as f64),
        );
    }
    ensure!(size == asset.size, "Incomplete Frida download");
    if let Some(digest) = asset.digest {
        ensure!(
            digest == format!("sha256:{:x}", hash.finalize()),
            "Frida release SHA-256 mismatch"
        );
    }
    file.sync_all()?;
    Ok(())
}
#[cfg(feature = "device-download")]
async fn cancellable<F: std::future::Future>(future: F, cancel: &AtomicBool) -> Result<F::Output> {
    tokio::pin!(future);
    loop {
        tokio::select! { value = &mut future => return Ok(value), _ = tokio::time::sleep(Duration::from_millis(80)) => check(cancel)?, }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_versions_and_architectures() {
        assert!(validate_version("17.5.1").is_ok());
        assert!(validate_version("17.5.1;id").is_err());
        assert!(validate_version("latest").is_err());
        assert_eq!(architecture("arm64-v8a").unwrap(), "arm64");
        assert!(architecture("mips").is_err());
        let mut elf = vec![0; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2;
        elf[5] = 1;
        elf[18] = 183;
        assert!(validate_elf(&elf, "arm64").is_ok());
        assert!(validate_elf(&elf, "x86_64").is_err());
    }
}
