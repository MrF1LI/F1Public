//! Backend-independent user questions and approval of exact device actions.
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
use super::{Event, session::Events};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuestionKind {
    Question,
    Approval,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Question {
    pub id: u64,
    pub kind: QuestionKind,
    pub prompt: String,
    pub options: Vec<String>,
    /// Exact action scope/content for an approval; never interpreted as commands by a frontend.
    pub details: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Response {
    Answer { value: String },
    Approve,
    Decline,
}

struct Pending {
    id: u64,
    kind: QuestionKind,
    since: Instant,
    tx: tokio::sync::oneshot::Sender<Response>,
}
#[derive(Default)]
struct State {
    #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
    next: u64,
    pending: Option<Pending>,
    paused: Duration,
}
#[derive(Default)]
pub(crate) struct Interactions {
    state: Mutex<State>,
}
impl Interactions {
    pub fn respond(&self, id: u64, response: Response) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("AI question lock failed"))?;
        let pending = state
            .pending
            .as_ref()
            .context("No AI question is waiting")?;
        ensure!(pending.id == id, "This AI question is no longer current");
        match (&pending.kind, &response) {
            (QuestionKind::Approval, Response::Answer { .. })
            | (QuestionKind::Question, Response::Approve) => {
                anyhow::bail!("Response does not match the question")
            }
            (_, Response::Answer { value }) => ensure!(
                !value.trim().is_empty()
                    && value.len() <= 16384
                    && !value
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
                "Answer must contain 1 byte–16 KiB of text"
            ),
            _ => (),
        }
        let pending = state.pending.take().unwrap();
        state.paused += pending.since.elapsed();
        pending
            .tx
            .send(response)
            .map_err(|_| anyhow::anyhow!("AI task no longer accepts answers"))
    }
    pub fn elapsed(&self, started: Instant) -> Duration {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let paused = state.paused
            + state
                .pending
                .as_ref()
                .map_or(Duration::ZERO, |p| p.since.elapsed());
        started.elapsed().saturating_sub(paused)
    }
    pub async fn deadline(&self, seconds: u32) {
        let started = Instant::now();
        while self.elapsed(started) < Duration::from_secs(seconds.into()) {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    #[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
    pub async fn ask(
        &self,
        events: &Events,
        kind: QuestionKind,
        prompt: String,
        options: Vec<String>,
        details: String,
    ) -> Result<Response> {
        ensure!(
            !prompt.trim().is_empty() && prompt.len() <= 4096,
            "Question must contain 1 byte–4 KiB"
        );
        ensure!(
            options.len() <= 8
                && options.iter().all(|s| !s.trim().is_empty()
                    && s.len() <= 256
                    && !s.chars().any(char::is_control)),
            "Provide at most eight short choices"
        );
        ensure!(details.len() <= 300 * 1024, "Approval preview is too large");
        events.control.check()?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let id = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| anyhow::anyhow!("AI question lock failed"))?;
            ensure!(
                state.pending.is_none(),
                "Another question is waiting; ask one question at a time"
            );
            state.next = state
                .next
                .checked_add(1)
                .context("AI question IDs exhausted")?;
            let id = state.next;
            state.pending = Some(Pending {
                id,
                kind: kind.clone(),
                since: Instant::now(),
                tx,
            });
            id
        };
        let _guard = Waiting {
            interactions: self,
            id,
        };
        events
            .send(Event::Question {
                question: Question {
                    id,
                    kind,
                    prompt,
                    options,
                    details,
                },
            })
            .await?;
        tokio::select! {
            _ = events.control.until_cancelled() => anyhow::bail!("AI task cancelled"),
            reply = rx => reply.context("AI question was closed"),
        }
    }
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
struct Waiting<'a> {
    interactions: &'a Interactions,
    id: u64,
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut state = self
            .interactions
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if state.pending.as_ref().is_some_and(|p| p.id == self.id) {
            let pending = state.pending.take().unwrap();
            state.paused += pending.since.elapsed();
        }
    }
}
