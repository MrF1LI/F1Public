use super::*;
use std::{fs, sync::atomic::Ordering};
struct Fixture {
    _temp: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    cancel: AtomicBool,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("Android/com.test");
        let root = base.join("Decompiler");
        fs::create_dir_all(root.join("sources/com/test")).unwrap();
        Self {
            _temp: temp,
            base,
            root,
            cancel: AtomicBool::new(false),
        }
    }
    fn write(&self, name: &str, code: &str) {
        fs::write(self.root.join("sources/com/test").join(name), code).unwrap()
    }
    fn scan(&self) -> Inventory {
        scan(&self.root, &self.cancel, |_, _| {}).unwrap()
    }
}
#[test]
fn retrofit_annotations_constants_and_exact_configuration_bindings() {
    let f = Fixture::new();
    f.write(
        "Config.java",
        r#"package com.test;
public class Config {
 public static final String HOST = "https://api.example.test/";
 public static final String BASE = HOST + "mobile/";
 public static final String ROUTE = "v1/clients/test/example";
}"#,
    );
    f.write(
        "Service.java",
        r#"package com.test;
import retrofit2.http.*;
public interface Service {
 // @GET("not/real")
 @POST(Config.ROUTE)
 Call<String> login(@Body String body);
 @GET(value = "/v2/api/test")
 Call<String> status();
 @HTTP(method = "REPORT", path = "reports/{id}")
 Call<String> report(@Path("id") String id);
 @GET
 Call<String> other(@Url String url);
 @GET("https://absolute.test/status") Call<String> absolute();
}"#,
    );
    f.write(
        "Module.java",
        r#"package com.test;
import retrofit2.Retrofit;
class Module {
 void setup() {
   Retrofit retrofit = new Retrofit.Builder().baseUrl(Config.BASE).build();
   Service api = retrofit.create(Service.class);
 }
}"#,
    );
    let data = f.scan();
    assert_eq!(
        data.endpoints
            .iter()
            .filter(|e| e.kind == "retrofit")
            .count(),
        5,
        "{data:#?}"
    );
    assert_eq!(
        data.base_urls[0].url.as_deref(),
        Some("https://api.example.test/mobile/")
    );
    let post = data.endpoints.iter().find(|e| e.method == "POST").unwrap();
    assert_eq!(post.path, "v1/clients/test/example");
    assert_eq!(
        post.urls,
        ["https://api.example.test/mobile/v1/clients/test/example"]
    );
    assert!(post.evidence.as_ref().unwrap().quote.contains("login"));
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.urls == ["https://api.example.test/v2/api/test"])
    );
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.urls == ["https://api.example.test/mobile/reports/{id}"])
    );
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.path == "<dynamic @Url>" && e.urls.is_empty())
    );
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.urls == ["https://absolute.test/status"])
    );
}
#[test]
fn unresolved_di_is_not_a_cross_product_and_comments_fake_annotations_are_ignored() {
    let f = Fixture::new();
    f.write("Api.java","package com.test;\nimport retrofit2.http.GET;\ninterface Api { @GET(\"/items\") Call items(); }");
    f.write(
        "Other.java",
        r#"package com.test;
import other.GET;
class Other { @GET("/fake") String fake(); String x="@GET(\"/string\")"; }
"#,
    );
    f.write(
        "DI.java",
        r#"package com.test;
import retrofit2.Retrofit;
class DI {
 Object provide(){ return new Retrofit.Builder().baseUrl("https://one.test/").build(); }
 Object other(){ return new Retrofit.Builder().baseUrl(resolveAtRuntime()).build(); }
 // new Retrofit.Builder().baseUrl("https://fake.test/")
}"#,
    );
    let data = f.scan();
    assert_eq!(data.endpoints.len(), 1);
    assert!(data.endpoints[0].base_urls.is_empty());
    assert_eq!(data.base_urls.len(), 2);
    assert!(data.base_urls[1].url.is_none());
}
#[test]
fn kotlin_constants_fully_qualified_annotations_and_explicit_urls() {
    let f = Fixture::new();
    f.write(
        "Api.kt",
        r#"package com.test
import retrofit2.http.GET
interface Api {
 @GET("v2/" + "items/{id}")
 fun item(): Call<String>
}
"#,
    );
    f.write(
        "Module.kt",
        r#"package com.test
import retrofit2.Retrofit
class Module {
 val base: String = "https://kotlin.test/"
 fun api() = Retrofit.Builder().baseUrl(base).build().create(Api::class.java)
}
"#,
    );
    f.write(
        "Requests.java",
        r#"package com.test;
class Requests {
 @retrofit2.http.GET("https://full.test/a") Call a();
 void request() { new okhttp3.Request.Builder().url("https://http.test/a").build(); }
}"#,
    );
    let data = f.scan();
    assert_eq!(data.endpoints.len(), 3, "{data:#?}");
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.urls == ["https://kotlin.test/v2/items/{id}"])
    );
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.kind == "url-construction" && e.method == "UNKNOWN")
    );
}
#[test]
fn inventory_transactions_preserve_manual_and_ai_findings_and_reject_stale_evidence() {
    let f = Fixture::new();
    f.write(
        "Api.java",
        "import retrofit2.http.GET;\ninterface Api { @GET(\"v1/a\") Call a(); }\n",
    );
    let data = merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    assert_eq!(data.endpoints.len(), 1);
    let manual = endpoint(
        Input {
            method: "post".into(),
            path: "v1/manual".into(),
            base_url: None,
            notes: "Test".into(),
        },
        Origin::Manual,
        None,
    )
    .unwrap();
    let id = manual.id.clone();
    put(&f.base, manual.clone(), &f.cancel).unwrap();
    put(&f.base, manual, &f.cancel).unwrap();
    assert_eq!(load(&f.base).unwrap().endpoints.len(), 2);
    let source = crate::source::read(&f.root, Path::new("sources/com/test/Api.java")).unwrap();
    let ev = verify(
        &f.root,
        Path::new("sources/com/test/Api.java"),
        &source.source_hash(),
        "@GET(\"v1/a\")",
    )
    .unwrap();
    assert_eq!(ev.line, 2);
    assert!(
        verify(
            &f.root,
            Path::new("sources/com/test/Api.java"),
            "stale",
            "@GET(\"v1/a\")"
        )
        .is_err()
    );
    assert!(
        verify(
            &f.root,
            Path::new("../escape"),
            &source.source_hash(),
            "test"
        )
        .is_err()
    );
    f.write("Api.java", "interface Api {}\n");
    let data = merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    assert_eq!(data.endpoints.len(), 1);
    assert_eq!(data.endpoints[0].id, id);
    remove(&f.base, &id, &f.cancel).unwrap();
    assert!(load(&f.base).unwrap().endpoints.is_empty());
    f.cancel.store(true, Ordering::Relaxed);
    assert!(scan(&f.root, &f.cancel, |_, _| {}).is_err());
}
#[cfg(unix)]
#[test]
fn inventory_and_source_symlinks_cannot_escape_the_application() {
    let f = Fixture::new();
    let outside = f._temp.path().join("outside.java");
    fs::write(&outside, "@GET(\"bad\")").unwrap();
    std::os::unix::fs::symlink(&outside, f.root.join("sources/escape.java")).unwrap();
    assert!(f.scan().endpoints.is_empty());
    std::os::unix::fs::symlink(f._temp.path(), f.base.join("API")).unwrap();
    assert!(load(&f.base).is_err());
}
#[test]
fn separate_clients_and_same_named_locals_do_not_cross_bind_services() {
    let f = Fixture::new();
    f.write("A.kt","package com.test\nimport retrofit2.http.GET\ninterface A { @GET(\"a\") fun a(): Call<String> }");
    f.write("B.kt","package com.test\nimport retrofit2.http.GET\ninterface B { @GET(\"b\") fun b(): Call<String> }");
    f.write(
        "Module.kt",
        r#"package com.test
import retrofit2.Retrofit
class Module {
 fun first() {
  val retrofit = Retrofit.Builder().baseUrl("https://a.test/").build()
  val api = retrofit.create(A::class.java)
 }
 fun second() {
  val retrofit = Retrofit.Builder().baseUrl("https://b.test/").build()
  val api = retrofit.create(B::class.java)
 }
}"#,
    );
    let data = f.scan();
    let a = data.endpoints.iter().find(|e| e.path == "a").unwrap();
    let b = data.endpoints.iter().find(|e| e.path == "b").unwrap();
    assert_eq!(a.urls, ["https://a.test/a"]);
    assert_eq!(b.urls, ["https://b.test/b"]);
}
#[test]
fn standard_annotations_without_imports_kotlin_aliases_and_java_escapes_are_discovered() {
    let f = Fixture::new();
    f.write(
        "Service.java",
        r#"package com.test;
interface Service {
 @POST("v1\057clients/test/example") Object post();
 @GET("v2/api/test") Object get();
}
"#,
    );
    f.write(
        "Another.kt",
        r#"package com.test
import retrofit2.http.GET as Fetch
interface Another {
 @Fetch("v3/aliased")
 fun fetch(): Call<String>
}
"#,
    );
    let data = f.scan();
    let routes = data
        .endpoints
        .iter()
        .filter(|e| e.kind == "retrofit")
        .map(|e| (e.method.as_str(), e.path.as_str()))
        .collect::<Vec<_>>();
    assert!(
        routes.contains(&("POST", "v1/clients/test/example")),
        "{data:#?}"
    );
    assert!(routes.contains(&("GET", "v2/api/test")));
    assert!(routes.contains(&("GET", "v3/aliased")));
}
#[test]
fn renamed_method_annotations_recover_the_http_verb_from_dispatch() {
    let f = Fixture::new();
    f.write(
        "r.java",
        r#"package com.test;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target({ElementType.METHOD})
public @interface r { String value() default ""; }
"#,
    );
    f.write(
        "Reader.java",
        r#"package com.test;
class Reader { void a(java.lang.annotation.Annotation value) {
 if (value instanceof r) { b("POST", ((r)value).value(), true); }
} }
"#,
    );
    f.write(
        "Service.java",
        r#"package com.test;
interface Service { @r("v4/minified/login") Object login(); }
"#,
    );
    let data = f.scan();
    let entry = data
        .endpoints
        .iter()
        .find(|e| e.path == "v4/minified/login")
        .unwrap();
    assert_eq!(entry.method, "POST");
    assert_eq!(entry.kind, "retrofit");
}
#[test]
fn http_literals_are_separate_candidates_with_evidence_not_claimed_requests() {
    let f = Fixture::new();
    f.write(
        "Config.java",
        r#"class Config { String first="https://literal.test/api/v1";
 String message="Contact https://messages.test/api/v2 for details";
 // https://comment-only.test/ignored
 String duplicate="https://literal.test/api/v1";
}"#,
    );
    let data = f.scan();
    let literal = data
        .endpoints
        .iter()
        .filter(|e| e.kind == "url-literal")
        .collect::<Vec<_>>();
    assert_eq!(literal.len(), 2);
    assert!(
        literal
            .iter()
            .all(|e| e.method == "UNKNOWN" && e.evidence.is_some())
    );
    assert!(
        !data
            .endpoints
            .iter()
            .any(|e| e.path.contains("comment-only"))
    );
}
#[test]
fn structural_annotation_candidates_preserve_uncertainty_and_conflicting_imports_are_ignored() {
    let f = Fixture::new();
    f.write(
        "s.java",
        r#"package com.test; import java.lang.annotation.*;
@Target(ElementType.METHOD) @Retention(RetentionPolicy.RUNTIME)
public @interface s { String value() default ""; }
"#,
    );
    f.write(
        "Service.java",
        "package com.test;\ninterface Service { @s(\"v1/unknown\") Object request(); }\n",
    );
    f.write(
        "Fake.java",
        "import other.GET;\ninterface Fake { @GET(\"v1/fake\") Object fake(); }\n",
    );
    let data = f.scan();
    assert_eq!(data.endpoints.len(), 1);
    assert_eq!(data.endpoints[0].method, "UNKNOWN");
    assert_eq!(data.endpoints[0].kind, "annotation-candidate");
}
#[test]
fn omitted_annotation_definitions_still_yield_route_candidates_in_minified_interfaces() {
    let f = Fixture::new();
    f.write(
        "a.java",
        "package x;\nimport y.z;\ninterface a { @z(\"v5/opaque/route\") Object a(); }\n",
    );
    let data = f.scan();
    assert_eq!(data.endpoints.len(), 1);
    assert_eq!(data.endpoints[0].path, "v5/opaque/route");
    assert_eq!(data.endpoints[0].method, "UNKNOWN");
    assert_eq!(data.endpoints[0].kind, "annotation-candidate");
}
#[test]
fn large_source_tree_reaches_endpoints_after_the_interactive_listing_limit() {
    let f = Fixture::new();
    let early = f.root.join("sources/a");
    let late = f.root.join("sources/z");
    fs::create_dir_all(&early).unwrap();
    fs::create_dir_all(&late).unwrap();
    let stub = f.root.join("stub.txt");
    fs::write(&stub, "class Stub {}\n").unwrap();
    for i in 0..50_010 {
        fs::hard_link(&stub, early.join(format!("Stub{i:05}.java"))).unwrap();
    }
    fs::write(
        late.join("Api.java"),
        "interface Api { @GET(\"v1/after-50000\") Object get(); }\n",
    )
    .unwrap();
    fs::create_dir_all(f.root.join("resources/assets")).unwrap();
    fs::write(
        f.root.join("resources/assets/NotSource.java"),
        "interface Fake { @GET(\"not-a-source\") Object fake(); }",
    )
    .unwrap();
    assert!(
        crate::source::list_cancellable(&f.root, &f.cancel)
            .unwrap_err()
            .to_string()
            .contains("Source tree limit reached")
    );
    let data = f.scan();
    assert_eq!(data.files_scanned, 50_011);
    assert!(data.endpoints.iter().any(|e| e.path == "v1/after-50000"));
    assert!(!data.endpoints.iter().any(|e| e.path == "not-a-source"));
}
#[test]
fn deep_package_paths_do_not_inherit_the_browser_recursion_limit() {
    let f = Fixture::new();
    let mut dir = f.root.join("sources");
    for _ in 0..80 {
        dir.push("nested");
    }
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("Api.java"),
        "interface Api { @POST(\"v1/deep\") Object post(); }\n",
    )
    .unwrap();
    assert!(f.scan().endpoints.iter().any(|e| e.path == "v1/deep"));
}
#[test]
fn cancellation_and_source_changes_leave_the_previous_inventory_untouched() {
    let f = Fixture::new();
    f.write(
        "Api.java",
        "interface Api { @GET(\"v1/original\") Object get(); }\n",
    );
    merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    let before = fs::read(f.base.join("API/endpoints.json")).unwrap();
    let result = scan(&f.root, &f.cancel, |_, _| {
        f.cancel.store(true, Ordering::Relaxed)
    });
    assert!(result.is_err());
    assert_eq!(fs::read(f.base.join("API/endpoints.json")).unwrap(), before);
    f.cancel.store(false, Ordering::Relaxed);
    let result = scan(&f.root, &f.cancel, |work, _| {
        if work == 1 {
            f.write(
                "Api.java",
                "interface Api { @GET(\"v1/changed\") Object get(); }\n",
            );
        }
    });
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Source changed during API discovery")
    );
    assert_eq!(fs::read(f.base.join("API/endpoints.json")).unwrap(), before);
}
#[test]
fn demand_resolution_keeps_direct_findings_and_reports_cycles_and_missing_values() {
    let f = Fixture::new();
    f.write(
        "Api.java",
        r#"package com.test;
interface Api {
 @GET("v1/direct") Object direct();
 @POST(Paths.ROUTE) Object post();
 @GET(Cycle.A) Object cycle();
 @GET(Missing.ROUTE) Object missing();
}
"#,
    );
    f.write(
        "Paths.java",
        r#"package com.test;
class Paths { public static final String ROUTE = Prefix.ROOT + "send"; }
"#,
    );
    f.write(
        "Prefix.java",
        r#"package com.test;
class Prefix { public static final String ROOT = "v1/"; }
"#,
    );
    f.write(
        "Cycle.java",
        r#"package com.test;
class Cycle { static final String A = B; static final String B = A; }
"#,
    );
    let data = f.scan();
    assert_eq!(
        data.endpoints
            .iter()
            .filter(|e| e.kind == "retrofit")
            .count(),
        4
    );
    assert!(data.endpoints.iter().any(|e| e.path == "v1/direct"));
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.method == "POST" && e.path == "v1/send")
    );
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.path == "<unresolved: Cycle.A>")
    );
    assert!(
        data.endpoints
            .iter()
            .any(|e| e.path == "<unresolved: Missing.ROUTE>")
    );
    assert!(data.enrichment_incomplete);
}
#[test]
fn scoped_constants_do_not_use_unrelated_library_variables_or_external_locals() {
    let f = Fixture::new();
    f.write("Api.java","package com.test;\ninterface Api { @GET(ROUTE) Object missing(); @POST(Paths.ROUTE) Object externalLocal(); }\n");
    f.write(
        "Library.java",
        "package other;\nclass Library { static final String ROUTE=\"wrong/library\"; }\n",
    );
    f.write("Paths.java","package com.test;\nclass Paths { void method() { final String ROUTE=\"wrong/local\"; } }\n");
    let data = f.scan();
    assert_eq!(data.endpoints.len(), 2);
    assert!(
        data.endpoints
            .iter()
            .all(|e| e.path.starts_with("<unresolved:"))
    );
}
#[test]
fn static_imports_and_kotlin_property_aliases_resolve_only_the_requested_definitions() {
    let f = Fixture::new();
    f.write(
        "Paths.java",
        "package com.test;\nclass Paths { static final String ROUTE=\"v1/imported\"; }\n",
    );
    f.write("Api.java","package com.test;\nimport static com.test.Paths.ROUTE;\ninterface Api { @GET(ROUTE) Object get(); }\n");
    f.write("Other.kt","package com.test\nimport com.test.Paths.ROUTE as ENDPOINT\nimport retrofit2.http.POST\ninterface Other { @POST(ENDPOINT) fun send(): Call<String> }\n");
    let data = f.scan();
    assert_eq!(data.endpoints.len(), 2);
    assert!(data.endpoints.iter().all(|e| e.path == "v1/imported"));
    assert!(!data.enrichment_incomplete);
}
#[test]
fn cached_constant_edits_are_detected_before_publishing_findings() {
    let f = Fixture::new();
    f.write(
        "Api.java",
        "package com.test;\ninterface Api { @GET(Paths.ROUTE) Object get(); }\n",
    );
    f.write(
        "Paths.java",
        "package com.test;\nclass Paths { static final String ROUTE=\"v1/original\"; }\n",
    );
    merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    let before = fs::read(f.base.join("API/endpoints.json")).unwrap();
    let result = scan(&f.root, &f.cancel, |work, _| {
        if work == 3 {
            f.write(
                "Paths.java",
                "package com.test;\nclass Paths { static final String ROUTE=\"v1/modified\"; }\n",
            );
        }
    });
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Source changed during API discovery")
    );
    assert_eq!(fs::read(f.base.join("API/endpoints.json")).unwrap(), before);
}
#[test]
fn class_literals_in_di_annotations_do_not_replace_the_real_declaring_class() {
    let f = Fixture::new();
    f.write("Config.java","package com.test;\n@Module(Marker.class)\nclass Config { static final String ROUTE=\"v1/di\"; }\n");
    f.write(
        "Api.java",
        "package com.test;\ninterface Api { @GET(Config.ROUTE) Object get(); }\n",
    );
    let data = f.scan();
    assert!(data.endpoints.iter().any(|e| e.path == "v1/di"));
    assert!(!data.enrichment_incomplete);
}

