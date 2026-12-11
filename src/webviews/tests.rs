use super::*;
fn put(base: &Path, file: &str, code: &str) {
    let path = base.join("Decompiler").join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, code).unwrap();
}
#[test]
fn detects_bound_java_kotlin_subclasses_and_xml_without_strings_or_unrelated_types() {
    let temp = tempfile::tempdir().unwrap();
    let b = temp.path();
    put(
        b,
        "sources/app/Main.java",
        r#"package app;
import android.webkit.WebView;
class Main {
  WebView browser;
  void setup() { browser = new WebView(context); browser.loadUrl("https://fixture.invalid"); }
  String misleading = "WebView notAView = new WebView(context)";
  // WebView comment = new WebView(context);
  /* android.webkit.WebView ignored; */
}
"#,
    );
    put(
        b,
        "sources/app/Custom.java",
        "package app; import android.webkit.WebView; class Custom extends WebView { Custom(Object c) { super(c); } }",
    );
    put(
        b,
        "sources/app/Child.java",
        "package app; class Child extends Custom { }",
    );
    put(
        b,
        "sources/app/Kotlin.kt",
        "package app\nimport android.webkit.WebView as Browser\nclass Kotlin { fun make() { val view = Browser(context); val nested = Child(context) } }\n",
    );
    put(
        b,
        "sources/other/WebView.java",
        "package other; public class WebView {} ",
    );
    put(
        b,
        "sources/other/False.java",
        "package other; class False { WebView fake; android.webkit.WebView real; } ",
    );
    put(
        b,
        "resources/res/layout/main.xml",
        r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"><WebView android:id="@+id/browser"/><app.Child/><view class="android.webkit.WebView"/><TextView android:text="WebView"/></LinearLayout>"#,
    );
    let report = analyze(b, &AtomicBool::new(false)).unwrap();
    assert!(report.complete);
    assert_eq!(report.scanned_files, 7);
    assert!(report.entries.iter().any(|e| e.owner == "app.Main"
        && e.kind == "construction"
        && e.symbol.as_deref() == Some("browser")));
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.file.ends_with("Kotlin.kt") && e.view_type == FRAMEWORK)
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.file.ends_with("Kotlin.kt") && e.view_type == "app.Child")
    );
    assert_eq!(
        report
            .entries
            .iter()
            .filter(|e| e.kind == "XML layout")
            .count(),
        3
    );
    assert!(!report.entries.iter().any(|e| {
        e.symbol
            .as_deref()
            .is_some_and(|s| matches!(s, "fake" | "comment" | "ignored" | "notAView"))
    }));
    assert_eq!(
        report
            .entries
            .iter()
            .filter(|e| e.file.ends_with("False.java"))
            .count(),
        1
    );
    assert_eq!(
        report
            .entries
            .iter()
            .filter(|e| e.file.ends_with("Main.java"))
            .count(),
        2
    );
    let saved = load(b).unwrap().unwrap();
    assert_eq!(saved.entries.len(), report.entries.len());
    for item in &report.entries {
        let source = crate::source::read(&b.join("Decompiler"), &item.file).unwrap();
        assert_eq!(source.source_hash(), item.source_hash);
        assert!(item.line <= source.code.len());
    }
}
#[test]
fn rescans_remove_stale_entries_missing_source_is_explicit_and_cancel_preserves_inventory() {
    let temp = tempfile::tempdir().unwrap();
    let b = temp.path();
    let cancel = AtomicBool::new(false);
    let missing = analyze(b, &cancel).unwrap();
    assert!(!missing.complete);
    assert!(missing.entries.is_empty());
    put(
        b,
        "sources/Main.java",
        "class Main { android.webkit.WebView real; }",
    );
    let first = analyze(b, &cancel).unwrap();
    assert_eq!(first.entries.len(), 1);
    let previous = fs::read(b.join("Static/webviews.json")).unwrap();
    cancel.store(true, Ordering::Relaxed);
    assert!(analyze(b, &cancel).is_err());
    assert_eq!(fs::read(b.join("Static/webviews.json")).unwrap(), previous);
    cancel.store(false, Ordering::Relaxed);
    put(
        b,
        "sources/Main.java",
        "class Main { String text = \"android.webkit.WebView\"; }",
    );
    assert!(analyze(b, &cancel).unwrap().entries.is_empty());
}
#[test]
fn wildcard_imports_shadowed_names_and_character_positions() {
    let temp = tempfile::tempdir().unwrap();
    let b = temp.path();
    put(
        b,
        "sources/a/Use.java",
        "package a; import android.webkit.*; class Use {\n\tWebView browser;\n}",
    );
    put(
        b,
        "sources/b/Use.java",
        "package b; import android.webkit.*; class WebView {} class Use { WebView fake; }",
    );
    let report = scan(b, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.entries.len(), 1);
    assert_eq!(report.entries[0].line, 2);
    assert_eq!(report.entries[0].column, 5);
}
#[test]
fn oversized_or_invalid_files_are_reported_and_never_silently_claim_complete() {
    let temp = tempfile::tempdir().unwrap();
    let b = temp.path();
    put(
        b,
        "sources/Good.java",
        "class Good { android.webkit.WebView real; }",
    );
    put(b, "sources/Large.java", &"x".repeat(MAX_FILE as usize + 1));
    put(b, "resources/res/layout/bad.xml", "<WebView");
    let report = scan(b, &AtomicBool::new(false)).unwrap();
    assert!(!report.complete);
    assert_eq!(report.skipped_files, 2);
    assert_eq!(report.entries.len(), 1);
}
#[cfg(unix)]
#[test]
fn source_symlinks_cannot_read_outside_application() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let b = temp.path();
    put(b, "sources/Main.java", "class Main {} ");
    fs::write(
        outside.path().join("secret.java"),
        "class Secret { android.webkit.WebView secret; }",
    )
    .unwrap();
    symlink(outside.path(), b.join("Decompiler/sources/external")).unwrap();
    let report = scan(b, &AtomicBool::new(false)).unwrap();
    assert!(report.entries.is_empty());
}
#[test]
fn detects_static_type_calls_but_not_class_literals() {
    let temp = tempfile::tempdir().unwrap();
    put(
        temp.path(),
        "sources/Main.java",
        "import android.webkit.WebView; class Main { void test(){ WebView.setWebContentsDebuggingEnabled(true); Class<?> c=WebView.class; } }",
    );
    let report = scan(temp.path(), &AtomicBool::new(false)).unwrap();
    assert_eq!(report.entries.len(), 1);
    assert_eq!(report.entries[0].view_type, FRAMEWORK);
}
