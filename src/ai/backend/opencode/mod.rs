//! Optional OpenCode agent adapter. It never calls or impersonates OpenCode's hosted API.
use super::{Backend, Reply, Task};
use crate::ai::session::Event;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin};
mod mcp;
mod rpc;
#[cfg(test)]
mod tests;

pub(super) struct OpenCode;
impl Backend for OpenCode {
    fn run<'a>(&'a self, task: Task<'a>) -> Pin<Box<dyn Future<Output = Result<Reply>> + 'a>> {
        Box::pin(run(task))
    }
}
async fn run(task: Task<'_>) -> Result<Reply> {
    task.events.control.check()?;
    let user = task.user()?;
    let (prompt, conversation) = prompt(task, &user)?;
    // No APK-supplied configuration, plugins, or instruction files are loaded as project config.
    // Actual project access is available only through F1's scoped MCP API.
    let directory = tempfile::Builder::new().prefix("f1-ai-agent-").tempdir()?;
    let cwd = std::fs::canonicalize(directory.path())?;
    let config = configuration(task);
    std::fs::write(
        cwd.join("opencode.json"),
        serde_json::to_vec_pretty(&config)?,
    )?;
    let bridge = if task.request.tools {
        Some(mcp::Bridge::start(task).await?)
    } else {
        None
    };
    task.events
        .send(Event::Status {
            message: "Starting OpenCode agent".into(),
        })
        .await?;
    let (mut process, mut rpc) = rpc::Process::spawn(&task.profile.executable, &cwd, &config)?;
    rpc.limit_tools(if task.request.tools {
        // ACP notifications include discovery/wrapper calls; F1 operations are limited by the shared gateway.
        task.profile
            .max_tool_calls
            .saturating_mul(2)
            .saturating_add(16)
    } else {
        0
    });
    let result = session(task, &mut rpc, &cwd, bridge.as_ref(), &prompt).await;
    for message in &rpc.blocked_operations {
        task.tools
            .record_adapter_failure("opencode.native_permission", message);
    }
    process.stop().await;
    result?;
    Ok(Reply {
        answer: std::mem::take(&mut rpc.answer),
        conversation,
        user,
    })
}
fn configuration(task: Task<'_>) -> Value {
    // Expose F1 MCP tools directly. Denying native execute also disables OpenCode Code Mode,
    // whose shell/discovery wrappers can otherwise interrupt authoring with native permissions.
    let mut permissions = vec![json!({"action":"*","resource":"*","effect":"deny"})];
    let mut policies = vec![
        json!({"action":"mcp.use","resource":"*","effect":"deny"}),
        json!({"action":"plugin.use","resource":"*","effect":"deny"}),
        json!({"action":"skill.use","resource":"*","effect":"deny"}),
        json!({"action":"websearch.use","resource":"*","effect":"deny"}),
    ];
    if task.request.tools {
        permissions.push(json!({"action":"f1_*","resource":"*","effect":"allow"}));
        policies.push(json!({"action":"mcp.use","resource":"f1","effect":"allow"}));
    }
    json!({"$schema":"https://opencode.ai/config.json","model":task.profile.model,
        "default_agent":"f1","agents":{"f1":{"mode":"primary","description":"F1 project analysis and annotations",
            "system":task.instructions(),"permissions":permissions},
            "title":{"model":task.profile.model},"summary":{"model":task.profile.model},
            "compaction":{"model":task.profile.model}},
        "permissions":permissions,"policies":policies,"snapshots":false,"instructions":[]})
}
fn prompt(task: Task<'_>, user: &str) -> Result<(String, crate::ai::Conversation)> {
    let mut conversation = task.request.conversation.clone();
    let budget = task
        .profile
        .context_tokens
        .saturating_sub(task.profile.output_tokens) as usize;
    loop {
        let prompt = serde_json::to_string(&json!({
            "tool_access":if task.request.tools { "Only F1 MCP tools are available. Native shell/filesystem/Code Mode are unavailable, including computation-only checks. Read each tool schema; use resources/AndroidManifest.xml and bounded line ranges. Author PoCs with create_poc/put_poc_cell; execute saved validation cells with run_poc_cell (including kind=http), not native commands. F1 enforces the configured Ask/Auto execution policy. Respect save-only constraints; inspect real outputs before claiming success." } else { "Context only. Do not use any tools." },
            "previous_exchanges":conversation.exchanges,
            "current_request":serde_json::from_str::<Value>(user)?,
        }))?;
        if prompt.len().saturating_add(task.instructions().len()) <= budget {
            return Ok((prompt, conversation));
        }
        ensure!(
            !conversation.exchanges.is_empty(),
            "AI context budget is too small; select less code or increase context tokens"
        );
        conversation.exchanges.remove(0);
    }
}
async fn session(
    task: Task<'_>,
    rpc: &mut rpc::Rpc,
    cwd: &std::path::Path,
    bridge: Option<&mcp::Bridge>,
    prompt: &str,
) -> Result<()> {
    let initialized = rpc
        .call(
            "initialize",
            json!({"protocolVersion":1,
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false},
        "clientInfo":{"name":"f1tool","version":env!("CARGO_PKG_VERSION")}}),
            task.events,
        )
        .await?;
    ensure!(
        initialized["protocolVersion"] == 1,
        "OpenCode does not support ACP protocol version 1"
    );
    let version = initialized["agentInfo"]["version"]
        .as_str()
        .context("OpenCode did not identify its version; install an official v2 release")?;
    ensure!(
        version
            .trim_start_matches('v')
            .split('.')
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v >= 2),
        "OpenCode v2 or newer is required"
    );
    if bridge.is_some() {
        ensure!(
            initialized["agentCapabilities"]["mcpCapabilities"]["http"] == true,
            "This OpenCode release cannot connect to F1's HTTP MCP tool bridge"
        );
    }
    let servers: Vec<_> = bridge.into_iter().map(|b| b.configuration()).collect();
    let created = rpc
        .call(
            "session/new",
            json!({"cwd":cwd,"mcpServers":servers}),
            task.events,
        )
        .await?;
    let session = created["sessionId"]
        .as_str()
        .context("OpenCode did not create a session")?
        .to_owned();
    rpc.session = Some(session.clone());
    let option = created["configOptions"]
        .as_array()
        .and_then(|options| {
            options
                .iter()
                .find(|o| o["category"] == "model" || o["id"] == "model")
        })
        .context("OpenCode did not advertise a model selector; update OpenCode")?;
    ensure!(
        has_model(&option["options"], &task.profile.model),
        "The configured model is unavailable in OpenCode; select its exact provider/model ID with opencode /models"
    );
    let selected = rpc
        .call(
            "session/set_config_option",
            json!({"sessionId":session,"configId":option["id"],"value":task.profile.model}),
            task.events,
        )
        .await?;
    let current = selected["configOptions"]
        .as_array()
        .and_then(|options| options.iter().find(|o| o["id"] == option["id"]));
    ensure!(
        current.is_some_and(|o| o["currentValue"] == task.profile.model),
        "OpenCode did not confirm the selected model; no prompt was sent"
    );
    task.events
        .send(Event::Status {
            message: format!("OpenCode · {}", task.profile.model),
        })
        .await?;
    let response = rpc
        .call(
            "session/prompt",
            json!({"sessionId":session,"prompt":[{"type":"text","text":prompt}]}),
            task.events,
        )
        .await?;
    task.events.control.check()?;
    if response["stopReason"] == "cancelled" && !rpc.blocked_operations.is_empty() {
        anyhow::bail!(
            "OpenCode stopped after an unsupported native operation was rejected. Continue with F1 MCP tools; save validation code as a PoC cell for review. Saved project changes are kept."
        );
    }
    ensure!(
        response["stopReason"] == "end_turn",
        "OpenCode stopped before completing the task (stop reason: {}). Saved project changes are kept.",
        super::super::progress::clean(response["stopReason"].as_str().unwrap_or("unknown"), 80)
    );
    if let Some(usage) = response.get("usage") {
        task.events
            .send(Event::Usage {
                input_tokens: usage["inputTokens"].as_u64().unwrap_or(0),
                output_tokens: usage["outputTokens"].as_u64().unwrap_or(0),
            })
            .await?;
    }
    Ok(())
}
fn has_model(options: &Value, model: &str) -> bool {
    options.as_array().is_some_and(|options| {
        options
            .iter()
            .any(|o| o["value"] == model || has_model(&o["options"], model))
    })
}
