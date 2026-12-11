//! Shared action coordination for terminal frontends and future AI tools.
use super::*;
impl Workspace {
    pub fn delete_project(&self, project: &Project) -> Result<()> {
        self.check_cancel()?;
        self.store.remove(project, true)
    }
    pub fn uninstall(
        &self,
        app: &Application,
        serial: Option<&str>,
        keep_data: bool,
    ) -> Result<String> {
        self.check_cancel()?;
        let package = &app.apk.package;
        ensure!(
            !package.is_empty()
                && package
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._".contains(&c)),
            "Invalid application package"
        );
        let serial = crate::device::connected_serial_for(
            self.device_selection(serial)?.as_deref(),
            &self.cancel,
        )?;
        let mut args = vec!["-s".into(), serial, "uninstall".into()];
        if keep_data {
            args.push("-k".into());
        }
        args.push(package.clone());
        let bytes = crate::device::output(&crate::device::adb_path(), &args, &self.cancel)?;
        let text = String::from_utf8_lossy(&bytes);
        ensure!(
            text.lines().any(|line| line.trim() == "Success"),
            "Uninstall failed: {text}"
        );
        Ok(format!(
            "Uninstalled {package}{}",
            if keep_data {
                " (data and cache kept)"
            } else {
                ""
            }
        ))
    }

    pub fn script_library(&self) -> crate::scripts::Store {
        crate::scripts::Store::for_workspace(&self.store)
    }
    pub fn save_builtin_script(&self, name: &str, source: &str) -> Result<crate::scripts::Entry> {
        self.check_cancel()?;
        self.script_library().add(name, source)
    }
    pub fn codeshare(&self, request: crate::codeshare::Request) -> Result<crate::codeshare::Run> {
        self.check_cancel()?;
        Ok(crate::codeshare::Run::start(request))
    }
    pub fn import_dynamic_script(
        &self,
        app: &Application,
        tab_id: u64,
        name: &str,
        source: &str,
    ) -> Result<crate::dynamic::ImportedScript> {
        self.check_cancel()?;
        crate::dynamic::import_script(&app.base, tab_id, name, source)
    }
    pub fn ai_settings(&self) -> crate::ai::Store {
        crate::ai::Store::for_workspace(&self.store)
    }
    pub fn save_report(
        &self,
        project: &Project,
        title: &str,
        language: &str,
        code: &str,
    ) -> Result<PathBuf> {
        self.check_cancel()?;
        crate::report::save(&project.path, title, language, "", code)
    }
    pub fn report_manifest(
        &self,
        app: &Application,
        name: &str,
        permission: bool,
    ) -> Result<PathBuf> {
        let code = crate::report::manifest_snippet(&app.base, &app.apk.package, name, permission)?;
        self.save_report(
            &app.project,
            &format!(
                "{} {name}",
                if permission {
                    "Permission"
                } else {
                    "Component"
                }
            ),
            "xml",
            &code,
        )
    }
    pub fn report_source(
        &self,
        app: &Application,
        file: &Path,
        start: usize,
        end: Option<usize>,
    ) -> Result<PathBuf> {
        let source = self.source(app, file)?;
        let code = line_range(&source.code, start, end)?;
        self.save_report(
            &app.project,
            &file.display().to_string(),
            if file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
            {
                "xml"
            } else {
                "java"
            },
            &code,
        )
    }
    pub fn report_script(
        &self,
        app: &Application,
        name: &str,
        start: usize,
        end: Option<usize>,
    ) -> Result<PathBuf> {
        let (config, _) = self.dynamic(app)?;
        let name = crate::dynamic::script_name(name)?;
        let tab = &config.tabs[config.active];
        let script = tab
            .scripts
            .iter()
            .find(|s| s.name == name)
            .context("Script not found")?;
        let lines = script.source.lines().map(str::to_owned).collect::<Vec<_>>();
        self.save_report(
            &app.project,
            &name,
            "javascript",
            &line_range(&lines, start, end)?,
        )
    }
    /// Mutate in-memory state through the same operation used by persisted callers.
    pub fn configure_component(
        &self,
        app: &Application,
        config: &mut crate::dynamic::Config,
        name: &str,
    ) -> Result<()> {
        self.check_cancel()?;
        let component = self
            .info(app)?
            .components
            .into_iter()
            .find(|c| c.name == name)
            .context("Manifest component was not found")?;
        config.send_component(&app.apk.package, &component)
    }
    pub fn send_component(
        &self,
        app: &Application,
        name: &str,
    ) -> Result<(crate::dynamic::Config, String)> {
        let (mut config, fingerprint) = self.dynamic(app)?;
        self.configure_component(app, &mut config, name)?;
        let fingerprint = self.save_dynamic(app, &config, fingerprint.as_deref())?;
        Ok((config, fingerprint))
    }
}

