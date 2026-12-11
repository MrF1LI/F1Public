//! Bounded saved-output pages shared by AI and other frontends.
use super::{Event, RunRecord, RunStatus};
use serde::Serialize;
#[derive(Debug, Serialize)]
pub struct OutputPage {
    pub run_id: String,
    pub notebook_id: u64,
    pub cell_id: u64,
    pub cell_hash: String,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub offset: usize,
    pub total: usize,
    pub next_offset: Option<usize>,
    pub events: Vec<Event>,
    pub capture_truncated: bool,
}
impl OutputPage {
    pub fn from_run(run: &RunRecord, offset: usize, limit: usize) -> Self {
        let mut chunks = Vec::new();
        for event in &run.output {
            let mut chars = event.message.chars().peekable();
            if chars.peek().is_none() {
                chunks.push(event.clone());
            }
            while chars.peek().is_some() {
                chunks.push(Event {
                    kind: event.kind.clone(),
                    message: chars.by_ref().take(1000).collect(),
                });
            }
        }
        let total = chunks.len();
        let events = chunks
            .into_iter()
            .skip(offset)
            .take(limit)
            .collect::<Vec<_>>();
        let end = offset.saturating_add(events.len());
        Self {
            run_id: run.id.clone(),
            notebook_id: run.notebook_id,
            cell_id: run.cell_id,
            cell_hash: run.cell_hash.clone(),
            status: run.status,
            exit_code: run.exit_code,
            offset,
            total,
            next_offset: (end < total).then_some(end),
            events,
            capture_truncated: run.truncated,
        }
    }
}

/// Reassemble response chunks without adding newlines or execution-log prefixes.
pub fn http_response_text(events: &[Event]) -> String {
    events
        .iter()
        .filter(|event| event.kind == "http-response")
        .map(|event| event.message.as_str())
        .collect()
}
