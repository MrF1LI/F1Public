use super::annotation_tests::Fixture;
use serde_json::json;
use std::path::Path;

#[tokio::test(flavor = "current_thread")]
async fn parallel_annotation_saves_preserve_both_ranges_and_leave_auditable_receipts() {
    let f = Fixture::new();
    let app =
        f.ws.application(&f.request.project, f.request.package.as_deref())
            .unwrap();
    let source =
        f.ws.source(&app, Path::new("sources/MainActivity.java"))
            .unwrap();
    let session = f.session();
    session.invoke("read_file", json!({"package":null,"file":"sources/MainActivity.java","start_line":1,"end_line":100})).await.unwrap();
    let input = |quote, description| json!({"package":null,"file":"sources/MainActivity.java","source_hash":source.source_hash(),"quote":quote,"category":"interesting","description":description});
    let (first, second) = tokio::join!(
        session.invoke(
            "annotate_code",
            input(
                "    public final void KLOW() {",
                "Stores the current date in preferences."
            )
        ),
        session.invoke(
            "annotate_code",
            input(
                "        editor.apply();",
                "Persists the pending preferences asynchronously."
            )
        )
    );
    assert!(first.unwrap()["created"] == true && second.unwrap()["created"] == true);
    assert_eq!(
        f.ws.annotations(&app, Path::new("sources/MainActivity.java"))
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        f.ws.source(&app, Path::new("sources/MainActivity.java"))
            .unwrap()
            .source_hash(),
        source.source_hash()
    );
    let receipt = session.diagnostics();
    assert_eq!(receipt.annotations_created, 2);
    assert_eq!(receipt.annotation_failures, 0);
    assert_eq!(receipt.tool_calls.len(), 3);
    let json = serde_json::to_string(&receipt).unwrap();
    assert!(!json.contains("Stores the current date") && !json.contains("editor.apply()"));
}
