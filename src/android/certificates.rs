//! X.509 normalization and Android CA installation. Never modifies the source certificate.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, Serialize)]
pub struct Certificate {
    pub path: PathBuf,
    pub subject: String,
    pub sha256: String,
    pub subject_hash: String,
}
pub struct Prepared {
    pub info: Certificate,
    pub pem: Vec<u8>,
    pub der: Vec<u8>,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Store {
    User,
    System,
}
#[derive(Clone, Debug, Serialize)]
pub struct Installation {
    pub store: Store,
    pub installed: bool,
    pub manual_confirmation: bool,
    pub message: String,
    pub device_path: String,
}
fn openssl(args: &[String], cancel: &AtomicBool) -> Result<Vec<u8>> {
    crate::device::process_output(
        Path::new("openssl"),
        args,
        cancel,
        Duration::from_secs(15),
        2 * 1024 * 1024,
        "OpenSSL",
    )
}
pub fn prepare(path: &Path, cancel: &AtomicBool) -> Result<Prepared> {
    let path = fs::canonicalize(path).context("Certificate file is unavailable")?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    ensure!(
        ["cer", "pem", "der"].contains(&ext.as_str()),
        "Choose a .cer, .pem or .der certificate"
    );
    let meta = fs::metadata(&path)?;
    ensure!(
        meta.is_file() && meta.len() <= 1024 * 1024,
        "Certificate must be a regular file smaller than 1 MiB"
    );
    let bytes = fs::read(&path)?;
    let input_len = bytes.len();
    let text = String::from_utf8_lossy(&bytes);
    ensure!(
        !text.contains("PRIVATE KEY"),
        "Select a public CA certificate without a private key"
    );
    let format = if text.contains("-----BEGIN CERTIFICATE-----") {
        ensure!(
            text.matches("-----BEGIN CERTIFICATE-----").count() == 1,
            "Choose a single CA certificate, not a bundle"
        );
        "PEM"
    } else {
        "DER"
    };
    // Snapshot the selected input: separate OpenSSL calls must see the same certificate.
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("input");
    fs::write(&source, bytes)?;
    let base = vec![
        "x509".into(),
        "-inform".into(),
        format.into(),
        "-in".into(),
        source.to_string_lossy().into_owned(),
    ];
    let run = |extra: &[&str]| {
        let mut args = base.clone();
        args.extend(extra.iter().map(|s| (*s).into()));
        openssl(&args, cancel)
    };
    let details = String::from_utf8(run(&["-text", "-noout"])?)?;
    ensure!(
        details.contains("CA:TRUE"),
        "The selected X.509 certificate is not a CA (Basic Constraints CA:TRUE required)"
    );
    let pem = run(&["-outform", "PEM"])?;
    let der = run(&["-outform", "DER"])?;
    ensure!(
        format != "DER" || der.len() == input_len,
        "DER file contains trailing data or more than one certificate"
    );
    let hash = String::from_utf8(run(&["-subject_hash_old", "-noout"])?)?
        .trim()
        .to_owned();
    ensure!(
        hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid OpenSSL subject hash"
    );
    let subject = String::from_utf8(run(&["-subject", "-noout"])?)?
        .trim()
        .trim_start_matches("subject=")
        .trim()
        .to_owned();
    Ok(Prepared {
        info: Certificate {
            path,
            subject,
            sha256: format!("{:x}", Sha256::digest(&der)),
            subject_hash: hash,
        },
        pem,
        der,
    })
}
pub fn install(
    target: &Target,
    path: &Path,
    store: Store,
    cancel: &AtomicBool,
    notify: Observer<'_>,
) -> Result<Installation> {
    progress(notify, "Validating CA certificate with OpenSSL", None);
    let cert = prepare(path, cancel)?;
    let temp = tempfile::tempdir()?;
    match store {
        Store::User => {
            let user = target
                .shell("am get-current-user", cancel)?
                .parse::<u32>()
                .context("Cannot determine Android user")?;
            let directory = format!("/storage/emulated/{user}/Download");
            let remote = format!("{directory}/f1-ca-{}.cer", &cert.info.sha256[..16]);
            let local = temp.path().join("certificate.cer");
            fs::write(&local, &cert.der)?;
            progress(
                notify,
                "Uploading certificate for Android confirmation",
                Some(0.5),
            );
            target.shell(&format!("mkdir -p {}", quote(&directory)), cancel)?;
            target.push(&local, &remote, cancel)?;
            // Modern Android requires a user-confirmed CA import. file:// ACTION_INSTALL is
            // not a portable substitute for KeyChain's binary EXTRA_CERTIFICATE API.
            let opened = target.shell(
                &format!("am start --user {user} -a android.settings.SECURITY_SETTINGS"),
                cancel,
            );
            let message = format!(
                "Certificate copied to {remote}. {}Open Encryption & credentials → Install a certificate → CA certificate on the device, then select this file. Android confirmation is required; F1 has not marked it installed.",
                if opened.is_ok() {
                    "Security settings opened. "
                } else {
                    ""
                }
            );
            progress(
                notify,
                "Waiting for certificate confirmation on Android",
                Some(1.0),
            );
            Ok(Installation {
                store,
                installed: false,
                manual_confirmation: true,
                message,
                device_path: remote,
            })
        }
        Store::System => {
            let root = target
                .root(cancel)
                .context("System CA installation requires root")?;
            let sdk: u32 = target
                .shell("getprop ro.build.version.sdk", cancel)?
                .parse()
                .context("Invalid Android SDK")?;
            let stage = target.stage(cancel)?;
            let result = (|| {
                let local = temp.path().join("certificate.pem");
                fs::write(&local, &cert.pem)?;
                target.push(&local, &format!("{stage}/certificate.pem"), cancel)?;
                let script = system_script(&stage, &cert.info.subject_hash, sdk);
                let local_script = temp.path().join("install.sh");
                fs::write(&local_script, script)?;
                target.push(&local_script, &format!("{stage}/install.sh"), cancel)?;
                check(cancel)?;
                progress(
                    notify,
                    "Applying root CA overlay · finishing transaction (up to 90s)",
                    Some(0.75),
                );
                // Once mounting begins, finish the bounded transaction rather than leaving a
                // deliberately cancelled half-update. The backing directory remains until reboot.
                let out = target.privileged(
                    root,
                    &format!("sh {}", quote(&format!("{stage}/install.sh"))),
                    &AtomicBool::new(false),
                    Duration::from_secs(90),
                )?;
                let marker = out.lines().find_map(|line| line.strip_prefix("F1_CERT|" )).context("System CA script did not confirm installation; inspect device trust store before retrying")?;
                let (path, failed) = marker
                    .split_once('|')
                    .context("Invalid certificate installation result")?;
                let failed: usize = failed.parse()?;
                Ok(Installation {
                    store,
                    installed: failed == 0,
                    manual_confirmation: false,
                    device_path: path.into(),
                    message: if failed == 0 {
                        "System CA overlay installed and verified in running Android mount namespaces. Reboot removes the overlay; restart apps that cached trust settings.".into()
                    } else {
                        format!(
                            "CA overlay applied, but {failed} live mount namespace(s) could not be updated. Installation is partial; some apps may not trust it. Reboot removes the overlay."
                        )
                    },
                })
            })();
            target.cleanup(&stage);
            result
        }
    }
}
fn system_script(stage: &str, hash: &str, sdk: u32) -> String {
    include_str!("system_ca.sh")
        .replace("@STAGE@", &quote(stage))
        .replace("@HASH@", &quote(hash))
        .replace(
            "@TRUST@",
            if sdk >= 34 {
                "/apex/com.android.conscrypt/cacerts"
            } else {
                "/system/etc/security/cacerts"
            },
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_overlay_preserves_stores_and_uses_correct_target() {
        let script = system_script("/data/local/tmp/f1-device.x", "1234abcd", 34);
        assert!(script.contains("trust=/apex/com.android.conscrypt/cacerts"));
        assert!(script.contains("nsenter -t"));
        assert!(script.contains("cmp -s"));
        assert!(!script.contains("cacerts-added"));
        assert!(!script.contains("setenforce"));
        assert!(
            system_script("safe", "1234abcd", 33).contains("trust=/system/etc/security/cacerts")
        );
    }
}
