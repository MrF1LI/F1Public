use super::{Backend, Reply, Task};
use crate::ai::session::{Event, Events};
use crate::ai::{Credential, Profile};
use crate::api::Workspace;
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{future::Future, pin::Pin};

pub(super) struct Direct;
impl Backend for Direct {
    fn run<'a>(&'a self, task: Task<'a>) -> Pin<Box<dyn Future<Output = Result<Reply>> + 'a>> {
        Box::pin(run(task))
    }
}
async fn client(
    workspace: &Workspace,
    profile: &Profile,
    events: &Events,
) -> Result<crate::ai::provider::Client> {
    let store = workspace.ai_settings();
    let profile_copy = profile.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Native credential prompts never block the async runtime or cancellation.
    std::thread::spawn(move || {
        let _ = tx.send(
            store
                .resolve_with(&profile_copy, &crate::ai::NativeVault)
                .map_err(|e| e.to_string()),
        );
    });
    let secret = tokio::select! {
        _ = events.control.until_cancelled() => bail!("AI task cancelled"),
        result = rx => result.context("Credential worker stopped")?.map_err(anyhow::Error::msg)?
    };
    ensure!(
        profile.credential == Credential::None || secret.is_some(),
        "AI credential is missing; configure this profile's keychain entry or environment variable"
    );
    crate::ai::provider::Client::new(profile, secret)
}
async fn run(task: Task<'_>) -> Result<Reply> {
    let Task {
        workspace,
        request,
        profile,
        events,
        tools: session,
    } = task;
    let instructions = task.instructions();
    let mut provider = client(workspace, profile, events).await?;
    let tools = session.definitions();
    let user = task.user()?;
    let mut conversation = request.conversation.clone();
    let budget = profile.context_tokens.saturating_sub(profile.output_tokens) as usize;
    provider.begin(&instructions, &conversation, &user);
    while provider.size(&tools)? > budget && !conversation.exchanges.is_empty() {
        conversation.exchanges.remove(0);
        provider.begin(&instructions, &conversation, &user);
    }
    ensure!(
        provider.size(&tools)? <= budget,
        "AI context budget is too small; select less code or increase context tokens"
    );
    let mut answer = String::new();
    loop {
        events.control.check()?;
        ensure!(
            provider.size(&tools)? <= budget,
            "AI context budget reached; narrow the question or increase context tokens"
        );
        let turn = provider.turn(&tools, events).await?;
        answer.push_str(&turn.text);
        ensure!(answer.len() <= 1024 * 1024, "AI answer exceeded 1 MiB");
        if turn.calls.is_empty() {
            ensure!(!answer.trim().is_empty(), "The model returned no answer");
            break;
        }
        if !turn.text.is_empty() {
            answer.push('\n');
            events.send(Event::Text { delta: "\n".into() }).await?;
        }
        for call in turn.calls {
            events.control.check()?;
            let headroom = budget
                .saturating_sub(provider.size(&tools)? + 512)
                .min(12000);
            ensure!(
                headroom >= 512,
                "AI context budget reached; narrow the question or increase context tokens"
            );
            // A spent task budget ends the run; it is not a recoverable model/tool error.
            session.check_budget()?;
            let result = session.invoke(&call.name, call.arguments).await;
            let value = result.unwrap_or_else(|e| json!({"error":e.to_string()}));
            let content = super::bounded(value, headroom)?;
            provider.tool_result(&call.id, &call.name, &content);
        }
    }
    Ok(Reply {
        answer,
        conversation,
        user,
    })
}