#[cfg(all(test, unix))]
mod uninstall_tests {
    use super::*;
    #[test]
    fn uninstall_pins_the_device_and_only_uses_k_when_requested() {
        use std::{fs, os::unix::fs::PermissionsExt, process::Command};
        if std::env::var_os("F1_UNINSTALL_FIXTURE").is_none() {
            let temp = tempfile::tempdir().unwrap();
            let adb = temp.path().join("adb");
            let trace = temp.path().join("trace");
            fs::write(&adb,"#!/bin/sh\nif [ \"$1\" = devices ]; then printf 'List of devices attached\\nfixture-device\\tdevice\\n'; else printf '%s\\n' \"$@\" >> \"$F1_UNINSTALL_TRACE\"; printf 'Success\\n'; fi\n").unwrap();
            fs::set_permissions(&adb, fs::Permissions::from_mode(0o755)).unwrap();
            let output=Command::new(std::env::current_exe().unwrap()).args(["--exact","api::actions::uninstall_tests::uninstall_pins_the_device_and_only_uses_k_when_requested"]).env("F1_UNINSTALL_FIXTURE","1").env("F1_UNINSTALL_TRACE",&trace).env("F1_ADB",&adb).env_remove("ANDROID_SERIAL").output().unwrap();
            assert!(
                output.status.success(),
                "{} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                fs::read_to_string(trace).unwrap(),
                "-s\nfixture-device\nuninstall\ncom.fixture\n-s\nfixture-device\nuninstall\n-k\ncom.fixture\n"
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("Uninstall fixture", &store.default_root, &[])
            .unwrap();
        project.apks.push(Apk {
            name: "file.apk".into(),
            package: "com.fixture".into(),
            file: "Android/com.fixture/file.apk".into(),
            size: 0,
        });
        fs::create_dir_all(project.path.join("Android/com.fixture")).unwrap();
        let ws = Workspace::with_store(store);
        let app = ws.application(&project, Some("com.fixture")).unwrap();
        assert!(
            ws.uninstall(&app, Some("fixture-device"), false)
                .unwrap()
                .contains("Uninstalled")
        );
        assert!(
            ws.uninstall(&app, None, true)
                .unwrap()
                .contains("data and cache kept")
        );
    }
}
pub(super) fn line_range(lines: &[String], start: usize, end: Option<usize>) -> Result<String> {
    let end = end.unwrap_or(lines.len());
    ensure!(
        start > 0 && end >= start && end <= lines.len(),
        "Invalid source line range"
    );
    Ok(lines[start - 1..end].join("\n"))
}

impl Workspace {
    pub fn ai_run(&self, request: crate::ai::Request) -> Result<crate::ai::Run> {
        self.check_cancel()?;
        crate::ai::Run::start(self.clone(), request)
    }
    pub fn ai_selection(
        &self,
        app: &Application,
        path: &Path,
        start: annotations::Position,
        end: annotations::Position,
    ) -> Result<crate::ai::Selection> {
        let file = self.source(app, path)?;
        let code = annotations::quote(&file.code, start, end)
            .context("Selection is empty or outside the source file")?;
        ensure!(
            code.len() <= 32768,
            "Select at most 32 KiB of code for AI analysis"
        );
        let source_hash = file.source_hash();
        Ok(crate::ai::Selection {
            package: app.apk.package.clone(),
            file: file
                .path
                .strip_prefix(fs::canonicalize(app.decompiler())?)?
                .into(),
            start,
            end,
            source_hash,
            code,
        })
    }
}
