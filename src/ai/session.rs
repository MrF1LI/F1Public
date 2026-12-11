use super::*;
use crate::{api::Workspace, store::Project};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Selection {
    pub package: String,
    pub file: PathBuf,
    pub start: crate::annotations::Position,
    pub end: crate::annotations::Position,
    pub source_hash: String,
    pub code: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Conversation {
    pub exchanges: Vec<Exchange>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Exchange {
    pub user: String,
    pub assistant: String,
}
#[derive(Clone)]
pub struct Request {
    /// Explicit workflow; tool access never depends on matching prompt keywords.
    pub task: super::skills::TaskKind,
    /// Additional installed skills selected by the caller.
    pub skills: Vec<String>,
    /// Explicit frontend device selection; None uses normal ADB selection.
    pub device: Option<String>,
    pub project: Project,
    pub package: Option<String>,
    pub profile: Option<String>,
    pub execution: Option<super::ExecutionMode>,
    pub prompt: String,
    pub selection: Option<Selection>,
    pub conversation: Conversation,
    pub tools: bool,
}
impl Request {
    pub fn from_context(
        project: Project,
        package: Option<String>,
        context: crate::api::AiPocContext,
    ) -> Self {
        Self {
            task: context.task,
            skills: Vec::new(),
            device: None,
            project,
            package,
            profile: None,
            execution: None,
            prompt: context.prompt,
            selection: context.selection,
            conversation: Conversation::default(),
            tools: true,
        }
    }
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    PocChanged {
        notebook_id: u64,
    },
    PocOutput {
        notebook_id: u64,
        cell_id: u64,
        event: crate::poc::Event,
    },
    Started {
        profile: String,
        model: String,
        timeout_seconds: u32,
        project: String,
        package: Option<String>,
    },
    Text {
        delta: String,
    },
    Tool {
        name: String,
        status: String,
    },
    Progress {
        task: super::ProgressTask,
    },
    Plan {
        steps: Vec<super::TaskStep>,
    },
    AnnotationSaved {
        package: String,
        file: PathBuf,
        id: u64,
    },
    SourceRenamed {
        package: String,
        change: crate::renames::Change,
    },
    Question {
        question: super::Question,
    },
    DynamicSaved {
        package: String,
        tab_id: u64,
        script: String,
    },
    DynamicOutput {
        package: String,
        tab_id: u64,
        event: crate::dynamic::session::Event,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    Status {
        message: String,
    },
    Finished {
        status: String,
    },
}
#[derive(Clone, Debug)]
pub struct Outcome {
    pub task: super::skills::TaskKind,
    pub annotations_enabled: bool,
    pub diagnostics: super::TaskDiagnostics,
    pub answer: String,
    pub conversation: Conversation,
    pub history: Option<PathBuf>,
}

#[derive(Clone)]
pub(crate) struct Control {
    pub cancel: Arc<AtomicBool>,
    pub global: Arc<AtomicBool>,
}
impl Control {
    pub fn check(&self) -> Result<()> {
        if self.global.load(Ordering::Relaxed) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        ensure!(
            !self.cancel.load(Ordering::Relaxed) && !self.global.load(Ordering::Relaxed),
            "AI task cancelled"
        );
        Ok(())
    }
    pub async fn until_cancelled(&self) {
        loop {
            if self.check().is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
}
#[derive(Clone)]
pub(crate) struct Events {
    pub tx: tokio::sync::mpsc::Sender<Event>,
    pub control: Control,
    pub interactions: Arc<super::interaction::Interactions>,
}
impl Events {
    pub async fn send(&self, event: Event) -> Result<()> {
        tokio::select! { _ = self.control.until_cancelled() => bail!("AI task cancelled"), result = self.tx.send(event) => { result.map_err(|_|anyhow::anyhow!("AI interface closed"))?; Ok(()) } }
    }
}
pub struct Run {
    interactions: Arc<super::interaction::Interactions>,
    cancel: Arc<AtomicBool>,
    global: Arc<AtomicBool>,
    events: tokio::sync::mpsc::Receiver<Event>,
    result: std::sync::mpsc::Receiver<Result<Outcome, String>>,
    pending_result: Option<Result<Outcome, String>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Run {
    pub fn start(workspace: Workspace, request: Request) -> Result<Self> {
        ensure!(
            !request.prompt.trim().is_empty() && request.prompt.len() <= 16384,
            "AI prompt must contain 1 byte–16 KiB"
        );
        if let Some(package) = &request.package {
            ensure!(
                request
                    .project
                    .apks
                    .iter()
                    .any(|apk| &apk.package == package),
                "Selected APK is not in this project"
            );
        }
        if let Some(selection) = &request.selection {
            ensure!(
                request
                    .package
                    .as_ref()
                    .is_none_or(|package| *package == selection.package),
                "Code selection belongs to a different APK"
            );
            ensure!(
                selection.code.len() <= 32768,
                "Select at most 32 KiB of code for AI analysis"
            );
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let control = Control {
            cancel: cancel.clone(),
            global: workspace.cancel.clone(),
        };
        let (tx, events) = tokio::sync::mpsc::channel(128);
        let interactions = Arc::new(super::interaction::Interactions::default());
        let events_out = Events {
            interactions: interactions.clone(),
            tx,
            control: control.clone(),
        };
        let (result_tx, result) = std::sync::mpsc::channel();
        let control_global = control.global.clone();
        let worker = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let result = runtime.map_err(anyhow::Error::from).and_then(|runtime| {
                runtime.block_on(execute(workspace, request, events_out, control))
            });
            let _ = result_tx.send(result.map_err(|e| e.to_string()));
        });
        Ok(Self {
            interactions,
            global: control_global,
            cancel,
            events,
            result,
            pending_result: None,
            worker: Some(worker),
        })
    }
    /// Reply only to a currently pending question. Approval is never inferred from text.
    pub fn respond(&self, id: u64, response: super::Response) -> Result<()> {
        self.interactions.respond(id, response)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn poll(&mut self) -> (Vec<Event>, Option<Result<Outcome, String>>) {
        if self.global.load(Ordering::Relaxed) {
            self.cancel();
        }
        let mut events = vec![];
        for _ in 0..256 {
            if let Ok(event) = self.events.try_recv() {
                events.push(event);
            } else {
                break;
            }
        }
        if self.pending_result.is_none() {
            self.pending_result = match self.result.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("AI worker stopped unexpectedly".into()))
                }
            };
        }
        let result = if self.pending_result.is_some() && self.events.is_empty() {
            self.pending_result.take()
        } else {
            None
        };
        if result.is_some()
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
        (events, result)
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        self.cancel();
        self.events.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
async fn execute(
    workspace: Workspace,
    request: Request,
    events: Events,
    control: Control,
) -> Result<Outcome> {
    let settings_store = workspace.ai_settings();
    let settings = settings_store.load()?;
    let selected = request
        .profile
        .as_deref()
        .or(settings.active.as_deref())
        .context("Configure an AI profile in Settings or with f1 ai profile add")?;
    let mut profile = settings.profile(selected)?.clone();
    profile.execution = request.execution.unwrap_or(profile.execution);
    profile.validate()?;
    events
        .send(Event::Started {
            profile: profile.name.clone(),
            model: profile.model.clone(),
            timeout_seconds: profile.timeout_seconds,
            project: request.project.name.clone(),
            package: request.package.clone(),
        })
        .await?;
    let scoped = workspace.with_cancel(control.cancel.clone());
    let backend = super::backend::resolve(profile.backend)?;
    #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
    let tools = Arc::new(super::tool_session::Session::prepare(
        &scoped, &request, &profile, &events,
    )?);
    let task = async {
        let reply = backend
            .run(super::backend::Task {
                workspace: &scoped,
                request: &request,
                profile: &profile,
                events: &events,
                #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
                tools: &tools,
            })
            .await?;
        #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
        let (diagnostics, annotations_enabled) =
            (tools.diagnostics(), tools.permits("annotate_code"));
        #[cfg(not(any(feature = "ai-model-api", feature = "ai-opencode")))]
        let (diagnostics, annotations_enabled) = (super::TaskDiagnostics::default(), false);
        #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
        let reply = {
            let mut reply = reply;
            if let Some(report) = tools.finish_vulnerability_scan("Review finished")? {
                let suffix = report.markdown();
                events
                    .send(Event::Text {
                        delta: suffix.clone(),
                    })
                    .await?;
                reply.answer.push_str(&suffix);
            }
            reply
        };
        complete(
            &request,
            &profile,
            reply,
            &events,
            diagnostics,
            annotations_enabled,
        )
        .await
    };
    tokio::pin!(task);
    let (result, status) = tokio::select! {
        _ = control.until_cancelled() => {
            #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
            tools.close();
            // Give adapters a bounded opportunity to cancel and reap owned resources.
            let _ = tokio::time::timeout(Duration::from_millis(400), &mut task).await;
            (Err(anyhow::anyhow!("AI task cancelled")), "cancelled")
        },
        result = &mut task => {
            let status = match &result {
                Ok(outcome) if outcome.task == super::skills::TaskKind::Analyze && outcome.annotations_enabled && outcome.diagnostics.annotations_incomplete() => "partial",
                Ok(_) => "complete", Err(_) => "error",
            }; (result, status)
        },
        _ = events.interactions.deadline(profile.timeout_seconds) => {
            control.cancel.store(true, Ordering::Relaxed);
            #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
            tools.close();
            let _ = tokio::time::timeout(Duration::from_millis(400), &mut task).await;
            (Err(anyhow::anyhow!(timeout_message(&profile))), "error")
        },
    };
    #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
    tools.close();
    #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
    if result.is_err() {
        match tools.finish_vulnerability_scan(&format!("Incomplete: {status}")) {
            Ok(Some(report)) => {
                let _ = events.tx.try_send(Event::Text {
                    delta: report.markdown(),
                });
            }
            Err(error) => {
                let _ = events.tx.try_send(Event::Status {
                    message: format!("Could not save scan coverage: {error}"),
                });
            }
            _ => {}
        }
    }
    // Completion is best-effort on cancellation; the separate result channel is authoritative.
    let finished = Event::Finished {
        status: status.into(),
    };
    if control.check().is_ok() {
        let _ = events.send(finished).await;
    } else {
        let _ = events.tx.try_send(finished);
    }
    if profile.save_history
        && let Err(error) = &result
    {
        #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
        let diagnostics = tools.diagnostics();
        #[cfg(not(any(feature = "ai-model-api", feature = "ai-opencode")))]
        let diagnostics = super::TaskDiagnostics::default();
        if let Ok(path) = super::history::save(
            &request,
            &profile,
            &request.conversation,
            &diagnostics,
            Some(&error.to_string()),
        ) {
            return result
                .map_err(|e| anyhow::anyhow!("{e}\nTask diagnostics saved: {}", path.display()));
        }
    }
    result
}
fn timeout_message(profile: &Profile) -> String {
    let name = format!("'{}'", profile.name.replace('\'', "'\"'\"'"));
    let next = profile
        .timeout_seconds
        .saturating_mul(2)
        .clamp(DEFAULT_TIMEOUT_SECONDS, 3600);
    let advice = if next > profile.timeout_seconds {
        format!(
            "Increase Timeout seconds in Settings, or run: f1 ai profile set {name} --timeout-seconds {next}."
        )
    } else {
        "Narrow the analysis to fewer files or functions, or choose a faster model.".into()
    };
    format!(
        "AI task exceeded its {}s timeout for profile {}. {advice} Any annotations already saved are kept.",
        profile.timeout_seconds, name
    )
}

async fn complete(
    request: &Request,
    profile: &Profile,
    mut reply: super::backend::Reply,
    events: &Events,
    diagnostics: super::TaskDiagnostics,
    annotations_enabled: bool,
) -> Result<Outcome> {
    ensure!(
        !reply.answer.trim().is_empty(),
        "The model returned no answer"
    );
    if let Some(warning) = diagnostics
        .annotation_warning(request.task == super::skills::TaskKind::Analyze && annotations_enabled)
    {
        let suffix = format!("\n\n[F1: {warning}]");
        events
            .send(Event::Text {
                delta: suffix.clone(),
            })
            .await?;
        reply.answer.push_str(&suffix);
    }
    let mut conversation = reply.conversation;
    conversation.exchanges.push(Exchange {
        user: reply.user,
        assistant: reply.answer.clone(),
    });
    while conversation.exchanges.len() > 40 {
        conversation.exchanges.remove(0);
    }
    let mut outcome = Outcome {
        task: request.task,
        annotations_enabled,
        diagnostics,
        answer: reply.answer,
        conversation,
        history: None,
    };
    if profile.save_history {
        match super::history::save(
            request,
            profile,
            &outcome.conversation,
            &outcome.diagnostics,
            None,
        ) {
            Ok(path) => outcome.history = Some(path),
            Err(_) => {
                events
                    .send(Event::Status {
                        message: "Answer completed, but conversation history could not be saved"
                            .into(),
                    })
                    .await?
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod timeout_tests {
    use super::*;
    #[test]
    fn timeout_advice_uses_actual_limit_and_safely_quotes_the_profile() {
        let mut profile = Profile::new("OpenCode".into(), Provider::Openai, "fixture".into());
        assert_eq!(profile.timeout_seconds, 600);
        profile.timeout_seconds = 180;
        let message = timeout_message(&profile);
        assert!(message.contains("180s") && message.contains("'OpenCode' --timeout-seconds 600"));
        assert!(message.contains("annotations already saved are kept"));
        profile.name = "a'$(touch unsafe)".into();
        assert!(timeout_message(&profile).contains("'a'\"'\"'$(touch unsafe)'"));
        profile.timeout_seconds = 3600;
        let message = timeout_message(&profile);
        assert!(!message.contains("--timeout-seconds"));
        assert!(message.contains("Narrow the analysis"));
    }
}
