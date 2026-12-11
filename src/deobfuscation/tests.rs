use super::*;
use crate::{
    api::Workspace,
    renames::{Class, Graph},
    store::{Apk, Store},
};
use serde_json::json;
fn fixture() -> (tempfile::TempDir, Application) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        index: temp.path().join("index.json"),
        default_root: temp.path().join("projects"),
    };
    let mut p = store.create("Plan", &store.default_root, &[]).unwrap();
    let base = p.path.join("Android/ctf");
    std::fs::create_dir_all(base.join("Decompiler/resources")).unwrap();
    p.apks.push(Apk {
        name: "fixture.apk".into(),
        package: "ctf".into(),
        file: "Android/ctf/file.apk".into(),
        size: 0,
    });
    std::fs::write(base.join("Decompiler/resources/AndroidManifest.xml"),r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="ctf"><application><activity android:name=".Entry" android:exported="true"><intent-filter><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity><service android:name=".Service"/></application></manifest>"#).unwrap();
    (
        temp,
        Application {
            apk: p.apks[0].clone(),
            project: p,
            base,
        },
    )
}
fn graph() -> Graph {
    Graph {
        jadx_version: "fixture".into(),
        apk_hash: "hash".into(),
        classes: vec![
            Class {
                name: "ctf.Entry".into(),
                file: "sources/ctf/Entry.java".into(),
                dependencies: vec!["ctf.a".into(), "androidx.Lib".into()],
            },
            Class {
                name: "ctf.Service".into(),
                file: "sources/ctf/Service.java".into(),
                dependencies: vec!["ctf.a".into()],
            },
            Class {
                name: "ctf.a".into(),
                file: "sources/ctf/a.java".into(),
                dependencies: vec!["ctf.Entry".into(), "ctf.b".into()],
            },
            Class {
                name: "ctf.b".into(),
                file: "sources/ctf/b.java".into(),
                dependencies: vec![],
            },
            Class {
                name: "androidx.Lib".into(),
                file: "sources/androidx/Lib.java".into(),
                dependencies: vec![],
            },
        ],
    }
}
#[test]
fn manifest_and_function_priorities_traverse_dependencies_once_with_library_and_depth_limits() {
    let (_temp, app) = fixture();
    let graph = graph();
    let plan = build_plan(&app, &graph, &Options::default()).unwrap();
    assert_eq!(
        plan.tasks
            .iter()
            .map(|t| t.class.as_str())
            .collect::<Vec<_>>(),
        vec!["ctf.Entry", "ctf.Service", "ctf.a", "ctf.b"]
    );
    assert_eq!(plan.tasks[2].depth, 1);
    assert_eq!(plan.tasks[3].depth, 2);
    let options = Options {
        priorities: vec!["ctf.b#decrypt(Ljava/lang/String;)V".into()],
        max_depth: 0,
        ..Default::default()
    };
    let plan = build_plan(&app, &graph, &options).unwrap();
    assert_eq!(plan.tasks[0].class, "ctf.b");
    assert_eq!(plan.tasks[0].methods, vec!["decrypt(Ljava/lang/String;)V"]);
    assert!(plan.limited);
    let options = Options {
        max_classes: 2,
        ..Default::default()
    };
    assert_eq!(build_plan(&app, &graph, &options).unwrap().tasks.len(), 2);
    let options = Options {
        priorities: vec!["missing.Class".into()],
        ..Default::default()
    };
    assert!(build_plan(&app, &graph, &options).is_err());
}
#[test]
fn proposals_are_identity_bound_and_strictly_validated() {
    let target = json!({"kind":"METHOD","class_name":"ctf.a","short_id":"a(I)I","new_name":""});
    let id = model::identity(&target);
    let c = model::Candidate {
        id: id.clone(),
        name: "a".into(),
        kind: "method".into(),
        target: target.clone(),
    };
    let reply = json!({"summary":"increments input","renames":[{"symbol":id,"new_name":"increment","reason":"returns argument + 1","confidence":0.95}]});
    assert_eq!(
        model::parse(&reply.to_string(), std::slice::from_ref(&c))
            .unwrap()
            .renames
            .len(),
        1
    );
    let mut bad = reply.clone();
    bad["renames"][0]["symbol"] = json!("unknown");
    assert!(model::parse(&bad.to_string(), std::slice::from_ref(&c)).is_err());
    assert!(
        model::parse(
            r#"{"Code":"class Replacement {}"}"#,
            std::slice::from_ref(&c)
        )
        .is_err()
    );
    let mut changed = target;
    changed["new_name"] = json!("alreadyRenamed");
    assert_eq!(id, model::identity(&changed));
    let mut duplicate = reply;
    let repeated = duplicate["renames"][0].clone();
    duplicate["renames"].as_array_mut().unwrap().push(repeated);
    assert!(model::parse(&duplicate.to_string(), &[c]).is_err());
}
#[test]
fn checkpoints_use_job_scoped_stop_tokens_and_reject_symlinked_storage() {
    let (temp, app) = fixture();
    let root = app.decompiler();
    let mut state = Checkpoint {
        version: 1,
        job: "first".into(),
        package: "ctf".into(),
        apk_hash: "hash".into(),
        options: Options::default(),
        status: Status::Running,
        tasks: vec![],
        decisions: vec![],
        missing: vec![],
        limited: false,
        updated_at: String::new(),
        message: String::new(),
    };
    storage::save(&root, &mut state).unwrap();
    assert!(storage::stop(&root).unwrap().contains("Stop requested"));
    assert!(storage::stopped(&root, "first"));
    assert!(!storage::stopped(&root, "next"));
    let workspace = Workspace::with_store(Store {
        index: temp.path().join("index.json"),
        default_root: temp.path().join("projects"),
    });
    assert!(workspace.deobfuscation_status(&app).unwrap().is_some());
    #[cfg(unix)]
    {
        std::fs::remove_file(root.join(".f1-deobfuscation/state.json")).unwrap();
        std::os::unix::fs::symlink(
            temp.path().join("elsewhere"),
            root.join(".f1-deobfuscation/state.json"),
        )
        .unwrap();
        assert!(storage::save(&root, &mut state).is_err());
    }
}