#[test]
fn edits_and_reviewed_removals_survive_rescans_and_expire_when_source_changes() {
    let f = Fixture::new();
    f.write("Api.java", "interface Api { @GET(\"v1/test.?parameter=value\") Call test(); @GET(\"noise\") Call other(); }");
    let data = merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    let first = data.endpoints[0].clone();
    let second = data.endpoints[1].clone();
    let edit = Edit {
        input: Input {
            method: "POST".into(),
            path: "v1/test.?parameter=value".into(),
            base_url: Some("https://api.test/mobile/".into()),
            notes: "Verified configuration".into(),
        },
        expected_revision: first.revision(),
        validation: None,
    };
    let data = update(&f.base, &first.id, edit.clone(), &f.cancel).unwrap();
    assert_eq!(data.endpoints[0].id, first.id);
    assert_eq!(
        data.endpoints[0].urls,
        ["https://api.test/mobile/v1/test.?parameter=value"]
    );
    assert!(update(&f.base, &first.id, edit, &f.cancel).is_err()); // stale edit cannot undo a correction
    let ev = second.evidence.clone().unwrap();
    remove_reviewed(
        &f.base,
        &second.id,
        &second.revision(),
        "Demonstration false positive",
        ev,
        &f.cancel,
    )
    .unwrap();
    let again = merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    assert_eq!(again.endpoints.len(), 1);
    assert_eq!(again.endpoints[0].method, "POST");
    assert_eq!(again.adjustments.len(), 2);
    f.write("Api.java", "interface Api { @GET(\"v1/test.?parameter=value\") Call test(); @GET(\"noise\") Call other(); } // source changed");
    let changed = merge_scan(&f.base, f.scan(), &f.cancel).unwrap();
    assert_eq!(changed.endpoints.len(), 2);
    assert_eq!(changed.endpoints[0].method, "GET");
    assert!(changed.adjustments.is_empty());
}
#[test]
fn burp_har_exports_confirmed_requests_and_marks_unsent_templates() {
    let f = Fixture::new();
    let known = endpoint(
        Input {
            method: "POST".into(),
            path: "v1/test.?parameter=value".into(),
            base_url: Some("https://api.test/".into()),
            notes: String::new(),
        },
        Origin::Manual,
        None,
    )
    .unwrap();
    let unknown = endpoint(
        Input {
            method: "UNKNOWN".into(),
            path: "/unresolved".into(),
            base_url: None,
            notes: String::new(),
        },
        Origin::Manual,
        None,
    )
    .unwrap();
    let inventory = Inventory {
        endpoints: vec![known, unknown],
        ..Default::default()
    };
    let export = export_burp(&f.base, &inventory, &f.cancel).unwrap();
    let data: serde_json::Value = serde_json::from_slice(&fs::read(&export.path).unwrap()).unwrap();
    assert_eq!((export.exported, export.skipped), (1, 1));
    assert_eq!(
        data["log"]["entries"][0]["request"]["url"],
        "https://api.test/v1/test.?parameter=value"
    );
    assert_eq!(data["log"]["entries"][0]["response"]["status"], 0);
    assert_eq!(data["log"]["entries"][0]["_f1Template"], true);
    assert_ne!(
        export.path,
        export_burp(&f.base, &inventory, &f.cancel).unwrap().path
    );
}
