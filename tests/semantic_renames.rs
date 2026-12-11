//! Real JADX/JDK integration: bytecode identities, not string matching.
use f1tool::{
    api::{Application, Workspace},
    renames::{RenameRequest, Symbol},
    store::{Apk, Store},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn run(program: &str, args: &[&str]) {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn java_tool(name: &str) -> String {
    for base in [
        std::env::var("JAVA_HOME").ok(),
        Some("/opt/homebrew/opt/openjdk".into()),
    ]
    .into_iter()
    .flatten()
    {
        let path = Path::new(&base).join("bin").join(name);
        if path.is_file() {
            return path.to_string_lossy().into();
        }
    }
    name.into()
}
struct Fixture {
    _temp: tempfile::TempDir,
    ws: Workspace,
    app: Application,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let store = Store {
            index: root.join("index.json"),
            default_root: root.join("projects"),
        };
        let mut project = store
            .create("Semantic renames", &store.default_root, &[])
            .unwrap();
        let base = project.path.join("Android/fixture");
        fs::create_dir_all(&base).unwrap();
        let src = root.join("src/fixture");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("A.java"),
            r#"package fixture;
public class A {
 public int a=3;
 public int a(int n) { int result=n+a; return result; }
 public String a(String n) { return n+"a result A"; }
 public int syntheticNameThatIsMuchLongerThanTheDefaultSixtyFourCharacterLimitForGeneratedAliases() { return 1; }
 public static class Inner { public int a=5; }
}
"#,
        )
        .unwrap();
        fs::write(
            src.join("B.java"),
            r#"package fixture;
public class B extends A {
 public int a=9;
 @Override public int a(int n) { return super.a(n)+1; }
 public int use(A value){return value.a(4)+value.a+new A.Inner().a;}
}
"#,
        )
        .unwrap();
        let classes = root.join("classes");
        fs::create_dir(&classes).unwrap();
        run(
            &java_tool("javac"),
            &[
                "-g",
                "-d",
                classes.to_str().unwrap(),
                src.join("A.java").to_str().unwrap(),
                src.join("B.java").to_str().unwrap(),
            ],
        );
        // Reproduce long invalid bytecode names: CLI defaults shorten their generated aliases.
        // Changing a constant-pool UTF-8 byte in place preserves all lengths and references.
        let path = classes.join("fixture/A.class");
        let mut bytes = fs::read(&path).unwrap();
        let name=b"syntheticNameThatIsMuchLongerThanTheDefaultSixtyFourCharacterLimitForGeneratedAliases";
        let at = bytes
            .windows(name.len())
            .position(|part| part == name)
            .unwrap();
        bytes[at] = b'-';
        fs::write(path, bytes).unwrap();
        let apk = base.join("file.apk");
        run(
            &java_tool("jar"),
            &[
                "cf",
                apk.to_str().unwrap(),
                "-C",
                classes.to_str().unwrap(),
                ".",
            ],
        );
        let output = base.join("Decompiler");
        fs::create_dir(&output).unwrap();
        f1tool::analysis::decompile(&apk, &output).unwrap();
        project.apks.push(Apk {
            name: "fixture.apk".into(),
            package: "fixture".into(),
            file: "Android/fixture/file.apk".into(),
            size: fs::metadata(&apk).unwrap().len(),
        });
        let app = Application {
            apk: project.apks[0].clone(),
            project,
            base,
        };
        Self {
            _temp: temp,
            ws: Workspace::with_store(store),
            app,
        }
    }
    fn text(&self, file: &str) -> String {
        fs::read_to_string(self.app.decompiler().join(file)).unwrap()
    }
    fn choose(&self, file: &str, kind: &str, name: &str, id: &str) -> Symbol {
        self.ws
            .symbols(&self.app, Path::new(file))
            .unwrap()
            .symbols
            .into_iter()
            .find(|s| {
                s.kind == kind
                    && s.name == name
                    && (id.is_empty() || s.target["short_id"].as_str() == Some(id))
            })
            .unwrap()
    }
    fn rename(&self, file: &str, symbol: &Symbol, name: &str) -> f1tool::renames::Change {
        self.ws
            .rename_symbol(
                &self.app,
                &RenameRequest {
                    file: file.into(),
                    line: symbol.line,
                    column: symbol.column,
                    source_hash: self
                        .ws
                        .source(&self.app, Path::new(file))
                        .unwrap()
                        .source_hash(),
                    new_name: name.into(),
                },
            )
            .unwrap()
    }
}
#[test]
#[ignore = "requires a local JADX 1.5.6 distribution and JDK 17+"]
fn semantic_rename_scope_persistence_reset_and_guardrails() {
    let f = Fixture::new();
    let a = "sources/fixture/A.java";
    let b = "sources/fixture/B.java";
    assert!(f.text(a).contains("reason: not valid java name"));
    let int_method = f.choose(a, "method", "a", "a(I)I");
    f.rename(a, &int_method, "calculate");
    assert!(f.text(a).contains("int calculate(int n)"));
    assert!(f.text(a).contains("String a(String n)"));
    assert!(f.text(a).contains("\"a result A\""));
    assert!(f.text(b).contains("int calculate(int n)"));
    assert!(f.text(b).contains("value.calculate(4)"));
    assert!(f.text(b).contains("value.a") && f.text(b).contains("int a = 9"));
    let local = f.choose(a, "variable", "result", "a(I)I");
    f.rename(a, &local, "total");
    assert!(f.text(a).contains("int total =") && f.text(a).contains("return total;"));
    assert!(f.text(a).contains("\"a result A\""));
    let field = f.choose(a, "field", "a", "a:I");
    f.rename(a, &field, "counter");
    assert!(f.text(a).contains("this.counter") && f.text(b).contains("value.counter"));
    assert!(f.text(a).contains("int a = 5") && f.text(b).contains("int a = 9"));
    f.ws.open_file(&f.app, Path::new(a), Default::default())
        .unwrap();
    f.ws.annotate(
        &f.app,
        Path::new(a),
        f1tool::annotations::Category::Interesting,
        f1tool::annotations::Position { line: 0, column: 0 },
        f1tool::annotations::Position { line: 0, column: 7 },
        "package note".into(),
    )
    .unwrap();
    let class = f.choose(a, "class", "A", "");
    let collision = RenameRequest {
        file: a.into(),
        line: class.line,
        column: class.column,
        source_hash: f.ws.source(&f.app, Path::new(a)).unwrap().source_hash(),
        new_name: "B".into(),
    };
    assert!(
        f.ws.rename_symbol(&f.app, &collision)
            .unwrap_err()
            .to_string()
            .contains("already uses that name")
    );
    let change = f.rename(a, &class, "Readable");
    let renamed = "sources/fixture/Readable.java";
    assert_eq!(
        change.paths.get(&PathBuf::from(a)),
        Some(&PathBuf::from(renamed))
    );
    assert!(!f.app.decompiler().join(a).exists());
    assert!(f.text(b).contains("extends Readable") && f.text(b).contains("Readable value"));
    assert!(f.text(renamed).contains("\"a result A\""));
    assert_eq!(
        f.ws.tabs(&f.app).unwrap().buffers[0].file,
        PathBuf::from(renamed)
    );
    assert_eq!(
        f.ws.annotations(&f.app, Path::new(renamed)).unwrap()[0].description,
        "package note"
    );
    let expected = f.text(renamed);
    f.ws.decompile(&f.app).unwrap();
    assert_eq!(expected, f.text(renamed));
    let class = f.choose(renamed, "class", "Readable", "");
    f.rename(renamed, &class, "");
    assert!(f.app.decompiler().join(a).exists());
    let method = f.choose(a, "method", "calculate", "a(I)I");
    f.rename(a, &method, "");
    assert!(f.text(b).contains("value.a(4)"));
    assert!(f.text(a).contains("int total =") && f.text(a).contains("int counter ="));
    let s = f.choose(a, "variable", "total", "a(I)I");
    let input = RenameRequest {
        file: a.into(),
        line: s.line,
        column: s.column,
        source_hash: "stale".into(),
        new_name: "changed".into(),
    };
    assert!(
        f.ws.rename_symbol(&f.app, &input)
            .unwrap_err()
            .to_string()
            .contains("Source changed")
    );
    let mut input = input;
    input.source_hash = f.ws.source(&f.app, Path::new(a)).unwrap().source_hash();
    input.new_name = "class".into();
    assert!(f.ws.rename_symbol(&f.app, &input).is_err());
    let edited = f.text(b) + "\n// manual edit\n";
    fs::write(f.app.decompiler().join(b), &edited).unwrap();
    input.new_name = "changed".into();
    // An unrelated edited file must not block a local-variable rename or be overwritten.
    f.ws.rename_symbol(&f.app, &input).unwrap();
    assert!(f.text(a).contains("int changed ="));
    assert_eq!(edited, f.text(b));
    let old = f.text(a);
    let method = f.choose(a, "method", "a", "a(I)I");
    let request = RenameRequest {
        file: a.into(),
        line: method.line,
        column: method.column,
        source_hash: f.ws.source(&f.app, Path::new(a)).unwrap().source_hash(),
        new_name: "renamedAgain".into(),
    };
    // But an edited real caller is protected, and the diagnostic identifies its file.
    assert!(
        f.ws.rename_symbol(&f.app, &request)
            .unwrap_err()
            .to_string()
            .contains("sources/fixture/B.java")
    );
    assert_eq!(old, f.text(a));
    assert_eq!(edited, f.text(b));
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(
        f.ws.clone()
            .with_cancel(cancel)
            .symbols(&f.app, Path::new(a))
            .is_err()
    );
    // A real JVM in flight is owned by the API task and cancellation preserves files.
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let workspace = f.ws.clone().with_cancel(cancel.clone());
    let app = f.app.clone();
    let current = f.ws.source(&app, Path::new(a)).unwrap().source_hash();
    let request = RenameRequest {
        file: a.into(),
        line: s.line,
        column: s.column,
        source_hash: current,
        new_name: "cancelledAlias".into(),
    };
    let started = std::time::Instant::now();
    let job = std::thread::spawn(move || workspace.rename_symbol(&app, &request));
    std::thread::sleep(std::time::Duration::from_millis(150));
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(job.join().unwrap().is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(old, f.text(a));
    assert_eq!(edited, f.text(b));
}

#[test]
#[ignore = "requires a local JADX 1.5.6 distribution and JDK 17+"]
fn definitions_follow_bytecode_identities_and_renamed_paths() {
    let f = Fixture::new();
    let a = "sources/fixture/A.java";
    let b = "sources/fixture/B.java";
    let lookup = |file: &str, fragment: &str, token: &str| {
        let text = f.text(file);
        let (line, value) = text
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(fragment))
            .unwrap();
        let byte = value.find(fragment).unwrap() + fragment.find(token).unwrap();
        let request = f1tool::definitions::Request {
            file: file.into(),
            line: line + 1,
            column: value[..byte].chars().count()
                + 1
                + usize::from(token.chars().take_while(|c| c.is_alphanumeric()).count() > 1),
            source_hash: f.ws.source(&f.app, Path::new(file)).unwrap().source_hash(),
        };
        f.ws.definition(&f.app, &request)
    };
    let class = lookup(b, "extends A", "A").unwrap();
    assert_eq!(class.file, PathBuf::from(a));
    assert_eq!(class.kind, "class");
    let method = lookup(b, "value.a(4)", "a(").unwrap();
    assert_eq!(method.file, PathBuf::from(a));
    assert_eq!(method.target["short_id"], "a(I)I");
    let field = lookup(b, "value.a +", "a ").unwrap();
    assert_eq!(field.target["short_id"], "a:I");
    assert_eq!(field.kind, "field");
    let local = lookup(a, "return result;", "result").unwrap();
    assert_eq!(local.kind, "variable");
    assert_eq!(local.file, PathBuf::from(a));
    let declaration = f.text(a).lines().nth(local.line - 1).unwrap().to_owned();
    assert!(declaration.contains("int result ="), "{declaration}");
    assert!(lookup(a, "\"a result A\"", "result").is_err());
    assert!(lookup(a, "reason: not valid java name", "reason").is_err());
    let symbol = f.choose(a, "class", "A", "");
    f.rename(a, &symbol, "Readable");
    let renamed = lookup(b, "extends Readable", "Readable").unwrap();
    assert_eq!(renamed.file, PathBuf::from("sources/fixture/Readable.java"));
    assert_eq!(renamed.name, "Readable");
    let field = lookup(b, "value.a +", "a ").unwrap();
    assert_eq!(field.file, renamed.file);
    let mut stale = f1tool::definitions::Request {
        file: b.into(),
        line: 1,
        column: 1,
        source_hash: "outdated".into(),
    };
    assert!(
        f.ws.definition(&f.app, &stale)
            .unwrap_err()
            .to_string()
            .contains("Source changed")
    );
    stale.source_hash = f.ws.source(&f.app, Path::new(b)).unwrap().source_hash();
    stale.file = "../outside.java".into();
    assert!(f.ws.definition(&f.app, &stale).is_err());
}
