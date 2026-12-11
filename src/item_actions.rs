#[cfg(feature = "tui")]
use crate::content::Content;
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{IsTerminal, Write, stdout},
    path::Path,
    process::{Command, Stdio},
};
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ItemAction {
    ScanVulnerabilities,
    AddPoc,
    AiMenu,
    AnalyzeAi,
    AiPoc,
    OpenVim,
    Rename,
    Deobfuscate,
    Report,
    PermissionDetails,
    Copy,
    SendDynamic,
    ShowDecompiler,
    CopyComponent,
    CopyPackage,
    Install,
    Uninstall,
    SaveBuiltin,
    Launch,
    VirusTotal,
}
pub const COMPONENT_DETAILS: usize = 5;
pub const DYNAMIC_SELECTION: usize = 6;
pub const DECOMPILER_FILE: usize = 7;
impl ItemAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::ScanVulnerabilities => "Scan for vulnerabilities",
            Self::AddPoc => "Add to PoC",
            Self::AiMenu => "AI                     ›",
            Self::AnalyzeAi => "Analyze with AI",
            Self::AiPoc => "Write PoC with AI",
            Self::OpenVim => "Open in Vim",
            Self::Rename => "Rename symbol (F6)",
            Self::Deobfuscate => "De-obfuscate with AI",
            Self::SendDynamic => "Send to Dynamic analyzer",
            Self::ShowDecompiler => "Show in decompiler",
            Self::CopyComponent => "Copy component name",
            Self::CopyPackage => "Copy package",
            Self::Report => "Save as report data",
            Self::PermissionDetails => "Permission details",
            Self::Copy => "Copy",
            Self::Install => "Install",
            Self::Uninstall => "Uninstall",
            Self::SaveBuiltin => "Save in Built-in Scripts",
            Self::Launch => "Launch",
            Self::VirusTotal => "Check on VirusTotal",
        }
    }
}
pub const FILE_AI_ACTIONS: [ItemAction; 3] = [
    ItemAction::AnalyzeAi,
    ItemAction::Deobfuscate,
    ItemAction::AiPoc,
];
#[cfg(feature = "tui")]
pub fn fields(content: &Content) -> [Vec<(&'static str, String)>; 2] {
    let info = &content.info;
    let file = &content.file;
    let optional = |s: &Option<String>| s.clone().unwrap_or_else(|| "Unavailable".into());
    [
        vec![
            ("Name", info.name.clone()),
            ("Package", info.package.clone()),
            ("Launcher", optional(&info.launcher)),
            ("Version", info.version.clone()),
            ("minSDK", optional(&info.min_sdk)),
            ("targetSDK", optional(&info.target_sdk)),
        ],
        vec![
            ("Name", file.name.clone()),
            ("Path", file.path.display().to_string()),
            ("Size", format!("{} bytes", file.size)),
            ("MD5", file.md5.clone()),
            ("SHA-1", file.sha1.clone()),
            ("SHA-256", file.sha256.clone()),
        ],
    ]
}
#[cfg(feature = "tui")]
pub fn available(module: usize, row: usize, content: &Content) -> Vec<ItemAction> {
    if module == DECOMPILER_FILE {
        return vec![ItemAction::OpenVim, ItemAction::AddPoc, ItemAction::AiMenu];
    }
    if module == 2 {
        let mut actions = vec![
            ItemAction::SendDynamic,
            ItemAction::ShowDecompiler,
            ItemAction::CopyComponent,
            ItemAction::Report,
        ];
        if content
            .components
            .get(row)
            .is_some_and(|component| component.exported == "Yes")
        {
            actions.push(ItemAction::Launch);
        }
        actions.push(ItemAction::AddPoc);
        return actions;
    }
    if module == COMPONENT_DETAILS {
        return vec![
            ItemAction::ShowDecompiler,
            ItemAction::CopyComponent,
            ItemAction::CopyPackage,
        ];
    }
    if module == 4 {
        return vec![
            ItemAction::PermissionDetails,
            ItemAction::Report,
            ItemAction::AddPoc,
        ];
    }
    if module == DYNAMIC_SELECTION {
        return vec![
            ItemAction::Copy,
            ItemAction::Report,
            ItemAction::AnalyzeAi,
            ItemAction::SaveBuiltin,
            ItemAction::AddPoc,
        ];
    }
    let mut actions = vec![ItemAction::Copy];
    if module == 0 && row == 0 {
        actions.push(ItemAction::ScanVulnerabilities);
    }
    if module == 0 && row == 1 {
        actions.push(ItemAction::Uninstall);
    }
    if module == 0
        && row == 2
        && content
            .info
            .launcher
            .as_ref()
            .is_some_and(|s| !s.is_empty())
    {
        actions.push(ItemAction::Launch);
    }
    if module == 1 && row == 0 {
        actions.push(ItemAction::Install);
    }
    if module == 1 && (3..=5).contains(&row) {
        actions.push(ItemAction::VirusTotal);
    }
    actions
}
pub fn virus_url(hash: &str) -> Result<String> {
    ensure!(
        [32, 40, 64].contains(&hash.len()) && hash.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid file hash"
    );
    Ok(format!(
        "https://www.virustotal.com/gui/file/{hash}/detection"
    ))
}
pub fn component(package: &str, activity: &str) -> Result<String> {
    ensure!(
        !package.is_empty()
            && !activity.is_empty()
            && package
                .bytes()
                .chain(activity.bytes())
                .all(|b| b.is_ascii_alphanumeric() || b"._$".contains(&b)),
        "Invalid package or launcher component"
    );
    Ok(format!("{package}/{activity}"))
}
pub fn launch(adb: &Path, package: &str, activity: &str) -> Result<String> {
    launch_on(
        adb,
        package,
        activity,
        None,
        &std::sync::atomic::AtomicBool::new(false),
    )
}
pub fn launch_on(
    adb: &Path,
    package: &str,
    activity: &str,
    requested: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<String> {
    let component = component(package, activity)?;
    let devices = crate::device::output(adb, &["devices".into()], cancel)?;
    let serial = crate::device::select_serial(
        &String::from_utf8_lossy(&devices),
        requested.or(std::env::var("ANDROID_SERIAL").ok().as_deref()),
    )?;
    let out = crate::device::output(
        adb,
        &[
            "-s".into(),
            serial,
            "shell".into(),
            "am".into(),
            "start".into(),
            "-n".into(),
            crate::device::quote(&component),
        ],
        cancel,
    )?;
    let out = String::from_utf8_lossy(&out);
    ensure!(
        !out.contains("Error") && !out.contains("Exception"),
        "Launch failed: {out}"
    );
    Ok(format!("Launched {component}: {}", out.trim()))
}
pub fn open_url(url: &str) -> Result<String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let result = Command::new(program)
        .arg(url)
        .output()
        .context("Cannot open default browser")?;
    ensure!(
        result.status.success(),
        "Browser could not open: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok("Opened VirusTotal report in your browser".into())
}
pub fn copy(value: &str) -> Result<String> {
    let candidates: Vec<(&str, &[&str])> = if cfg!(target_os = "macos") {
        vec![("pbcopy", &[])]
    } else {
        vec![
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ]
    };
    for (program, args) in candidates {
        if let Ok(mut child) = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let written = child
                .stdin
                .take()
                .context("Clipboard input unavailable")?
                .write_all(value.as_bytes());
            let status = child.wait()?;
            if written.is_ok() && status.success() {
                return Ok("Copied to clipboard".into());
            }
        }
    }
    if cfg!(target_os = "macos") {
        bail!("System clipboard unavailable");
    }
    ensure!(
        stdout().is_terminal(),
        "Clipboard helper unavailable; pipe this command to wl-copy, xclip, or xsel"
    );
    use base64::Engine;
    let sequence = format!(
        "\x1b]52;c;{}\x07",
        base64::engine::general_purpose::STANDARD.encode(value)
    );
    let mut output = stdout().lock();
    output.write_all(sequence.as_bytes())?;
    output.flush()?;
    Ok("Copy sent to terminal clipboard (OSC 52 support required)".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actions_and_validation() {
        #[cfg(feature = "tui")]
        {
            let mut c = Content::default();
            c.info.launcher = Some(".MainActivity".into());
            assert_eq!(
                available(0, 2, &c),
                vec![ItemAction::Copy, ItemAction::Launch]
            );
            assert_eq!(
                available(1, 4, &c),
                vec![ItemAction::Copy, ItemAction::VirusTotal]
            );
            assert_eq!(
                available(0, 0, &c),
                vec![ItemAction::Copy, ItemAction::ScanVulnerabilities]
            );
        }
        assert_eq!(
            component("com.example", ".MainActivity").unwrap(),
            "com.example/.MainActivity"
        );
        assert!(component("com.example", ".Main;id").is_err());
        assert!(virus_url("bad").is_err());
        assert!(virus_url(&"a".repeat(64)).unwrap().ends_with("/detection"));
    }
    #[test]
    #[cfg(feature = "tui")]
    fn launch_is_offered_only_for_the_selected_exported_component() {
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="true"/><service android:name=".Worker" android:exported="false"/><receiver android:name=".Receiver" android:exported="true"/><provider android:name=".Provider" android:exported="true" android:authorities="com.test.provider"/></application></manifest>"#;
        let mut c = Content {
            components: crate::manifest::parse(xml, &Default::default()).unwrap().0,
            ..Default::default()
        };
        for (row, expected) in [(0, true), (1, false), (2, true), (3, true), (4, false)] {
            assert_eq!(
                available(2, row, &c).contains(&ItemAction::Launch),
                expected
            );
        }
        c.components[0].exported = "Unknown".into();
        assert!(!available(2, 0, &c).contains(&ItemAction::Launch));
    }
    #[test]
    #[cfg(unix)]
    fn adb_uses_default_device_without_shell_interpolation() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let adb = temp.path().join("adb");
        std::fs::write(&adb,"#!/bin/sh\nif [ \"$1\" = devices ]; then printf 'List of devices attached\\nfixture\\tdevice\\n'; else printf '%s\\n' \"$@\"; fi\n").unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
        let message = launch(&adb, "com.example", ".Main").unwrap();
        assert!(message.contains("-s\nfixture\nshell\nam\nstart\n-n\n'com.example/.Main'"));
    }
}
