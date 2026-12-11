//! Shared notebook contracts; executable tests use only temporary host fixtures.
use f1tool::{
    api::Workspace,
    poc::{self, CellInput, Edit, Kind, RunStatus, Snapshot},
    store::{Project, Store},
};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
struct Fixture {
    _temp: tempfile::TempDir,
    ws: Workspace,
    project: Project,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = Store {
            index: temp.path().join("index"),
            default_root: temp.path().join("projects"),
        };
        let project = store
            .create("PoC fixture", &store.default_root, &[])
            .unwrap();
        Self {
            _temp: temp,
            ws: Workspace::with_store(store),
            project,
        }
    }
    fn add(&self, b: &Snapshot, title: &str, kind: Kind, source: &str) -> Snapshot {
        self.ws
            .append_poc_cell(
                &self.project,
                b.notebook.id,
                &b.revision,
                CellInput::new(title, kind, source),
            )
            .unwrap()
    }
    fn run(&self, b: &Snapshot) -> poc::RunRecord {
        let c = b.notebook.cells.last().unwrap();
        let plan = self
            .ws
            .prepare_poc_run(&self.project, b.notebook.id, c.id, &poc::cell_hash(c), None)
            .unwrap();
        self.ws.execute_poc(plan, |_| {}).unwrap()
    }
}
#[test]
fn notebook_transactions_preserve_other_books_and_reject_stale_or_invalid_edits() {
    let f = Fixture::new();
    assert!(f.ws.pocs(&f.project).unwrap().notebooks.is_empty());
    assert!(!f.project.path.join("PoC").exists());
    let a =
        f.ws.create_poc(&f.project, "First vulnerability", None)
            .unwrap();
    let b =
        f.ws.create_poc(&f.project, "Second vulnerability", None)
            .unwrap();
    let a = f.add(
        &a,
        "Manifest",
        Kind::Snippet,
        "<activity android:exported=\"true\"/>\n",
    );
    let a = f.add(
        &a,
        "Explanation",
        Kind::Markdown,
        "What the component exposes.",
    );
    assert_eq!(
        f.ws.poc(&f.project, b.notebook.id).unwrap().revision,
        b.revision
    );
    assert!(
        f.ws.edit_poc(
            &f.project,
            a.notebook.id,
            "stale",
            Edit::Rename {
                name: "Changed".into()
            }
        )
        .is_err()
    );
    let a =
        f.ws.edit_poc(
            &f.project,
            a.notebook.id,
            &a.revision,
            Edit::MoveCell { id: 2, index: 0 },
        )
        .unwrap();
    assert_eq!(a.notebook.cells[0].id, 2);
    assert!(
        f.ws.create_poc(&f.project, "First vulnerability", None)
            .is_err()
    );
    assert!(f.ws.create_poc(&f.project, "\n", None).is_err());
    f.ws.select_poc(&f.project, a.notebook.id).unwrap();
    assert_eq!(f.ws.pocs(&f.project).unwrap().active, Some(a.notebook.id));
    let a =
        f.ws.edit_poc(
            &f.project,
            a.notebook.id,
            &a.revision,
            Edit::RemoveCell { id: 1 },
        )
        .unwrap();
    assert_eq!(a.notebook.cells.len(), 1);
    f.ws.remove_poc(&f.project, a.notebook.id, &a.revision)
        .unwrap();
    assert!(f.ws.poc(&f.project, a.notebook.id).is_err());
    assert_eq!(f.ws.pocs(&f.project).unwrap().active, Some(b.notebook.id));
}
#[test]
fn evidence_never_executes_and_exports_preserve_exact_code_and_matching_output() {
    let f = Fixture::new();
    let b = f.ws.create_poc(&f.project, "Evidence", None).unwrap();
    let source = "touch should-not-exist\n```inside\nλ";
    let b = f.add(&b, "Analyzed code", Kind::Snippet, source);
    let record = f.run(&b);
    assert_eq!(record.status, RunStatus::Skipped);
    assert!(!f.project.path.join("PoC/work/1/should-not-exist").exists());
    let path = f.ws.export_poc(&f.project, b.notebook.id).unwrap();
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(source));
    assert!(text.contains("````java"));
    assert!(!text.contains("Result:"));
    assert!(!text.contains("Evidence-only cell"));
}
#[test]
fn host_cells_stream_output_share_work_files_and_snapshot_the_exact_approved_code() {
    let f = Fixture::new();
    let b = f.ws.create_poc(&f.project, "Reproduction", None).unwrap();
    let b=f.add(&b,"Write file",Kind::Python,"import os\nfrom pathlib import Path\nPath('state.txt').write_text('HTB{fixture}')\nprint('λ', os.environ['F1_PROJECT_DIR'], flush=True)\n");
    let c = &b.notebook.cells[0];
    let plan =
        f.ws.prepare_poc_run(&f.project, b.notebook.id, c.id, &poc::cell_hash(c), None)
            .unwrap();
    let mut changed = c.input.clone();
    changed.source = "raise RuntimeError('new code must not run')".into();
    let b =
        f.ws.edit_poc(
            &f.project,
            b.notebook.id,
            &b.revision,
            Edit::PutCell {
                id: Some(c.id),
                cell: changed,
                after: None,
            },
        )
        .unwrap();
    let mut events = vec![];
    let record = f.ws.execute_poc(plan, |e| events.push(e)).unwrap();
    assert_eq!(record.status, RunStatus::Succeeded);
    assert!(events.iter().any(|e| e.message.contains('λ')));
    let b = f.add(
        &b,
        "Read file",
        Kind::Bash,
        "cat state.txt; printf '\n'; printf 'stderr evidence' >&2\n",
    );
    let record = f.run(&b);
    assert_eq!(record.status, RunStatus::Succeeded);
    assert!(
        record
            .output
            .iter()
            .any(|e| e.message.contains("HTB{fixture}"))
    );
    assert!(
        record
            .output
            .iter()
            .any(|e| e.kind == "stderr" && e.message.contains("stderr evidence"))
    );
    let b = f.add(
        &b,
        "Fail visibly",
        Kind::Bash,
        "printf 'failure evidence'; exit 23",
    );
    let record = f.run(&b);
    assert_eq!(record.status, RunStatus::Failed);
    assert_eq!(record.exit_code, Some(23));
    assert_eq!(f.ws.poc_runs(&f.project, b.notebook.id).unwrap().len(), 3);
}
#[test]
fn timeouts_cancellation_and_noisy_output_are_bounded_and_persisted() {
    let f = Fixture::new();
    let b = f.ws.create_poc(&f.project, "Stop test", None).unwrap();
    let mut cell = CellInput::new("Timeout", Kind::Bash, "sleep 30");
    cell.timeout_seconds = 1;
    let b =
        f.ws.append_poc_cell(&f.project, b.notebook.id, &b.revision, cell)
            .unwrap();
    let started = Instant::now();
    assert_eq!(f.run(&b).status, RunStatus::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(3));
    let b = f.add(&b, "Cancel", Kind::Bash, "printf 'ready'; sleep 30");
    let c = b.notebook.cells.last().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let ws = f.ws.clone().with_cancel(cancel.clone());
    let plan = ws
        .prepare_poc_run(&f.project, b.notebook.id, c.id, &poc::cell_hash(c), None)
        .unwrap();
    let record = ws
        .execute_poc(plan, |e| {
            if e.message.contains("ready") {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    assert_eq!(record.status, RunStatus::Cancelled);
    let b = f.add(
        &b,
        "Bound output",
        Kind::Python,
        "import sys\nsys.stdout.write('x' * 1000000)\n",
    );
    let record = f.run(&b);
    assert_eq!(record.status, RunStatus::Succeeded);
    assert!(record.truncated);
    assert!(serde_json::to_vec(&record).unwrap().len() < 300000);
}
#[test]
#[cfg(unix)]
fn malformed_storage_and_symlinks_are_rejected_without_modifying_the_target() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let other = f._temp.path().join("outside");
    fs::create_dir(&other).unwrap();
    symlink(&other, f.project.path.join("PoC")).unwrap();
    assert!(f.ws.pocs(&f.project).is_err());
    assert!(f.ws.create_poc(&f.project, "No escape", None).is_err());
    assert!(fs::read_dir(&other).unwrap().next().is_none());
    fs::remove_file(f.project.path.join("PoC")).unwrap();
    fs::create_dir(f.project.path.join("PoC")).unwrap();
    let path = f.project.path.join("PoC/notebooks.json");
    fs::write(&path, "broken evidence").unwrap();
    assert!(f.ws.create_poc(&f.project, "No overwrite", None).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "broken evidence");
    fs::remove_file(&path).unwrap();
    symlink(other.join("missing.json"), &path).unwrap();
    assert!(
        f.ws.create_poc(&f.project, "Do not replace dangling links", None)
            .is_err()
    );
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
}
