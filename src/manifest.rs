use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    path::Path,
    sync::OnceLock,
};
const ANDROID: &str = "http://schemas.android.com/apk/res/android";
fn attr<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.attribute((ANDROID, name))
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct IntentFilter {
    pub actions: Vec<String>,
    pub categories: Vec<String>,
    pub data: Vec<BTreeMap<String, String>>,
    pub attributes: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Component {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(rename = "isExported")]
    pub exported: String,
    #[serde(rename = "exportedSource")]
    pub exported_source: String,
    #[serde(rename = "intentFilters")]
    pub filters: Vec<IntentFilter>,
    pub attributes: BTreeMap<String, String>,
    pub notes: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Permission {
    pub permission: String,
    pub status: String,
    pub info: String,
    pub description: String,
    #[serde(rename = "protectionLevel")]
    pub protection_level: String,
}
pub fn full_name(package: &str, name: &str) -> String {
    if name.starts_with('.') {
        format!("{package}{name}")
    } else if !name.contains('.') {
        format!("{package}.{name}")
    } else {
        name.into()
    }
}
fn attributes(node: roxmltree::Node<'_, '_>) -> BTreeMap<String, String> {
    node.attributes()
        .filter(|a| a.namespace() == Some(ANDROID))
        .map(|a| (a.name().into(), a.value().into()))
        .collect()
}
fn platform() -> &'static HashMap<String, Permission> {
    static DATA: OnceLock<HashMap<String, Permission>> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/android-permissions.json"))
            .expect("Bundled Android permission catalog is valid")
    })
}
fn resolve(value: &str, resources: &HashMap<String, String>) -> String {
    resources
        .get(value)
        .cloned()
        .unwrap_or_else(|| value.into())
}
fn protection_level(value: &str) -> String {
    if let Ok(number) = value
        .strip_prefix("0x")
        .map(|s| u32::from_str_radix(s, 16))
        .unwrap_or_else(|| value.parse())
    {
        return match number & 15 {
            0 => "normal",
            1 => "dangerous",
            2 => "signature",
            3 => "signatureOrSystem",
            4 => "internal",
            _ => "unknown",
        }
        .into();
    }
    value.split('|').next().unwrap_or("normal").into()
}
pub fn parse(
    xml: &str,
    resources: &HashMap<String, String>,
) -> Result<(Vec<Component>, Vec<Permission>)> {
    let doc =
        roxmltree::Document::parse(xml).context("Cannot parse decoded AndroidManifest.xml")?;
    let manifest = doc.root_element();
    let package = manifest
        .attribute("package")
        .context("Manifest has no package")?;
    let target = manifest
        .children()
        .find(|n| n.has_tag_name("uses-sdk"))
        .and_then(|n| attr(n, "targetSdkVersion").or_else(|| attr(n, "minSdkVersion")))
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1);
    let mut components = vec![];
    if let Some(application) = manifest.children().find(|n| n.has_tag_name("application")) {
        for node in application.children().filter(|n| {
            matches!(
                n.tag_name().name(),
                "activity" | "activity-alias" | "service" | "receiver" | "provider"
            )
        }) {
            let Some(name) = attr(node, "name") else {
                continue;
            };
            let filters: Vec<_> = node
                .children()
                .filter(|n| n.has_tag_name("intent-filter"))
                .map(|filter| IntentFilter {
                    actions: filter
                        .children()
                        .filter(|n| n.has_tag_name("action"))
                        .filter_map(|n| attr(n, "name").map(str::to_owned))
                        .collect(),
                    categories: filter
                        .children()
                        .filter(|n| n.has_tag_name("category"))
                        .filter_map(|n| attr(n, "name").map(str::to_owned))
                        .collect(),
                    data: filter
                        .children()
                        .filter(|n| n.has_tag_name("data"))
                        .map(attributes)
                        .collect(),
                    attributes: attributes(filter),
                })
                .collect();
            let kind = node.tag_name().name();
            let mut notes = vec![];
            let (exported, source) = if let Some(value) = attr(node, "exported") {
                let value = resolve(value, resources);
                (
                    match value.as_str() {
                        "true" | "1" => "Yes",
                        "false" | "0" => "No",
                        _ => {
                            notes.push(format!("Unresolved exported value: {value}"));
                            "Unknown"
                        }
                    }
                    .to_owned(),
                    "explicit".to_owned(),
                )
            } else {
                if kind != "provider" && !filters.is_empty() && target >= 31 {
                    notes.push("Missing explicit android:exported with intent filters: invalid for target SDK 31+ installation on Android 12+.".into());
                }
                if kind == "provider" {
                    notes.push("Provider defaults depend on target SDK and device API; API 16 and earlier treat providers as exported.".into());
                }
                (
                    if if kind == "provider" {
                        target < 17
                    } else {
                        !filters.is_empty()
                    } {
                        "Yes"
                    } else {
                        "No"
                    }
                    .into(),
                    "manifest default".into(),
                )
            };
            let mut attrs = attributes(node);
            if kind == "activity-alias" {
                notes.push(
                    "Activity alias; intent filters and export settings belong to the alias."
                        .into(),
                );
                if let Some(target) = attrs.get_mut("targetActivity") {
                    *target = full_name(package, target);
                }
            }
            components.push(Component {
                kind: kind.into(),
                name: full_name(package, name),
                exported,
                exported_source: source,
                filters,
                attributes: attrs,
                notes,
            });
        }
    }
    let activities: std::collections::HashSet<_> = components
        .iter()
        .filter(|c| c.kind == "activity")
        .map(|c| c.name.clone())
        .collect();
    for alias in components.iter_mut().filter(|c| c.kind == "activity-alias") {
        match alias.attributes.get("targetActivity") {
            Some(target) if activities.contains(target) => {
                alias.notes.push(format!("Target activity: {target}"))
            }
            Some(target) => alias
                .notes
                .push(format!("Target activity is not declared: {target}")),
            None => alias
                .notes
                .push("Activity alias has no targetActivity declaration.".into()),
        }
    }
    let custom: HashMap<_, _> = manifest
        .children()
        .filter(|n| n.has_tag_name("permission"))
        .filter_map(|node| {
            let name = attr(node, "name")?;
            let protection = attr(node, "protectionLevel").unwrap_or("normal");
            Some((
                name.to_owned(),
                Permission {
                    permission: name.into(),
                    status: protection_level(protection),
                    protection_level: protection.into(),
                    info: attr(node, "label")
                        .map(|s| resolve(s, resources))
                        .unwrap_or_else(|| "App-defined permission".into()),
                    description: attr(node, "description")
                        .map(|s| resolve(s, resources))
                        .unwrap_or_else(|| {
                            "Permission declared by this application's manifest.".into()
                        }),
                },
            ))
        })
        .collect();
    let mut permissions = vec![];
    for node in manifest.children().filter(|n| {
        matches!(
            n.tag_name().name(),
            "uses-permission" | "uses-permission-sdk-23" | "uses-permission-sdk-m"
        )
    }) {
        if let Some(name) = attr(node, "name") {
            if permissions
                .iter()
                .any(|p: &Permission| p.permission == name)
            {
                continue;
            }
            permissions.push(platform().get(name).or_else(|| custom.get(name)).cloned().unwrap_or_else(|| Permission {permission:name.into(),status:"unknown".into(),protection_level:"unknown".into(),info:"Unknown permission".into(),description:"Not declared by this app and absent from the bundled Android API 36 reference.".into()}));
        }
    }
    Ok((components, permissions))
}
fn resources(base: &Path) -> HashMap<String, String> {
    let mut values = HashMap::new();
    if let Ok(entries) = fs::read_dir(base.join("Decompiler/resources/res/values")) {
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().is_none_or(|s| s != "xml")
                || fs::symlink_metadata(&path)
                    .is_ok_and(|m| !m.file_type().is_file() || m.len() > 2 * 1024 * 1024)
                || fs::canonicalize(&path)
                    .is_ok_and(|p| fs::canonicalize(base).is_ok_and(|b| !p.starts_with(b)))
            {
                continue;
            }
            if let Ok(text) = fs::read_to_string(path)
                && let Ok(doc) = roxmltree::Document::parse(&text)
            {
                for n in doc.root_element().children().filter(|n| n.is_element()) {
                    if let Some(name) = n.attribute("name") {
                        let text = n
                            .descendants()
                            .filter(|n| n.is_text())
                            .filter_map(|n| n.text())
                            .collect::<String>();
                        values.insert(format!("@{}/{name}", n.tag_name().name()), text);
                    }
                }
            }
        }
    }
    values
}
fn save(path: &Path, data: &impl Serialize) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("No output directory")?)?;
    file.write_all(&serde_json::to_vec_pretty(data)?)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub fn inspect(base: &Path) -> Result<(Vec<Component>, Vec<Permission>)> {
    let path = base.join("Decompiler/resources/AndroidManifest.xml");
    ensure!(
        fs::metadata(&path)?.is_file() && fs::metadata(&path)?.len() <= 8 * 1024 * 1024,
        "Decoded manifest is too large"
    );
    ensure!(
        fs::canonicalize(&path)?.starts_with(fs::canonicalize(base)?),
        "Manifest resolves outside this application"
    );
    parse(&fs::read_to_string(&path)?, &resources(base))
}
/// Resolve the launchable manifest component, preserving alias identity for `am start -n`.
pub fn launcher_from_xml(xml: &str, resources: &HashMap<String, String>) -> Result<Option<String>> {
    let doc = roxmltree::Document::parse(xml)?;
    let manifest = doc.root_element();
    let package = manifest
        .attribute("package")
        .context("Manifest has no package")?;
    let Some(application) = manifest.children().find(|n| n.has_tag_name("application")) else {
        return Ok(None);
    };
    let enabled = |node: roxmltree::Node<'_, '_>| {
        attr(node, "enabled")
            .map(|v| resolve(v, resources))
            .is_none_or(|v| matches!(v.as_str(), "true" | "1"))
    };
    if !enabled(application) {
        return Ok(None);
    }
    let mut declared = std::collections::HashSet::new();
    for node in application.children().filter(|n| n.is_element()) {
        if node.has_tag_name("activity")
            && let Some(name) = attr(node, "name")
        {
            declared.insert(full_name(package, name));
        }
        if !matches!(node.tag_name().name(), "activity" | "activity-alias") || !enabled(node) {
            continue;
        }
        if attr(node, "exported")
            .is_some_and(|v| matches!(resolve(v, resources).as_str(), "false" | "0"))
        {
            continue;
        }
        if node.has_tag_name("activity-alias")
            && !attr(node, "targetActivity")
                .is_some_and(|target| declared.contains(&full_name(package, target)))
        {
            continue;
        }
        let launchable = node
            .children()
            .filter(|n| n.has_tag_name("intent-filter"))
            .any(|filter| {
                filter.children().any(|n| {
                    n.has_tag_name("action")
                        && attr(n, "name") == Some("android.intent.action.MAIN")
                }) && filter.children().any(|n| {
                    n.has_tag_name("category")
                        && attr(n, "name") == Some("android.intent.category.LAUNCHER")
                })
            });
        if launchable && let Some(name) = attr(node, "name") {
            return Ok(Some(full_name(package, name)));
        }
    }
    Ok(None)
}
pub fn launcher(base: &Path) -> Result<Option<String>> {
    let relative = Path::new("resources/AndroidManifest.xml");
    let source = crate::source::path(&base.join("Decompiler"), relative)?;
    ensure!(
        fs::metadata(&source)?.len() <= 8 * 1024 * 1024,
        "Decoded manifest is too large"
    );
    launcher_from_xml(&fs::read_to_string(source)?, &resources(base))
}
fn enrich_launcher_metadata(base: &Path) -> Result<()> {
    let path = base.join("Static/app_info.json");
    if !path.exists() {
        return Ok(());
    }
    ensure!(
        fs::symlink_metadata(&path)?.is_file()
            && fs::metadata(&path)?.len() <= 2 * 1024 * 1024
            && fs::canonicalize(&path)?.starts_with(fs::canonicalize(base)?),
        "Invalid application metadata"
    );
    let mut info: crate::analysis::AppInfo = serde_json::from_slice(&fs::read(&path)?)?;
    if info.launcher.as_ref().is_none_or(|s| s.trim().is_empty())
        && let Some(name) = launcher(base)?
    {
        info.launcher = Some(name);
        save(&path, &info)?;
    }
    Ok(())
}
pub fn analyze(base: &Path) -> Result<(Vec<Component>, Vec<Permission>)> {
    let result = inspect(base)?;
    fs::create_dir_all(base.join("Static"))?;
    save(&base.join("Static/components.json"), &result.0)?;
    save(&base.join("Static/permissions.json"), &result.1)?;
    enrich_launcher_metadata(base)?;
    Ok(result)
}
pub fn load(base: &Path) -> Result<(Vec<Component>, Vec<Permission>)> {
    let manifest = base.join("Decompiler/resources/AndroidManifest.xml");
    let components = base.join("Static/components.json");
    let permissions = base.join("Static/permissions.json");
    if components.is_file()
        && permissions.is_file()
        && fs::metadata(&components)?.modified()? >= fs::metadata(&manifest)?.modified()?
        && fs::metadata(&permissions)?.modified()? >= fs::metadata(&manifest)?.modified()?
    {
        let mut cached: Vec<Component> = serde_json::from_slice(&fs::read(components)?)?;
        for component in &mut cached {
            if component.attributes.contains_key("targetActivity") {
                component.kind = "activity-alias".into();
            }
        }
        return Ok((cached, serde_json::from_slice(&fs::read(permissions)?)?));
    }
    analyze(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    const XML: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-sdk android:targetSdkVersion="34"/><uses-permission android:name="android.permission.INTERNET"/><uses-permission android:name="android.permission.READ_CONTACTS"/><permission android:name="com.test.PRIVATE" android:protectionLevel="signature" android:label="@string/label" android:description="@string/description"/><uses-permission android:name="com.test.PRIVATE"/><uses-permission android:name="other.UNKNOWN"/><application><activity android:name=".Main" android:exported="true"><intent-filter android:priority="10"><action android:name="android.intent.action.VIEW"/><category android:name="android.intent.category.DEFAULT"/><data android:scheme="https" android:host="test.example" android:pathPrefix="/open"/></intent-filter></activity><activity-alias android:name="Alias" android:targetActivity=".Main" android:exported="false"/><service android:name="Worker"/><receiver android:name="com.test.Receiver"><intent-filter><action android:name="CUSTOM"/></intent-filter></receiver><provider android:name=".Provider" android:authorities="com.test.provider"/><service android:name="ResourceService" android:exported="@bool/is_public"/></application></manifest>"#;
    #[test]
    fn components_names_filters_exports_and_permissions() {
        let resources = HashMap::from([
            ("@bool/is_public".into(), "true".into()),
            ("@string/label".into(), "private access".into()),
            (
                "@string/description".into(),
                "App-defined description".into(),
            ),
        ]);
        let (components, permissions) = parse(XML, &resources).unwrap();
        assert_eq!(components.len(), 6);
        assert_eq!(components[0].name, "com.test.Main");
        assert_eq!(components[0].exported, "Yes");
        assert_eq!(components[0].filters[0].data[0]["pathPrefix"], "/open");
        assert_eq!(
            components[0].filters[0].categories[0],
            "android.intent.category.DEFAULT"
        );
        assert_eq!(components[1].kind, "activity-alias");
        assert_eq!(components[1].attributes["targetActivity"], "com.test.Main");
        assert_eq!(components[1].exported, "No");
        assert_eq!(components[2].exported, "No");
        assert_eq!(components[3].exported, "Yes");
        assert!(!components[3].notes.is_empty());
        assert_eq!(components[4].exported, "No");
        assert_eq!(components[5].exported, "Yes");
        assert_eq!(permissions[0].status, "normal");
        assert_eq!(permissions[1].status, "dangerous");
        assert!(permissions[0].description.contains("network"));
        assert_eq!(permissions[2].info, "private access");
        assert_eq!(permissions[2].status, "signature");
        assert_eq!(permissions[3].status, "unknown");
        let old = XML.replace("targetSdkVersion=\"34\"", "targetSdkVersion=\"16\"");
        assert_eq!(parse(&old, &resources).unwrap().0[4].exported, "Yes");
        let unresolved = parse(XML, &HashMap::new()).unwrap();
        assert_eq!(unresolved.0[5].exported, "Unknown");
    }
    #[test]
    fn existing_project_analysis_is_saved_and_refreshed() {
        let temp = tempfile::tempdir().unwrap();
        let resources = temp.path().join("Decompiler/resources");
        fs::create_dir_all(&resources).unwrap();
        fs::write(resources.join("AndroidManifest.xml"), XML).unwrap();
        let (components, permissions) = load(temp.path()).unwrap();
        assert_eq!(components.len(), 6);
        assert_eq!(permissions.len(), 4);
        assert!(temp.path().join("Static/components.json").is_file());
        assert!(temp.path().join("Static/permissions.json").is_file());
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(temp.path().join("Static/components.json")).unwrap())
                .unwrap();
        assert_eq!(raw[0]["type"], "activity");
        assert_eq!(raw[0]["isExported"], "Yes");
        fs::remove_file(temp.path().join("Static/components.json")).unwrap();
        assert_eq!(load(temp.path()).unwrap().0.len(), 6);
        assert!(parse("not xml", &HashMap::new()).is_err());
    }
}
#[cfg(test)]
mod alias_tests {
    use super::*;
    const XML: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="false"/><activity-alias android:name=".Launcher" android:targetActivity=".Main" android:exported="true"><intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity-alias></application></manifest>"#;
    #[test]
    fn alias_has_own_filters_launch_identity_and_real_source_target() {
        let (components, _) = parse(XML, &HashMap::new()).unwrap();
        assert_eq!(components[1].kind, "activity-alias");
        assert_eq!(components[1].attributes["targetActivity"], "com.test.Main");
        assert!(components[0].filters.is_empty());
        assert_eq!(
            launcher_from_xml(XML, &HashMap::new()).unwrap().as_deref(),
            Some("com.test.Launcher")
        );
        let target = crate::dynamic::component::Target {
            package: "com.test".into(),
            component: components[1].clone(),
            intent: Default::default(),
        };
        assert_eq!(target.class_name(), "com.test.Main");
        let args = crate::dynamic::component::intent_args(&target).unwrap();
        assert!(args.contains(&crate::device::quote("com.test/com.test.Launcher")));
    }
    #[test]
    fn disabled_dangling_or_split_filters_are_not_launchers() {
        for xml in [
            XML.replace(
                "android:name=\".Launcher\"",
                "android:name=\".Launcher\" android:enabled=\"false\"",
            ),
            XML.replace("<application>", "<application android:enabled=\"false\">"),
            XML.replace("targetActivity=\".Main\"", "targetActivity=\".Missing\""),
            XML.replace("/><category", "/></intent-filter><intent-filter><category"),
        ] {
            assert!(launcher_from_xml(&xml, &HashMap::new()).unwrap().is_none());
        }
    }
    #[test]
    fn missing_badging_launcher_is_enriched_and_readonly_info_does_not_write() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        fs::create_dir_all(base.join("Static")).unwrap();
        fs::create_dir_all(base.join("Decompiler/resources")).unwrap();
        fs::write(base.join("Decompiler/resources/AndroidManifest.xml"), XML).unwrap();
        let info = crate::analysis::AppInfo {
            package: "com.test".into(),
            ..Default::default()
        };
        save(&base.join("Static/app_info.json"), &info).unwrap();
        save(
            &base.join("Static/file_info.json"),
            &crate::analysis::FileInfo::default(),
        )
        .unwrap();
        let original = fs::read(base.join("Static/app_info.json")).unwrap();
        let project: crate::store::Project=serde_json::from_value(serde_json::json!({"version":2,"name":"Alias","path":base,"created_at":"2026-11-30T00:00:00Z","modified_at":"2026-11-30T00:00:00Z","apks":[{"name":"file.apk","package":"com.test","file":"file.apk","size":0}]})).unwrap();
        let ws = crate::api::Workspace::with_store(crate::store::Store {
            index: base.join("registry.json"),
            default_root: base.join("projects"),
        });
        let application = crate::api::Application {
            apk: project.apks[0].clone(),
            project,
            base: base.into(),
        };
        let app = ws.info_readonly(&application).unwrap();
        assert_eq!(app.app.launcher.as_deref(), Some("com.test.Launcher"));
        assert_eq!(
            fs::read(base.join("Static/app_info.json")).unwrap(),
            original
        );
        analyze(base).unwrap();
        let saved: crate::analysis::AppInfo =
            serde_json::from_slice(&fs::read(base.join("Static/app_info.json")).unwrap()).unwrap();
        assert_eq!(saved.launcher.as_deref(), Some("com.test.Launcher"));
        let source = base.join("Decompiler/sources/com/test");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("Main.java"), "class Main {}").unwrap();
        assert!(
            crate::source::component(&base.join("Decompiler"), "com.test", &app.components[1])
                .unwrap()
                .ends_with("Main.java")
        );
    }
}
