//! Bounded ACP JSON-RPC transport. The official agent process owns its model connection.
use crate::ai::session::{Event, Events};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

const MAX_MESSAGE: usize = 1024 * 1024;
pub(super) struct Process {
    child: Child,
}
impl Process {
    pub fn spawn(executable: &str, cwd: &std::path::Path, config: &Value) -> Result<(Self, Rpc)> {
        let mut command = Command::new(executable);
        command
            .arg("acp")
            .current_dir(cwd)
            .env("OPENCODE_CONFIG_CONTENT", serde_json::to_string(config)?)
            .env_remove("OPENCODE_CONFIG")
            .env_remove("OPENCODE_CONFIG_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().context(
            "Cannot start OpenCode; install OpenCode v2 and set its executable in this AI profile",
        )?;
        let input = child.stdin.take().context("OpenCode stdin unavailable")?;
        let output = child.stdout.take().context("OpenCode stdout unavailable")?;
        Ok((Self { child }, Rpc::new(output, input)))
    }
    pub async fn stop(&mut self) {
        self.kill();
        let _ = self.child.wait().await;
    }
    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(id) = self.child.id() {
            // A private process group also owns OpenCode's private server and tool children.
            unsafe {
                libc::kill(-(id as i32), libc::SIGKILL);
            }
        }
        let _ = self.child.start_kill();
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
pub(super) struct Rpc {
    input: Box<dyn AsyncWrite + Unpin + Send>,
    messages: tokio::sync::mpsc::Receiver<Result<Value>>,
    reader: tokio::task::JoinHandle<()>,
    next: u64,
    pub session: Option<String>,
    pub answer: String,
    tools: std::collections::HashMap<String, String>,
    total_bytes: usize,
    max_tools: u32,
    pub blocked_operations: Vec<String>,
}
impl Rpc {
    pub fn new(
        output: impl AsyncRead + Unpin + Send + 'static,
        input: impl AsyncWrite + Unpin + Send + 'static,
    ) -> Self {
        let (tx, messages) = tokio::sync::mpsc::channel(32);
        let reader = tokio::spawn(async move {
            let mut output = BufReader::new(output);
            loop {
                let result = read_message(&mut output).await;
                let done = result.is_err();
                if tx.send(result).await.is_err() || done {
                    break;
                }
            }
        });
        Self {
            input: Box::new(input),
            messages,
            reader,
            next: 0,
            session: None,
            answer: String::new(),
            tools: Default::default(),
            total_bytes: 0,
            max_tools: 0,
            blocked_operations: Vec::new(),
        }
    }
    pub fn limit_tools(&mut self, limit: u32) {
        self.max_tools = limit;
    }
    pub async fn call(&mut self, method: &str, params: Value, events: &Events) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        loop {
            let message = tokio::select! {
                _ = events.control.until_cancelled() => {
                    if let Some(session) = &self.session {
                        let _ = self.write(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}})).await;
                    }
                    bail!("AI task cancelled");
                }
                result = self.messages.recv() => result.context("OpenCode stopped before completing its response")??,
            };
            self.total_bytes += serde_json::to_vec(&message)?.len();
            ensure!(
                self.total_bytes <= 8 * 1024 * 1024,
                "OpenCode response exceeded 8 MiB"
            );
            ensure!(
                message["jsonrpc"] == "2.0",
                "Invalid OpenCode JSON-RPC response"
            );
            if message.get("method").is_some() {
                if message.get("id").is_some() {
                    self.reject_request(&message, events).await?;
                } else {
                    self.update(&message, events).await?;
                }
                continue;
            }
            ensure!(message["id"] == id, "Unexpected OpenCode response ID");
            if let Some(error) = message.get("error") {
                // Provider error bodies can contain request data. Keep diagnostics bounded and local.
                let code = error["code"].as_i64().unwrap_or(-32603);
                let name = error["data"]["errorName"].as_str().unwrap_or_default();
                if name == "provider.free-limit" {
                    bail!(
                        "OpenCode's free tier rejected this request; check its daily limits and selected model in OpenCode. F1 did not switch to a paid model"
                    );
                }
                if name == "provider.auth" || code == -32000 {
                    bail!(
                        "OpenCode authentication is required; run opencode auth login, then retry"
                    );
                }
                bail!(
                    "OpenCode request failed ({code}{detail}); check its login, selected model and free-tier limits",
                    detail = if name.starts_with("provider.")
                        && name.len() < 80
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
                    {
                        format!(", {name}")
                    } else {
                        String::new()
                    }
                );
            }
            return message
                .get("result")
                .cloned()
                .context("OpenCode returned no result");
        }
    }
    async fn reject_request(&mut self, message: &Value, events: &Events) -> Result<()> {
        let id = message["id"].clone();
        if message["method"] == "session/request_permission" {
            // ACP distinguishes rejecting one operation from cancelling the prompt turn.
            // Select only a supplied reject option; names/titles never authorize an operation.
            let cancelled = events.control.check().is_err();
            let rejected = if cancelled {
                None
            } else {
                rejection_option(&message["params"]["options"])
            };
            let outcome = rejected.map_or_else(
                || json!({"outcome":"cancelled"}),
                |option| json!({"outcome":"selected","optionId":option}),
            );
            self.write(json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}}))
                .await?;
            if !cancelled {
                let message = if rejected.is_some() {
                    "Rejected an unsupported OpenCode native operation; continue using F1 MCP tools or save an unexecuted PoC cell."
                } else {
                    "OpenCode offered no rejection option for an unsupported native operation; its permission request had to be cancelled."
                };
                if self.blocked_operations.len() < 16 {
                    self.blocked_operations.push(message.into());
                }
                events
                    .send(Event::Status {
                        message: message.into(),
                    })
                    .await?;
            }
        } else {
            self.write(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Native filesystem/terminal access is unavailable. Use F1 MCP tools; save validation code as a PoC cell without executing it."}})).await?;
        }
        Ok(())
    }
    async fn update(&mut self, message: &Value, events: &Events) -> Result<()> {
        if message["method"] != "session/update" {
            return Ok(());
        }
        if let Some(session) = &self.session {
            ensure!(
                message["params"]["sessionId"] == *session,
                "OpenCode update belongs to another session"
            );
        }
        let update = &message["params"]["update"];
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                if update["content"]["type"] == "text" {
                    let delta = update["content"]["text"]
                        .as_str()
                        .context("OpenCode sent an invalid text chunk")?;
                    ensure!(
                        self.answer.len() + delta.len() <= 1024 * 1024,
                        "AI answer exceeded 1 MiB"
                    );
                    self.answer.push_str(delta);
                    events
                        .send(Event::Text {
                            delta: delta.into(),
                        })
                        .await?;
                }
            }
            "plan" => {
                let mut steps: Vec<crate::ai::TaskStep> = update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(8)
                    .filter_map(|entry| {
                        let title = entry["content"].as_str()?;
                        let status = match entry["status"].as_str()? {
                            "pending" => crate::ai::TaskStatus::Pending,
                            "in_progress" => crate::ai::TaskStatus::InProgress,
                            "completed" => crate::ai::TaskStatus::Completed,
                            _ => return None,
                        };
                        Some(crate::ai::TaskStep {
                            title: crate::ai::progress::clean(title, 160),
                            status,
                        })
                    })
                    .collect();
                if crate::ai::progress::validate(&mut steps).is_ok() {
                    events.send(Event::Plan { steps }).await?;
                }
            }
            "tool_call" | "tool_call_update" => {
                let id = update["toolCallId"]
                    .as_str()
                    .context("OpenCode tool call has no ID")?;
                if update["sessionUpdate"] == "tool_call" {
                    ensure!(
                        (self.tools.len() as u32) < self.max_tools,
                        "OpenCode tool notification limit reached"
                    );
                    ensure!(
                        !self.tools.contains_key(id),
                        "Duplicate OpenCode tool-call ID"
                    );
                    let title: String = update["title"]
                        .as_str()
                        .unwrap_or("OpenCode tool")
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(200)
                        .collect();
                    self.tools.insert(id.into(), title);
                }
                if let Some(name) = self.tools.get(id) {
                    let status = match update["status"].as_str().unwrap_or_default() {
                        "completed" => "complete",
                        "failed" => "error",
                        _ => "running",
                    };
                    let location = update["locations"]
                        .as_array()
                        .and_then(|items| items.first())
                        .and_then(|item| item["path"].as_str())
                        .map(|path| crate::ai::progress::clean(path, 180));
                    let title = if let Some(path) = location {
                        format!("{name} · {path}")
                    } else {
                        name.clone()
                    };
                    events
                        .send(Event::Progress {
                            task: crate::ai::ProgressTask {
                                id: format!("opencode:{id}"),
                                title,
                                status: match status {
                                    "complete" => crate::ai::TaskStatus::Completed,
                                    "error" => crate::ai::TaskStatus::Failed,
                                    _ => crate::ai::TaskStatus::InProgress,
                                },
                            },
                        })
                        .await?;
                    events
                        .send(Event::Tool {
                            name: name.clone(),
                            status: status.into(),
                        })
                        .await?;
                }
            }
            // Private reasoning and arbitrary resource previews are deliberately not displayed.
            _ => (),
        }
        Ok(())
    }
    async fn write(&mut self, value: Value) -> Result<()> {
        let mut data = serde_json::to_vec(&value)?;
        ensure!(data.len() <= MAX_MESSAGE, "ACP request exceeds 1 MiB");
        data.push(b'\n');
        self.input
            .write_all(&data)
            .await
            .context("Cannot write to OpenCode")?;
        self.input.flush().await?;
        Ok(())
    }
}
impl Drop for Rpc {
    fn drop(&mut self) {
        self.reader.abort();
    }
}
/// Prefer a one-shot denial; never infer a decision from an agent-controlled display name.
fn rejection_option(options: &Value) -> Option<&str> {
    let options = options.as_array()?;
    for kind in ["reject_once", "reject_always"] {
        if let Some(id) = options
            .iter()
            .filter(|o| o["kind"] == kind)
            .filter_map(|o| o["optionId"].as_str())
            .find(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        {
            return Some(id);
        }
    }
    None
}

async fn read_message(reader: &mut (impl tokio::io::AsyncBufRead + Unpin)) -> Result<Value> {
    let mut line = Vec::new();
    loop {
        let buffer = reader.fill_buf().await?;
        ensure!(!buffer.is_empty(), "OpenCode closed its protocol stream");
        let end = buffer
            .iter()
            .position(|b| *b == b'\n')
            .map(|n| n + 1)
            .unwrap_or(buffer.len());
        ensure!(
            line.len() + end <= MAX_MESSAGE,
            "OpenCode protocol message exceeded 1 MiB"
        );
        let done = buffer[end - 1] == b'\n';
        line.extend_from_slice(&buffer[..end]);
        reader.consume(end);
        if done {
            return serde_json::from_slice(&line).context(
                "OpenCode sent invalid ACP JSON; install a supported OpenCode v2 release",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_uses_supplied_kind_and_prefers_reject_once() {
        assert_eq!(
            rejection_option(&json!([
                {"kind":"allow_once","optionId":"fake","name":"Reject"},
                {"kind":"reject_always","optionId":"persistent"},
                {"kind":"reject_once","optionId":"single"}
            ])),
            Some("single")
        );
        assert_eq!(
            rejection_option(&json!([
                {"kind":"reject_once","optionId":""},
                {"kind":"reject_once","optionId":"bad\nvalue"},
                {"kind":"reject_always","optionId":"fallback"}
            ])),
            Some("fallback")
        );
        assert_eq!(rejection_option(&Value::Null), None);
    }
}
