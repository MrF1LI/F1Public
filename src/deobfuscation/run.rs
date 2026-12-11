use super::*;
use crate::{
    ai,
    renames::{self, RenameRequest},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub struct Run {
    pub project: PathBuf,
    pub root: PathBuf,
    cancel: Arc<AtomicBool>,
    global: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
    result: mpsc::Receiver<Result<Checkpoint, String>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Run {
    pub fn start(ws: Workspace, app: Application, mut options: Options) -> Result<Self> {
        ws.check_cancel()?;
        options.validate()?;
        let root = app.decompiler();
        let old = if options.resume {
            Some(storage::load(&root)?.context("No saved de-obfuscation run to resume")?)
        } else {
            None
        };
        if let Some(old) = &old {
            let requested = options.profile.clone();
            options = old.options.clone();
            options.resume = true;
            if requested.is_some() {
                options.profile = requested;
            }
        }
        let settings = ws.ai_settings().load()?;
        let profile = settings
            .profile(
                options
                    .profile
                    .as_deref()
                    .or(settings.active.as_deref())
                    .context("Configure an AI profile first")?,
            )?
            .clone();
        profile.validate()?;
        ensure!(
            profile.backend.available(),
            "This AI backend is not enabled in this build"
        );
        ensure!(
            options.dry_run || profile.access != ai::Access::ReadOnly,
            "A read-only profile supports suggestions only; use dry-run or a writable profile"
        );
        options.profile = Some(profile.id.clone());
        let directory = storage::directory(&root)?;
        if let Ok(meta) = std::fs::symlink_metadata(directory.join("job.lock")) {
            ensure!(meta.is_file(), "De-obfuscation lock must be a regular file");
        }
        let guard = crate::locking::Guard::try_acquire(&directory.join("job.lock"))
            .context("Another de-obfuscation worker owns this APK")?;
        let global = ws.cancel.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, events) = mpsc::channel();
        let (done, result) = mpsc::channel();
        let project = app.project.path.clone();
        let owned_root = root.clone();
        let worker = thread::spawn(move || {
            let _guard = guard;
            let ws = ws.with_cancel(stop);
            let result = execute(&ws, &app, options, old, &profile, &tx);
            let _ = done.send(result.map_err(|e| format!("{e:#}")));
        });
        Ok(Self {
            project,
            root: owned_root,
            cancel,
            global,
            events,
            result,
            worker: Some(worker),
        })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn poll(&mut self) -> (Vec<Event>, Option<Result<Checkpoint, String>>) {
        if self.global.load(Ordering::Relaxed) {
            self.cancel();
        }
        // Event count is bounded by validated class/rename limits; model token streams are not queued.
        let mut events: Vec<_> = self.events.try_iter().take(256).collect();
        let result = match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("De-obfuscation worker stopped".into()))
            }
            Err(_) => None,
        };
        if result.is_some() {
            events.extend(self.events.try_iter());
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
        (events, result)
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn check(ws: &Workspace, root: &std::path::Path, job: &str) -> Result<()> {
    if storage::stopped(root, job) {
        ws.cancel.store(true, Ordering::Relaxed);
    }
    ws.check_cancel()
}
fn progress(tx: &mpsc::Sender<Event>, state: &Checkpoint, message: impl Into<String>) {
    let _ = tx.send(Event::Progress {
        message: message.into(),
        completed: state
            .tasks
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    Status::Complete | Status::Failed | Status::Limited
                )
            })
            .count(),
        total: state.tasks.len(),
        renamed: state.decisions.iter().filter(|d| d.applied).count(),
    });
}
fn execute(
    ws: &Workspace,
    app: &Application,
    options: Options,
    old: Option<Checkpoint>,
    profile: &ai::Profile,
    tx: &mpsc::Sender<Event>,
) -> Result<Checkpoint> {
    let root = app.decompiler();
    let _ = tx.send(Event::Progress {
        message: "Indexing JADX dependencies and manifest entry points".into(),
        completed: 0,
        total: 0,
        renamed: 0,
    });
    let graph = ws.class_graph(app)?;
    let mut state = if let Some(mut state) = old {
        ensure!(
            state.apk_hash == graph.apk_hash && state.package == app.apk.package,
            "Checkpoint belongs to different APK bytecode"
        );
        state.options = options;
        state.status = Status::Running;
        for task in &mut state.tasks {
            if matches!(
                task.status,
                Status::Running | Status::Cancelled | Status::Failed | Status::Limited
            ) {
                task.status = Status::Pending;
                task.error = None;
            }
        }
        state
    } else {
        let plan = build_plan(app, &graph, &options)?;
        Checkpoint {
            version: 1,
            job: format!(
                "{}-{}",
                std::process::id(),
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
            ),
            package: app.apk.package.clone(),
            apk_hash: graph.apk_hash,
            options,
            status: Status::Running,
            tasks: plan.tasks,
            decisions: vec![],
            missing: plan.missing,
            limited: plan.limited,
            updated_at: String::new(),
            message: "Starting de-obfuscation".into(),
        }
    };
    // A resume gets a new stop token, so an old stop request cannot cancel it.
    state.job = format!(
        "{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    storage::save(&root, &mut state)?;
    let result = process(ws, app, profile, &mut state, tx);
    match result {
        Ok(()) => {
            state.status = if state.tasks.iter().any(|t| t.status == Status::Failed) {
                Status::Failed
            } else if state.limited || state.tasks.iter().any(|t| t.status == Status::Limited) {
                Status::Limited
            } else {
                Status::Complete
            };
            state.message = format!(
                "De-obfuscation {:?}: {} aliases applied, {} suggestions recorded",
                state.status,
                state.decisions.iter().filter(|d| d.applied).count(),
                state.decisions.len()
            );
        }
        Err(error) => {
            state.status = if ws.cancel.load(Ordering::Relaxed) {
                Status::Cancelled
            } else {
                Status::Failed
            };
            state.message = format!("{error:#}");
            for task in &mut state.tasks {
                if task.status == Status::Running {
                    task.status = state.status.clone();
                    task.error = Some(state.message.clone());
                }
            }
        }
    }
    storage::save(&root, &mut state)?;
    let _ = tx.send(Event::Finished {
        status: state.status.clone(),
        message: state.message.clone(),
    });
    Ok(state)
}
fn current_file(app: &Application, task: &Task) -> PathBuf {
    renames::class_file(&app.decompiler(), &task.class).unwrap_or_else(|| task.file.clone())
}
fn process(
    ws: &Workspace,
    app: &Application,
    profile: &ai::Profile,
    state: &mut Checkpoint,
    tx: &mpsc::Sender<Event>,
) -> Result<()> {
    let root = app.decompiler();
    let mut failures = 0;
    for index in 0..state.tasks.len() {
        check(ws, &root, &state.job)?;
        if state.tasks[index].status == Status::Complete {
            continue;
        }
        if state.decisions.len() >= state.options.max_renames {
            state.limited = true;
            break;
        }
        state.tasks[index].status = Status::Running;
        state.message = format!("Reading {}", state.tasks[index].class);
        storage::save(&root, state)?;
        progress(tx, state, &state.message);
        let result = process_class(ws, app, profile, state, index, tx);
        match result {
            Ok(()) => {
                if state.tasks[index].status == Status::Failed {
                    failures += 1;
                } else {
                    failures = 0;
                }
                if state.tasks[index].status == Status::Running {
                    state.tasks[index].status = Status::Complete;
                }
            }
            Err(error) => {
                check(ws, &root, &state.job)?;
                failures += 1;
                state.tasks[index].status = Status::Failed;
                state.tasks[index].error = Some(format!("{error:#}"));
                progress(
                    tx,
                    state,
                    format!("Skipped {}: {error:#}", state.tasks[index].class),
                );
            }
        }
        storage::save(&root, state)?;
        ensure!(
            failures < 3,
            "Three consecutive class failures; correct the profile/source problem and resume"
        );
    }
    Ok(())
}
fn process_class(
    ws: &Workspace,
    app: &Application,
    profile: &ai::Profile,
    state: &mut Checkpoint,
    index: usize,
    tx: &mpsc::Sender<Event>,
) -> Result<()> {
    let root = app.decompiler();
    let task = state.tasks[index].clone();
    let mut considered: BTreeSet<_> = ws.renames(app)?.iter().map(model::identity).collect();
    for round in 0..state.options.max_rounds {
        check(ws, &root, &state.job)?;
        let remaining = state
            .options
            .max_renames
            .saturating_sub(state.decisions.len());
        if remaining == 0 {
            state.limited = true;
            state.tasks[index].status = Status::Limited;
            break;
        }
        let path = current_file(app, &task);
        let source = ws.source(app, &path)?;
        let symbols = ws.symbols(app, &path)?;
        for priority in &task.methods {
            ensure!(
                symbols
                    .symbols
                    .iter()
                    .any(|s| s.target["short_id"]
                        .as_str()
                        .is_some_and(|id| id == priority
                            || id
                                .strip_prefix(priority)
                                .is_some_and(|s| s.starts_with('(')))),
                "Priority function not found in {}: {priority}",
                task.class
            );
        }
        let mut context = Vec::new();
        for dependency in task.dependencies.iter().take(4) {
            check(ws, &root, &state.job)?;
            let file = renames::class_file(&root, &dependency.class)
                .unwrap_or_else(|| dependency.file.clone());
            let source = ws
                .source(app, &file)
                .ok()
                .map(|s| s.code.join("\n"))
                .filter(|s| s.len() <= 2000);
            let summary = state
                .tasks
                .iter()
                .find(|t| t.class == dependency.class && !t.summary.is_empty())
                .map(|t| t.summary.chars().take(600).collect());
            if source.is_some() || summary.is_some() {
                progress(
                    tx,
                    state,
                    format!("Read dependency {} for {}", dependency.class, task.class),
                );
                context.push(model::Related {
                    class: dependency.class.clone(),
                    code: source,
                    summary,
                });
            }
        }
        let Some(input) = model::input(
            &task,
            &symbols,
            &source,
            &considered,
            profile.context_tokens.saturating_sub(profile.output_tokens) as usize,
            remaining,
            &context,
        )?
        else {
            if state.tasks[index].summary.is_empty() {
                state.tasks[index].summary =
                    "No remaining obfuscated identifiers requiring AI naming".into();
            }
            break;
        };
        if input.prompt.is_empty() {
            state.tasks[index].status = Status::Limited;
            state.tasks[index].summary = format!(
                "{} identifiers need more context than this profile allows; increase its context budget",
                input.omitted
            );
            break;
        }
        let current = ws.ai_settings().load()?.profile(&profile.id)?.clone();
        ensure!(
            current == *profile,
            "AI profile changed during the job; resume with the desired profile"
        );
        progress(
            tx,
            state,
            format!(
                "AI naming {} · round {} · {} symbols",
                task.class,
                round + 1,
                input.candidates.len()
            ),
        );
        let mut run = ws.ai_run(ai::Request {
            task: ai::skills::TaskKind::Deobfuscate,
            skills: Vec::new(),
            device: None,
            project: app.project.clone(),
            package: Some(app.apk.package.clone()),
            profile: Some(profile.id.clone()),
            execution: None,
            prompt: input.prompt.clone(),
            selection: None,
            conversation: Default::default(),
            tools: false,
        })?;
        let answer = loop {
            if let Err(error) = check(ws, &root, &state.job) {
                run.cancel();
                drop(run);
                return Err(error);
            }
            let (events, result) = run.poll();
            for event in events {
                if let ai::Event::Question { question } = event {
                    let _ = run.respond(question.id, ai::Response::Decline);
                }
            }
            if let Some(result) = result {
                break result.map_err(anyhow::Error::msg)?.answer;
            }
            thread::sleep(Duration::from_millis(40));
        };
        let reply = model::parse(&answer, &input.candidates)?;
        for c in &input.candidates {
            considered.insert(c.id.clone());
        }
        state.tasks[index].summary = reply.summary;
        // Class aliases go last, so other proposals keep their displayed owner path until needed.
        let mut proposals = reply.renames;
        proposals.sort_by_key(|p| {
            input
                .candidates
                .iter()
                .find(|c| c.id == p.symbol)
                .is_some_and(|c| c.kind == "class")
        });
        for proposal in proposals {
            check(ws, &root, &state.job)?;
            if state.decisions.len() >= state.options.max_renames {
                state.limited = true;
                break;
            }
            let candidate = input
                .candidates
                .iter()
                .find(|c| c.id == proposal.symbol)
                .context("Unknown proposal symbol")?;
            let mut decision = Decision {
                class: task.class.clone(),
                symbol: proposal.symbol.clone(),
                target: candidate.target.clone(),
                old_name: candidate.name.clone(),
                new_name: proposal.new_name,
                reason: proposal.reason,
                confidence: proposal.confidence,
                applied: false,
                error: None,
            };
            if decision.confidence < state.options.confidence {
                decision.error = Some("Below configured confidence threshold".into());
            } else if decision.new_name == decision.old_name {
                decision.error = Some("Name is unchanged".into());
            } else if !state.options.dry_run {
                progress(
                    tx,
                    state,
                    format!(
                        "JADX rename {}.{} → {}",
                        task.class, decision.old_name, decision.new_name
                    ),
                );
                let saved = (|| -> Result<Change> {
                    // Every alias may shift lines and class paths. Resolve immutable symbol identity afresh.
                    let file = current_file(app, &task);
                    let fresh = ws.symbols(app, &file)?;
                    let symbol = fresh
                        .symbols
                        .iter()
                        .find(|s| model::identity(&s.target) == decision.symbol)
                        .context("Symbol no longer resolves in current JADX output")?;
                    ensure!(
                        symbol.name == candidate.name,
                        "Symbol was renamed after AI read it; preserving the newer alias"
                    );
                    ws.rename_symbol(
                        app,
                        &RenameRequest {
                            file,
                            line: symbol.line,
                            column: symbol.column,
                            source_hash: fresh.source_hash,
                            new_name: decision.new_name.clone(),
                        },
                    )
                })();
                match saved {
                    Ok(change) => {
                        decision.applied = true;
                        let _ = tx.send(Event::Renamed {
                            change: Box::new(change),
                        });
                    }
                    Err(error) => {
                        check(ws, &root, &state.job)?;
                        decision.error = Some(format!("{error:#}"));
                        state.tasks[index].status = Status::Failed;
                        state.tasks[index].error = decision.error.clone();
                    }
                }
            }
            state.decisions.push(decision);
            storage::save(&root, state)?;
        }
        if input.omitted == 0 {
            break;
        }
        if round + 1 == state.options.max_rounds {
            if state.tasks[index].status != Status::Failed {
                state.tasks[index].status = Status::Limited;
            }
            state.tasks[index].summary.push_str(&format!(
                " · {} identifiers not covered within the per-class round limit",
                input.omitted
            ));
        }
    }
    Ok(())
}
