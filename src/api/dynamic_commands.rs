//! Reproducible command rendering uses the same intent arguments and saved Frida tabs as execution.
use super::*;
use crate::{
    dynamic,
    poc::{CellInput, Kind},
};
fn tab(ws: &Workspace, app: &Application, id: u64) -> Result<dynamic::Tab> {
    ws.check_cancel()?;
    ws.dynamic(app)?
        .0
        .tabs
        .into_iter()
        .find(|t| t.id == id)
        .context("Dynamic tab was not found")
}
fn frida_command(
    app: &Application,
    id: u64,
    serial: Option<&str>,
    duration: Option<u64>,
    project_environment: bool,
) -> String {
    let mut args = vec![
        "f1".to_owned(),
        "--project".into(),
        app.project.path.to_string_lossy().into_owned(),
        "--package".into(),
        app.apk.package.clone(),
    ];
    if let Some(serial) = serial {
        args.extend(["--device".into(), serial.into()]);
    }
    args.extend([
        "dynamic".into(),
        "run".into(),
        "--tab-id".into(),
        id.to_string(),
    ]);
    if let Some(duration) = duration {
        args.extend(["--duration".into(), duration.to_string()]);
    }
    args.iter()
        .enumerate()
        .map(|(index, arg)| {
            if project_environment && index == 2 {
                "\"$F1_PROJECT_DIR\"".into()
            } else {
                shell_words::quote(arg).into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
impl Workspace {
    pub fn dynamic_intent_command(
        &self,
        app: &Application,
        id: u64,
        serial: Option<&str>,
    ) -> Result<String> {
        let tab = tab(self, app, id)?;
        let target = tab
            .target
            .as_ref()
            .context("Select a component tab first")?;
        let mut args = vec![device::adb_path().to_string_lossy().into_owned()];
        let environment = self.device_selection(serial)?;
        if let Some(serial) = serial.or(environment.as_deref()) {
            args.extend(["-s".into(), serial.into()]);
        }
        args.extend(dynamic::component::intent_args(target)?);
        Ok(shell_words::join(args))
    }
    pub fn dynamic_frida_command(
        &self,
        app: &Application,
        id: u64,
        serial: Option<&str>,
    ) -> Result<String> {
        tab(self, app, id)?;
        let environment = self.device_selection(serial)?;
        Ok(frida_command(
            app,
            id,
            serial.or(environment.as_deref()),
            None,
            false,
        ))
    }
    pub fn poc_dynamic_intent(&self, app: &Application, id: u64) -> Result<CellInput> {
        let tab = tab(self, app, id)?;
        let target = tab
            .target
            .as_ref()
            .context("Select a component tab first")?;
        let mut args = vec!["adb".to_owned()];
        args.extend(dynamic::component::intent_args(target)?);
        Ok(CellInput::new(
            format!("Send intent · {}", tab.name),
            Kind::Adb,
            shell_words::join(args),
        ))
    }
    pub fn poc_dynamic_run(&self, app: &Application, id: u64) -> Result<CellInput> {
        let tab = tab(self, app, id)?;
        // The PoC runner supplies its selected device through ANDROID_SERIAL.
        let mut cell = CellInput::new(
            format!("Run Frida · {}", tab.name),
            Kind::Bash,
            frida_command(app, id, None, Some(30), true),
        );
        cell.timeout_seconds = 75;
        Ok(cell)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Workspace, Application, u64) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let mut project = store
            .create("Project with spaces", &store.default_root, &[])
            .unwrap();
        project.apks.push(Apk {
            name: "file.apk".into(),
            package: "com.test".into(),
            file: "Android/com.test/file.apk".into(),
            size: 0,
        });
        let base = project.path.join("Android/com.test");
        fs::create_dir_all(&base).unwrap();
        let app = Application {
            apk: project.apks[0].clone(),
            project,
            base,
        };
        let ws = Workspace::with_store(store);
        let mut config = dynamic::Config::default();
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="true"/></application></manifest>"#;
        let component = manifest::parse(xml, &Default::default())
            .unwrap()
            .0
            .remove(0);
        config.send_component("com.test", &component).unwrap();
        let id = config.tabs[1].id;
        let target = config.tabs[1].target.as_mut().unwrap();
        target.intent = dynamic::component::Intent {
            action: "android.intent.action.VIEW".into(),
            uri: "scheme://host/a b?q=$(touch nope)&x='quoted'".into(),
            category: "category".into(),
            flags: "0x10000000".into(),
            extras: r#"{"text":"a'b;$HOME","count":3,"enabled":true}"#.into(),
        };
        config.active = 0;
        ws.save_dynamic(&app, &config, None).unwrap();
        (temp, ws, app, id)
    }
    #[test]
    fn generated_intent_and_poc_preserve_exact_argv_including_nested_quoting() {
        let (_temp, ws, app, id) = fixture();
        let config = ws.dynamic(&app).unwrap().0;
        let expected =
            dynamic::component::intent_args(config.tabs[1].target.as_ref().unwrap()).unwrap();
        let command = ws
            .dynamic_intent_command(&app, id, Some("chosen-device"))
            .unwrap();
        let args = shell_words::split(&command).unwrap();
        assert_eq!(&args[1..3], ["-s", "chosen-device"]);
        assert_eq!(&args[3..], expected);
        let cell = ws.poc_dynamic_intent(&app, id).unwrap();
        assert_eq!(cell.kind, Kind::Adb);
        let args = shell_words::split(&cell.source).unwrap();
        assert_eq!(&args[1..], expected);
        assert_eq!(ws.dynamic(&app).unwrap().0.active, 0);
    }
    #[test]
    fn frida_command_targets_saved_tab_and_poc_has_an_explicit_duration() {
        let (_temp, ws, app, id) = fixture();
        let args = shell_words::split(
            &ws.dynamic_frida_command(&app, id, Some("chosen-device"))
                .unwrap(),
        )
        .unwrap();
        assert!(args.windows(2).any(|w| w == ["--tab-id", &id.to_string()]));
        assert!(args.windows(2).any(|w| w == ["--device", "chosen-device"]));
        assert!(!args.contains(&"--duration".into()));
        assert!(args.contains(&app.project.path.to_string_lossy().into_owned()));
        let cell = ws.poc_dynamic_run(&app, id).unwrap();
        assert_eq!(cell.kind, Kind::Bash);
        assert!(cell.source.contains("\"$F1_PROJECT_DIR\""));
        assert!(cell.source.contains("--duration 30"));
        assert_eq!(cell.timeout_seconds, 75);
    }
}
