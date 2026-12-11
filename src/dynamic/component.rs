//! Component workspaces, intent arguments, runtime reflection and safe hook templates.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    pub package: String,
    pub component: crate::manifest::Component,
    #[serde(default)]
    pub intent: Intent,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Intent {
    pub action: String,
    pub uri: String,
    pub category: String,
    pub flags: String,
    pub extras: String,
}
impl Intent {
    /// Initial editable values for a newly created component workspace.
    pub fn from_component(component: &crate::manifest::Component) -> Self {
        let uri = component
            .filters
            .iter()
            .find_map(|filter| {
                // Android combines <data> attributes within one intent filter.
                let value = |name| {
                    filter
                        .data
                        .iter()
                        .filter_map(|data| data.get(name))
                        .map(|s| s.trim())
                        .find(|s| !s.is_empty())
                };
                Some(format!("{}://{}", value("scheme")?, value("host")?))
            })
            .unwrap_or_default();
        Self {
            action: component
                .filters
                .iter()
                .flat_map(|f| &f.actions)
                .next()
                .cloned()
                .unwrap_or_default(),
            category: component
                .filters
                .iter()
                .flat_map(|f| &f.categories)
                .next()
                .cloned()
                .unwrap_or_default(),
            uri,
            ..Self::default()
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Method {
    pub name: String,
    pub arguments: Vec<String>,
    pub returns: String,
    #[serde(default, rename = "native")]
    pub is_native: bool,
}
impl Target {
    pub fn class_name(&self) -> String {
        crate::manifest::full_name(
            &self.package,
            self.component
                .attributes
                .get("targetActivity")
                .unwrap_or(&self.component.name),
        )
    }
}
impl Method {
    pub fn lifecycle(&self) -> bool {
        matches!(
            self.name.as_str(),
            "onCreate"
                | "onStart"
                | "onRestart"
                | "onResume"
                | "onPause"
                | "onStop"
                | "onDestroy"
                | "onSaveInstanceState"
                | "onRestoreInstanceState"
                | "onNewIntent"
                | "onActivityResult"
                | "onRequestPermissionsResult"
                | "onConfigurationChanged"
                | "onLowMemory"
                | "onTrimMemory"
                | "onBind"
                | "onUnbind"
                | "onRebind"
                | "onStartCommand"
                | "onTaskRemoved"
                | "onReceive"
                | "attachBaseContext"
                | "onAttach"
                | "onDetach"
                | "onCreateView"
                | "onViewCreated"
                | "onDestroyView"
                | "onActivityCreated"
                | "onPostCreate"
                | "onPostResume"
                | "onTerminate"
        )
    }
    pub fn label(&self) -> String {
        format!(
            "{}({}) : {}",
            self.name,
            self.arguments.join(", "),
            self.returns
        )
    }
}
pub fn enumerate_script(class: &str) -> String {
    format!(
        r#"Java.perform(function () {{
try {{
 const cls=Java.use({class}); const items=[];
 const methods=cls.class.getDeclaredMethods();
 for(let i=0;i<methods.length;i++) {{ const m=methods[i];const args=m.getParameterTypes();const names=[];for(let j=0;j<args.length;j++) names.push(String(args[j].getName()));items.push({{name:String(m.getName()),arguments:names,returns:String(m.getReturnType().getName()),native:Boolean(Java.use('java.lang.reflect.Modifier').isNative(m.getModifiers()))}}); }}
 const constructors=cls.class.getDeclaredConstructors();
 for(let i=0;i<constructors.length;i++) {{ const args=constructors[i].getParameterTypes();const names=[];for(let j=0;j<args.length;j++) names.push(String(args[j].getName()));items.push({{name:'$init',arguments:names,returns:'void',native:false}}); }}
 items.forEach(function(item) {{send({{f1_method:item}});}});send({{f1_methods_done:true}});
}} catch(e) {{send({{f1_methods_error:String(e)}});}}
}});"#,
        class = serde_json::to_string(class).unwrap()
    )
}
pub fn hook(class: &str, method: &Method) -> String {
    let args = method
        .arguments
        .iter()
        .map(|a| serde_json::to_string(a).unwrap())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"
// Hook: {label}
Java.perform(function () {{
    const Target = Java.use({class});
    const method = Target[{name}].overload({args});
    method.implementation = function () {{
        const args = Array.prototype.slice.call(arguments);
        console.log({name} + ' called: ' + args.map(String).join(', '));
        const result = method.call(this, ...args);
        console.log('returned: ' + String(result));
        return result;
    }};
}});
"#,
        label = method.label().replace(['\n', '\r'], " "),
        class = serde_json::to_string(class).unwrap(),
        name = serde_json::to_string(&method.name).unwrap()
    )
}
pub fn intent_args(target: &Target) -> Result<Vec<String>> {
    let intent = &target.intent;
    let mut args = vec![
        "shell".into(),
        "am".into(),
        match target.component.kind.as_str() {
            "activity" | "activity-alias" => "start",
            "service" => "startservice",
            "receiver" => "broadcast",
            _ => anyhow::bail!("Providers do not accept activity/service intents"),
        }
        .into(),
        "-n".into(),
        crate::device::quote(&format!("{}/{}", target.package, target.component.name)),
    ];
    for (flag, value) in [
        ("-a", &intent.action),
        ("-d", &intent.uri),
        ("-c", &intent.category),
    ] {
        if !value.is_empty() {
            args.extend([flag.into(), crate::device::quote(value)]);
        }
    }
    if !intent.flags.is_empty() {
        let value = intent
            .flags
            .strip_prefix("0x")
            .map(|s| u32::from_str_radix(s, 16))
            .unwrap_or_else(|| intent.flags.parse());
        ensure!(
            value.is_ok(),
            "Flags must be a decimal or hexadecimal bitmask"
        );
        args.extend(["-f".into(), intent.flags.clone()]);
    }
    if !intent.extras.trim().is_empty() {
        let extras: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&intent.extras)?;
        for (key, value) in extras {
            let (flag, value) = match value {
                serde_json::Value::String(s) => ("--es", s),
                serde_json::Value::Bool(v) => ("--ez", v.to_string()),
                serde_json::Value::Number(n) if n.is_i64() => ("--el", n.to_string()),
                _ => anyhow::bail!("Extras values must be strings, booleans or signed integers"),
            };
            args.extend([
                flag.into(),
                crate::device::quote(&key),
                crate::device::quote(&value),
            ]);
        }
    }
    Ok(args)
}
pub fn launch(
    target: &Target,
    serial: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<String> {
    execute(intent_args(target)?, serial, cancel)
}
/// Contact an exported manifest component with no custom action, category, flags or extras.
pub fn launch_default(
    package: &str,
    component: &crate::manifest::Component,
    serial: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<String> {
    ensure!(
        component.exported == "Yes",
        "Only exported components can be launched from Static analysis"
    );
    crate::item_actions::component(package, &component.name)?;
    let args = if component.kind == "provider" {
        let authority = component
            .attributes
            .get("authorities")
            .and_then(|s| s.split(';').map(str::trim).find(|s| !s.is_empty()))
            .context("Provider has no declared authority")?;
        ensure!(
            authority
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-$".contains(&b)),
            "Provider authority is unresolved or invalid"
        );
        vec![
            "shell".into(),
            "content".into(),
            "gettype".into(),
            "--uri".into(),
            crate::device::quote(&format!("content://{authority}")),
        ]
    } else {
        intent_args(&Target {
            package: package.into(),
            component: component.clone(),
            intent: Intent::default(),
        })?
    };
    let output = execute(args, serial, cancel)?;
    Ok(format!(
        "{} {}: {}",
        if component.kind == "provider" {
            "Contacted provider"
        } else {
            "Launched"
        },
        component.name,
        output.trim()
    ))
}
fn execute(
    command: Vec<String>,
    serial: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<String> {
    let serial = crate::device::connected_serial_for(serial, cancel)?;
    let mut args = vec!["-s".into(), serial];
    args.extend(command);
    let out = crate::device::output(&crate::device::adb_path(), &args, cancel)?;
    let text = String::from_utf8_lossy(&out).into_owned();
    ensure!(
        !text
            .lines()
            .map(str::trim_start)
            .any(|l| l.starts_with("Error")
                || l.starts_with("Exception")
                || l.starts_with("[ERROR]")
                || l.starts_with("java.lang.")
                || l.starts_with("Security exception:")),
        "{text}"
    );
    Ok(text)
}
pub struct Enumeration {
    started: std::time::Instant,
    run: super::session::Run,
    methods: Vec<Method>,
}
impl Enumeration {
    pub fn start(package: &str, class: &str, serial: Option<String>) -> Result<Self> {
        let mut tab = super::Tab::new(0, "Global".into());
        tab.scripts = vec![super::Script {
            name: "enumerate.js".into(),
            source: enumerate_script(class),
            enabled: true,
        }];
        Ok(Self {
            started: std::time::Instant::now(),
            run: super::session::Run::start(tab, package.into(), serial)?,
            methods: vec![],
        })
    }
    pub fn poll(&mut self) -> Option<Result<Vec<Method>>> {
        if self.started.elapsed() > std::time::Duration::from_secs(30) {
            return Some(Err(anyhow::anyhow!("Method enumeration timed out")));
        }
        let (events, result) = self.run.poll();
        for event in events {
            if event.kind == "error" {
                return Some(Err(anyhow::anyhow!(event.message)));
            }
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&event.message) {
                if let Some(error) = value.get("f1_methods_error") {
                    return Some(Err(anyhow::anyhow!(error.to_string())));
                }
                if let Some(method) = value.get("f1_method") {
                    match serde_json::from_value::<Method>(method.clone()) {
                        Ok(method) => self.methods.push(method),
                        Err(e) => return Some(Err(e.into())),
                    }
                }
                if value.get("f1_methods_done").is_some() {
                    self.methods.sort_by_key(Method::label);
                    return Some(Ok(std::mem::take(&mut self.methods)));
                }
            }
        }
        result.map(|result| match result {
            Err(e) => Err(anyhow::anyhow!(e)),
            Ok(()) => Err(anyhow::anyhow!("Enumeration ended without results")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_metadata_is_backward_compatible_and_lifecycle_names_are_classified() {
        let native:Method=serde_json::from_value(serde_json::json!({"name":"stringFromJNI","arguments":[],"returns":"java.lang.String","native":true})).unwrap();
        assert!(native.is_native);
        assert!(!native.lifecycle());
        let lifecycle: Method = serde_json::from_value(
            serde_json::json!({"name":"onResume","arguments":[],"returns":"void"}),
        )
        .unwrap();
        assert!(!lifecycle.is_native);
        assert!(lifecycle.lifecycle());
        assert!(enumerate_script("com.fixture.Main").contains("isNative(m.getModifiers())"));
    }
    pub fn target() -> Target {
        Target {
            package: "com.test".into(),
            component: crate::manifest::Component {
                kind: "activity".into(),
                name: "com.test.MainActivity".into(),
                exported: "Yes".into(),
                exported_source: "explicit".into(),
                filters: vec![],
                attributes: Default::default(),
                notes: vec![],
            },
            intent: Intent::default(),
        }
    }
    #[test]
    fn intent_arguments_quote_values_and_reject_invalid_input() {
        let mut t = target();
        t.intent.uri = "https://test/a'; touch /bad".into();
        t.intent.flags = "0x10000000".into();
        t.intent.extras = r#"{"token":"'; reboot", "count":123,"enabled":true}"#.into();
        let args = intent_args(&t).unwrap();
        assert_eq!(&args[..3], ["shell", "am", "start"]);
        assert!(args.contains(&crate::device::quote(&t.intent.uri)));
        assert!(args.contains(&"--el".into()));
        t.intent.flags = "--bad".into();
        assert!(intent_args(&t).is_err());
        t.intent.flags.clear();
        t.intent.extras = "{\"x\":[]}".into();
        assert!(intent_args(&t).is_err());
    }
    #[test]
    fn short_component_tabs_are_deduplicated_and_scripts_are_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = super::super::Config::default();
        let target = target();
        config
            .send_component(&target.package, &target.component)
            .unwrap();
        config
            .send_component(&target.package, &target.component)
            .unwrap();
        assert_eq!(config.tabs.len(), 2);
        assert_eq!(config.tabs[1].name, "MainActivity");
        config.tabs[1]
            .add_script("hook".into(), "console.log('λ');".into())
            .unwrap();
        let rev = super::super::save(dir.path(), &config, None).unwrap();
        let path = super::super::script_path(dir.path(), 1, "hook").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "console.log('λ');");
        std::fs::write(&path, "// external edit").unwrap();
        assert!(super::super::save(dir.path(), &config, Some(&rev)).is_err());
        assert_eq!(
            super::super::load(dir.path()).unwrap().0.tabs[1].scripts[1].source,
            "// external edit"
        );
        assert_eq!(super::super::script_name("test.js").unwrap(), "test.js");
        assert!(super::super::script_name("../test").is_err());
    }
    fn manifest_component(filters: &str) -> crate::manifest::Component {
        let xml = format!(
            r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".MainActivity" android:exported="true">{filters}</activity></application></manifest>"#
        );
        crate::manifest::parse(&xml, &Default::default())
            .unwrap()
            .0
            .remove(0)
    }
    #[test]
    fn manifest_uri_defaults_reach_saved_workspaces_and_intent_commands() {
        let component = manifest_component(
            r#"
            <intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter>
            <intent-filter><action android:name="android.intent.action.VIEW"/><data android:mimeType="text/plain"/><data android:scheme="challenge"/><data android:host="open"/></intent-filter>"#,
        );
        let mut config = super::super::Config::default();
        config.send_component("com.test", &component).unwrap();
        let target = config.tabs[config.active].target.as_ref().unwrap();
        assert_eq!(target.intent.action, "android.intent.action.MAIN");
        assert_eq!(target.intent.category, "android.intent.category.LAUNCHER");
        assert_eq!(target.intent.uri, "challenge://open");
        assert!(
            intent_args(target)
                .unwrap()
                .windows(2)
                .any(|args| args == ["-d", "'challenge://open'"])
        );
        let dir = tempfile::tempdir().unwrap();
        super::super::save(dir.path(), &config, None).unwrap();
        let (mut loaded, revision) = super::super::load(dir.path()).unwrap();
        assert_eq!(
            loaded.tabs[loaded.active]
                .target
                .as_ref()
                .unwrap()
                .intent
                .uri,
            "challenge://open"
        );
        loaded.tabs[loaded.active]
            .target
            .as_mut()
            .unwrap()
            .intent
            .uri = "challenge://custom/path".into();
        loaded.send_component("com.test", &component).unwrap();
        super::super::save(dir.path(), &loaded, revision.as_deref()).unwrap();
        assert_eq!(loaded.tabs.len(), 2);
        assert_eq!(
            super::super::load(dir.path()).unwrap().0.tabs[1]
                .target
                .as_ref()
                .unwrap()
                .intent
                .uri,
            "challenge://custom/path"
        );
    }
    #[test]
    fn manifest_uri_uses_first_complete_filter_without_mixing_filters() {
        for (filters, expected) in [
            (
                r#"<intent-filter><data android:scheme="https" android:host="example.com" android:pathPrefix="/open"/></intent-filter>"#,
                "https://example.com",
            ),
            (
                r#"<intent-filter><data android:scheme="https"/></intent-filter><intent-filter><data android:host="example.com"/></intent-filter>"#,
                "",
            ),
            (
                r#"<intent-filter><data android:scheme="https"/></intent-filter><intent-filter><data android:scheme="demo" android:host="first"/><data android:host="second"/></intent-filter>"#,
                "demo://first",
            ),
            ("", ""),
        ] {
            assert_eq!(
                Intent::from_component(&manifest_component(filters)).uri,
                expected
            );
        }
    }
    #[test]
    fn hook_targets_exact_overload_and_preserves_original_return() {
        let method = Method {
            is_native: false,
            name: "onCreate".into(),
            arguments: vec!["android.os.Bundle".into()],
            returns: "void".into(),
        };
        let source = hook("com.test.MainActivity", &method);
        assert!(source.contains(".overload(\"android.os.Bundle\")"));
        assert!(source.contains("method.call(this, ...args)"));
        assert!(source.contains("return result"));
    }
}
