//! Device administration independent of projects, frontends, and AI providers.
pub mod certificates;
pub mod frida;
pub mod preferences;
use crate::device::{adb_path, output, quote, timed_output};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
}
pub fn parse_devices(text: &str) -> Vec<Device> {
    text.lines()
        .filter_map(|line| {
            if line.starts_with("List ") || line.starts_with('*') {
                return None;
            }
            let mut parts = line.split_whitespace();
            Some(Device {
                serial: parts.next()?.into(),
                state: parts.next()?.into(),
                model: parts.find_map(|p| p.strip_prefix("model:").map(str::to_owned)),
            })
        })
        .collect()
}
pub fn list(cancel: &AtomicBool) -> Result<Vec<Device>> {
    Ok(parse_devices(&String::from_utf8_lossy(&output(
        &adb_path(),
        &["devices".into(), "-l".into()],
        cancel,
    )?)))
}
#[derive(Clone, Debug)]
pub struct Target {
    pub adb: PathBuf,
    pub serial: String,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub enum Root {
    Adbd,
    Su,
}
#[derive(Clone, Debug, Serialize)]
pub struct Info {
    pub serial: String,
    pub manufacturer: String,
    pub model: String,
    pub android: String,
    pub sdk: u32,
    pub abi: String,
    pub user: u32,
    pub root: Option<Root>,
}
#[derive(Clone, Debug)]
pub struct Progress {
    pub stage: String,
    pub fraction: Option<f64>,
}
pub type Observer<'a> = &'a mut dyn FnMut(Progress);
pub fn progress(notify: Observer<'_>, stage: impl Into<String>, fraction: Option<f64>) {
    notify(Progress {
        stage: stage.into(),
        fraction,
    });
}
pub fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "Operation cancelled");
    Ok(())
}
impl Target {
    pub fn connect(requested: Option<&str>, cancel: &AtomicBool) -> Result<Self> {
        Ok(Self {
            adb: adb_path(),
            serial: crate::device::connected_serial_for(requested, cancel)?,
        })
    }
    pub fn command(
        &self,
        args: &[&str],
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let mut argv = vec!["-s".into(), self.serial.clone()];
        argv.extend(args.iter().map(|s| (*s).into()));
        timed_output(&self.adb, &argv, cancel, timeout)
    }
    pub fn shell(&self, script: &str, cancel: &AtomicBool) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.command(
            &["shell", script],
            cancel,
            Duration::from_secs(15),
        )?)
        .trim()
        .into())
    }
    pub fn root(&self, cancel: &AtomicBool) -> Result<Root> {
        if self.shell("id -u", cancel)? == "0" {
            return Ok(Root::Adbd);
        }
        ensure!(
            self.shell("su -c 'id -u'", cancel)? == "0",
            "Root access is required (root adbd or su -c)"
        );
        Ok(Root::Su)
    }
    pub fn privileged(
        &self,
        root: Root,
        script: &str,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<String> {
        let command = match root {
            Root::Adbd => script.into(),
            Root::Su => format!("su -c {}", quote(script)),
        };
        Ok(
            String::from_utf8_lossy(&self.command(&["shell", &command], cancel, timeout)?)
                .trim()
                .into(),
        )
    }
    pub fn info(&self, cancel: &AtomicBool) -> Result<Info> {
        let text = self.shell("getprop ro.product.manufacturer; getprop ro.product.model; getprop ro.build.version.release; getprop ro.build.version.sdk; getprop ro.product.cpu.abi; am get-current-user", cancel)?;
        let lines: Vec<_> = text.lines().map(str::trim).collect();
        ensure!(lines.len() == 6, "Incomplete Android device information");
        let root = self.root(cancel).ok();
        check(cancel)?;
        Ok(Info {
            serial: self.serial.clone(),
            manufacturer: lines[0].into(),
            model: lines[1].into(),
            android: lines[2].into(),
            sdk: lines[3].parse().context("Invalid Android SDK")?,
            abi: lines[4].into(),
            user: lines[5]
                .parse()
                .context("Cannot determine current Android user")?,
            root,
        })
    }
    pub(crate) fn stage(&self, cancel: &AtomicBool) -> Result<String> {
        let path = self.shell("mktemp -d /data/local/tmp/f1-device.XXXXXXXX", cancel)?;
        ensure!(
            path.starts_with("/data/local/tmp/f1-device.")
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/.-".contains(&b)),
            "Invalid remote staging directory"
        );
        Ok(path)
    }
    pub(crate) fn push(
        &self,
        local: &std::path::Path,
        remote: &str,
        cancel: &AtomicBool,
    ) -> Result<()> {
        self.command(
            &[
                "push",
                local.to_str().context("Non-UTF8 local path")?,
                remote,
            ],
            cancel,
            Duration::from_secs(120),
        )?;
        Ok(())
    }
    pub(crate) fn cleanup(&self, path: &str) {
        let _ = self.shell(&format!("rm -rf {}", quote(path)), &AtomicBool::new(false));
    }
}
