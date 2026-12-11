use super::*;
#[test]
fn cvss_vectors_and_severity_follow_base_metrics() {
    for (v, score) in [
        ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H", 9.8),
        ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H", 10.),
        ("CVSS:3.1/AV:N/AC:L/PR:N/UI:R/S:C/C:L/I:L/A:N", 6.1),
        ("CVSS:3.1/AV:L/AC:H/PR:H/UI:R/S:U/C:N/I:N/A:N", 0.),
    ] {
        assert_eq!(cvss::base(v).unwrap(), score);
    }
    assert!(cvss::base("CVSS:3.1/AV:N/AV:L").is_err());
    assert!(cvss::base("CVSS:4.0/AV:N").is_err());
    let mut data = input();
    data.cvss_score = 8.;
    assert!(data.validate().is_err());
    data.cvss_score = 9.8;
    data.cvss_vector = Some("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H".into());
    assert!(data.validate().is_err());
}
fn input() -> Input {
    Input {
        name: "Unsafe query".into(),
        severity: Severity::Critical,
        cvss_score: 9.8,
        cvss_vector: Some("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H".into()),
        description: "## Impact\n\nSource-supported issue; runtime validation pending.".into(),
    }
}
pub(crate) fn fixture() -> (
    tempfile::TempDir,
    crate::api::Workspace,
    crate::api::Application,
) {
    let temp = tempfile::tempdir().unwrap();
    let store = crate::store::Store {
        index: temp.path().join("index"),
        default_root: temp.path().join("projects"),
    };
    let mut project = store.create("Fixture", &store.default_root, &[]).unwrap();
    let base = project.path.join("Android/com.test");
    std::fs::create_dir_all(base.join("Decompiler/sources")).unwrap();
    std::fs::write(
        base.join("Decompiler/sources/Main.java"),
        "class Main {\n String query = input;\n}\n",
    )
    .unwrap();
    project.apks.push(crate::store::Apk {
        name: "fixture.apk".into(),
        package: "com.test".into(),
        file: "Android/com.test/file.apk".into(),
        size: 0,
    });
    let ws = crate::api::Workspace::with_store(store);
    let app = ws.application(&project, Some("com.test")).unwrap();
    (temp, ws, app)
}
#[test]
fn shared_api_checks_evidence_deduplicates_and_rejects_stale_edits() {
    let (_temp, ws, app) = fixture();
    let file = std::path::Path::new("sources/Main.java");
    let source = ws.source(&app, file).unwrap();
    let quote = " String query = input;";
    assert!(
        ws.save_vulnerability(
            &app,
            input(),
            crate::api::SourceQuote::new(file, "stale", quote),
            "user",
            None
        )
        .is_err()
    );
    let saved = ws
        .save_vulnerability(
            &app,
            input(),
            crate::api::SourceQuote::new(file, &source.source_hash(), quote),
            "user",
            None,
        )
        .unwrap();
    assert_eq!(saved.evidence.start_line, 2);
    assert_eq!(saved.evidence.end_line, 2);
    assert_eq!(saved.evidence.file, "sources/Main.java");
    let duplicate = ws
        .save_vulnerability(
            &app,
            input(),
            crate::api::SourceQuote::new(file, &source.source_hash(), quote),
            "ai",
            None,
        )
        .unwrap();
    assert_eq!(duplicate.id, saved.id);
    assert_eq!(ws.vulnerabilities(&app).unwrap().findings.len(), 1);
    let mut low = input();
    low.name = "Local disclosure".into();
    low.severity = Severity::Low;
    low.cvss_score = 3.1;
    low.cvss_vector = None;
    let low = ws
        .save_vulnerability(
            &app,
            low,
            crate::api::SourceQuote::new(file, &source.source_hash(), quote),
            "user",
            None,
        )
        .unwrap();
    let inventory = ws.vulnerabilities(&app).unwrap();
    assert_eq!(inventory.sorted()[0].id, saved.id);
    assert!(ws.remove_vulnerability(&app, low.id, "stale").is_err());
    ws.remove_vulnerability(&app, low.id, &low.revision())
        .unwrap();
    let mut changed = input();
    changed.description = "Revised evidence interpretation".into();
    let changed = ws
        .save_vulnerability(
            &app,
            changed,
            crate::api::SourceQuote::new(file, &source.source_hash(), quote),
            "user",
            Some((saved.id, &saved.revision())),
        )
        .unwrap();
    assert_ne!(changed.revision(), saved.revision());
    assert!(
        ws.remove_vulnerability(&app, saved.id, &saved.revision())
            .is_err()
    );
    std::fs::write(&source.path, "class Changed {}\n").unwrap();
    assert!(
        ws.save_vulnerability(
            &app,
            input(),
            crate::api::SourceQuote::new(file, &source.source_hash(), quote),
            "user",
            None
        )
        .is_err()
    );
}
#[test]
fn report_is_persisted_and_renders_escaped_missing_capabilities() {
    let (_temp, ws, app) = fixture();
    let report = ScanReport {
        version: 1,
        id: "fixture".into(),
        package: "com.test".into(),
        status: "Incomplete".into(),
        coverage: "Only reachable Java reviewed; native code unreviewed.".into(),
        files_read: 1,
        findings_saved: 0,
        missing_tools: vec![Gap {
            name: "Native | disassembly".into(),
            reason: "Needed to inspect JNI\nimplementation".into(),
        }],
        finished_at: chrono::Utc::now().to_rfc3339(),
    };
    save_report(&app.base, &report).unwrap();
    let saved = ws.vulnerability_report(&app).unwrap().unwrap();
    assert!(saved.markdown().contains("Native \\| disassembly"));
    assert!(saved.markdown().contains("Missing Tools / Functionality"));
}
#[cfg(unix)]
#[test]
fn findings_storage_does_not_follow_external_symlinks() {
    use std::os::unix::fs::symlink;
    let (_temp, ws, app) = fixture();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), app.base.join("Vulnerabilities")).unwrap();
    let source = ws
        .source(&app, std::path::Path::new("sources/Main.java"))
        .unwrap();
    assert!(
        ws.save_vulnerability(
            &app,
            input(),
            crate::api::SourceQuote::new(
                std::path::Path::new("sources/Main.java"),
                &source.source_hash(),
                " String query = input;"
            ),
            "user",
            None
        )
        .is_err()
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}
