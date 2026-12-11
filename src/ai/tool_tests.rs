use super::*;
use crate::{
    api::Workspace,
    store::{Apk, Store as ProjectStore},
};
use serde_json::json;
use std::{fs, path::PathBuf};
#[test]
fn project_reads_never_publish_metadata_and_reject_escape_paths_and_writes() {
    let temp = tempfile::tempdir().unwrap();
    let store = ProjectStore {
        index: temp.path().join("index"),
        default_root: temp.path().join("projects"),
    };
    let mut project = store.create("Fixture", &store.default_root, &[]).unwrap();
    let base = project.path.join("Android/com.test");
    fs::create_dir_all(base.join("Static")).unwrap();
    fs::create_dir_all(base.join("Decompiler/resources")).unwrap();
    fs::write(
        base.join("Static/app_info.json"),
        serde_json::to_vec(&crate::analysis::AppInfo::default()).unwrap(),
    )
    .unwrap();
    fs::write(
        base.join("Static/file_info.json"),
        serde_json::to_vec(&crate::analysis::FileInfo::default()).unwrap(),
    )
    .unwrap();
    fs::write(base.join("Decompiler/resources/AndroidManifest.xml"),r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="true"/></application></manifest>"#).unwrap();
    project.apks.push(Apk {
        name: "file.apk".into(),
        package: "com.test".into(),
        file: PathBuf::from("Android/com.test/file.apk"),
        size: 0,
    });
    let ws = Workspace::with_store(store);
    let value = tools::execute(
        &ws,
        &project,
        Some("com.test"),
        "get_static_info",
        json!({"package":null,"section":"components","name":null}),
    )
    .unwrap();
    assert_eq!(value[0]["name"], "com.test.Main");
    assert!(!base.join("Static/components.json").exists());
    assert!(!base.join("Static/permissions.json").exists());
    assert!(
        tools::execute(
            &ws,
            &project,
            Some("com.test"),
            "get_static_info",
            json!({"package":"com.other","section":"app","name":null})
        )
        .is_err()
    );
    assert!(tools::execute(&ws, &project, None, "save_report", json!({"code":"bad"})).is_err());
    assert!(!project.path.join("Report").exists());
    for file in [
        "../../outside",
        "/etc/passwd",
        "resources/../../project.json",
    ] {
        assert!(
            tools::execute(
                &ws,
                &project,
                None,
                "read_file",
                json!({"package":null,"file":file,"start_line":1,"end_line":2})
            )
            .is_err()
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            temp.path().join("index"),
            base.join("Decompiler/resources/link"),
        )
        .unwrap();
        assert!(
            tools::execute(
                &ws,
                &project,
                None,
                "read_file",
                json!({"package":null,"file":"resources/link","start_line":1,"end_line":1})
            )
            .is_err()
        );
    }
    #[cfg(unix)]
    {
        let decompiler = base.join("Decompiler");
        fs::rename(&decompiler, base.join("original-decompiler")).unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("private.java"), "private data").unwrap();
        std::os::unix::fs::symlink(&outside, &decompiler).unwrap();
        assert!(
            tools::execute(
                &ws,
                &project,
                None,
                "search_project",
                json!({"package":null,"query":"private","filenames":false})
            )
            .is_err()
        );
    }
}

#[test]
fn read_tool_catalog_has_unique_names_and_strict_argument_contracts() {
    let definitions = tools::definitions();
    let mut names = std::collections::HashSet::new();
    for definition in definitions {
        assert!(names.insert(definition.name));
        assert!(!definition.description.trim().is_empty());
        assert!(definition.read_only);
        assert_eq!(definition.parameters["additionalProperties"], false);
        let properties = definition.parameters["properties"].as_object().unwrap();
        let required = definition.parameters["required"].as_array().unwrap();
        assert_eq!(properties.len(), required.len());
        for key in required {
            assert!(properties.contains_key(key.as_str().unwrap()));
        }
    }
}
