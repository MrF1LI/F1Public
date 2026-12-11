use super::*;
use std::collections::BTreeMap;
pub(super) struct Framer {
    buffer: Vec<u8>,
    data: Vec<String>,
    ndjson: bool,
}
impl Framer {
    pub fn new(ndjson: bool) -> Self {
        Self {
            buffer: vec![],
            data: vec![],
            ndjson,
        }
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>> {
        self.buffer.extend_from_slice(bytes);
        ensure!(
            self.buffer.len() <= 1024 * 1024,
            "AI stream frame exceeded 1 MiB"
        );
        let mut output = vec![];
        while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            let line = self.buffer.drain(..=end).collect::<Vec<_>>();
            let line = std::str::from_utf8(&line)
                .context("AI stream contains invalid UTF-8")?
                .trim_end_matches(['\r', '\n']);
            if self.ndjson {
                if !line.is_empty() {
                    output.push(line.into());
                }
            } else if line.is_empty() {
                if !self.data.is_empty() {
                    output.push(self.data.join("\n"));
                    self.data.clear();
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data
                    .push(data.strip_prefix(' ').unwrap_or(data).into());
                ensure!(
                    self.data.iter().map(String::len).sum::<usize>() <= 1024 * 1024,
                    "AI stream frame exceeded 1 MiB"
                );
            }
        }
        Ok(output)
    }
    pub fn finish(&mut self) -> Result<Vec<String>> {
        if self.ndjson && !self.buffer.is_empty() {
            let value = String::from_utf8(std::mem::take(&mut self.buffer))
                .context("AI stream contains invalid UTF-8")?;
            return Ok(vec![value]);
        }
        ensure!(
            self.buffer.iter().all(u8::is_ascii_whitespace) && self.data.is_empty(),
            "AI stream ended with an incomplete event"
        );
        Ok(vec![])
    }
}
#[derive(Default)]
struct Function {
    id: String,
    name: String,
    arguments: String,
}
pub(super) struct Decoder {
    kind: Provider,
    text: String,
    output: Vec<Value>,
    blocks: BTreeMap<usize, Value>,
    arguments: BTreeMap<usize, String>,
    functions: BTreeMap<usize, Function>,
    thinking: String,
    done: bool,
    reason: String,
    usage: Option<(u64, u64)>,
}
pub(super) struct Decoded {
    pub text: String,
    pub streamed_text: String,
    pub calls: Vec<Call>,
    pub messages: Vec<Value>,
    pub usage: Option<(u64, u64)>,
}
fn string(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}
impl Decoder {
    pub fn new(kind: Provider) -> Self {
        Self {
            kind,
            text: String::new(),
            output: vec![],
            blocks: BTreeMap::new(),
            arguments: BTreeMap::new(),
            functions: BTreeMap::new(),
            thinking: String::new(),
            done: false,
            reason: String::new(),
            usage: None,
        }
    }
    pub fn push(&mut self, payload: &str) -> Result<Option<String>> {
        if payload == "[DONE]" {
            ensure!(
                self.kind == Provider::OpenaiCompatible,
                "Unexpected AI stream terminator"
            );
            self.done = true;
            return Ok(None);
        }
        let v: Value = serde_json::from_str(payload)
            .map_err(|_| anyhow::anyhow!("AI provider sent invalid stream JSON"))?;
        ensure!(
            v.get("error").is_none(),
            "AI provider reported a stream error"
        );
        let mut delta = None;
        match self.kind {
            Provider::Openai => match v["type"].as_str().unwrap_or_default() {
                "response.output_text.delta" | "response.refusal.delta" => {
                    delta = Some(string(&v, "delta"))
                }
                "response.output_item.done" => {
                    self.output.push(v["item"].clone());
                }
                "response.completed" => {
                    self.done = true;
                    if let Some(items) = v["response"]["output"].as_array() {
                        self.output = items.clone();
                    }
                    self.usage = Some((
                        v["response"]["usage"]["input_tokens"].as_u64().unwrap_or(0),
                        v["response"]["usage"]["output_tokens"]
                            .as_u64()
                            .unwrap_or(0),
                    ));
                }
                "response.incomplete" => {
                    bail!("AI response is incomplete; check the configured output token limit")
                }
                "response.failed" | "error" => bail!("AI provider reported a response error"),
                _ => (),
            },
            Provider::Anthropic => {
                let index = v["index"].as_u64().unwrap_or(0) as usize;
                match v["type"].as_str().unwrap_or_default() {
                    "message_start" => {
                        self.usage = Some((
                            v["message"]["usage"]["input_tokens"].as_u64().unwrap_or(0),
                            0,
                        ))
                    }
                    "content_block_start" => {
                        self.blocks.insert(index, v["content_block"].clone());
                    }
                    "content_block_delta" => {
                        let d = &v["delta"];
                        match d["type"].as_str().unwrap_or_default() {
                            "text_delta" => {
                                let text = string(d, "text");
                                let block = self
                                    .blocks
                                    .get_mut(&index)
                                    .context("Text delta without a content block")?;
                                let mut full = string(block, "text");
                                full.push_str(&text);
                                block["text"] = json!(full);
                                delta = Some(text);
                            }
                            "input_json_delta" => {
                                self.arguments
                                    .entry(index)
                                    .or_default()
                                    .push_str(&string(d, "partial_json"));
                            }
                            "thinking_delta" | "signature_delta" => {
                                let key = if d["type"] == "thinking_delta" {
                                    "thinking"
                                } else {
                                    "signature"
                                };
                                let block = self
                                    .blocks
                                    .get_mut(&index)
                                    .context("Thinking delta without a block")?;
                                let mut value = string(block, key);
                                value.push_str(&string(d, key));
                                block[key] = json!(value);
                            }
                            _ => (),
                        }
                    }
                    "content_block_stop" => {
                        if let Some(args) = self.arguments.remove(&index) {
                            let block = self
                                .blocks
                                .get_mut(&index)
                                .context("Tool arguments without a block")?;
                            block["input"] = serde_json::from_str(&args).map_err(|_| {
                                anyhow::anyhow!("AI tool arguments are incomplete JSON")
                            })?;
                        }
                    }
                    "message_delta" => {
                        self.reason = string(&v["delta"], "stop_reason");
                        let usage = self.usage.get_or_insert((0, 0));
                        usage.1 = v["usage"]["output_tokens"].as_u64().unwrap_or(0);
                    }
                    "message_stop" => self.done = true,
                    "error" => bail!("AI provider reported a stream error"),
                    _ => (),
                }
            }
            Provider::OpenaiCompatible => {
                if let Some(usage) = v.get("usage").filter(|u| u.is_object()) {
                    self.usage = Some((
                        usage["prompt_tokens"].as_u64().unwrap_or(0),
                        usage["completion_tokens"].as_u64().unwrap_or(0),
                    ));
                }
                if let Some(choice) = v["choices"].as_array().and_then(|a| a.first()) {
                    let d = &choice["delta"];
                    if let Some(text) = d["content"].as_str() {
                        delta = Some(text.into());
                    }
                    self.thinking
                        .push_str(d["reasoning_content"].as_str().unwrap_or_default());
                    if let Some(calls) = d["tool_calls"].as_array() {
                        for call in calls {
                            let i = call["index"]
                                .as_u64()
                                .context("Tool call index is missing")?
                                as usize;
                            let item = self.functions.entry(i).or_default();
                            item.id.push_str(call["id"].as_str().unwrap_or_default());
                            item.name
                                .push_str(call["function"]["name"].as_str().unwrap_or_default());
                            item.arguments.push_str(
                                call["function"]["arguments"].as_str().unwrap_or_default(),
                            );
                        }
                    }
                    if let Some(reason) = choice["finish_reason"].as_str() {
                        self.reason = reason.into();
                    }
                }
            }
            Provider::Ollama => {
                let message = &v["message"];
                if let Some(text) = message["content"].as_str() {
                    delta = Some(text.into());
                }
                self.thinking
                    .push_str(message["thinking"].as_str().unwrap_or_default());
                if let Some(calls) = message["tool_calls"].as_array() {
                    for call in calls {
                        self.output.push(call.clone());
                    }
                }
                if v["done"] == true {
                    self.done = true;
                    self.reason = string(&v, "done_reason");
                    self.usage = Some((
                        v["prompt_eval_count"].as_u64().unwrap_or(0),
                        v["eval_count"].as_u64().unwrap_or(0),
                    ));
                }
            }
        }
        if let Some(d) = &delta {
            self.text.push_str(d);
        }
        ensure!(
            self.text.len() <= 1024 * 1024
                && self.thinking.len() <= 2 * 1024 * 1024
                && self.functions.len() <= 128
                && self.output.len() <= 256
                && self.blocks.len() <= 256,
            "AI response exceeded its item limit"
        );
        Ok(delta.filter(|s| !s.is_empty()))
    }
    pub fn complete(&self) -> bool {
        self.done
    }
    pub fn finish(self) -> Result<Decoded> {
        ensure!(
            self.done || (self.kind == Provider::OpenaiCompatible && !self.reason.is_empty()),
            "AI stream ended before completion"
        );
        ensure!(
            !matches!(self.reason.as_str(), "length" | "max_tokens"),
            "AI response reached the output token limit"
        );
        ensure!(
            self.arguments.is_empty(),
            "AI stream ended with incomplete tool arguments"
        );
        let mut calls = vec![];
        let mut text = self.text.clone();
        let messages = match self.kind {
            Provider::Openai => {
                for item in &self.output {
                    if item["type"] == "function_call" {
                        let arguments = serde_json::from_str(
                            item["arguments"]
                                .as_str()
                                .context("Tool arguments are missing")?,
                        )
                        .map_err(|_| anyhow::anyhow!("AI tool arguments are invalid JSON"))?;
                        calls.push(Call {
                            id: string(item, "call_id"),
                            name: string(item, "name"),
                            arguments,
                        });
                    }
                }
                if text.is_empty() {
                    for item in &self.output {
                        if let Some(content) = item["content"].as_array() {
                            for c in content {
                                if c["type"] == "refusal" {
                                    text.push_str(c["refusal"].as_str().unwrap_or_default());
                                }
                                if c["type"] == "output_text" {
                                    text.push_str(c["text"].as_str().unwrap_or_default());
                                }
                            }
                        }
                    }
                }
                self.output
            }
            Provider::Anthropic => {
                let blocks: Vec<_> = self.blocks.into_values().collect();
                for block in &blocks {
                    if block["type"] == "tool_use" {
                        calls.push(Call {
                            id: string(block, "id"),
                            name: string(block, "name"),
                            arguments: block["input"].clone(),
                        });
                    }
                }
                vec![json!({"role":"assistant","content":blocks})]
            }
            Provider::OpenaiCompatible => {
                let mut functions = vec![];
                for (_, f) in self.functions {
                    let arguments = serde_json::from_str(&f.arguments)
                        .map_err(|_| anyhow::anyhow!("AI tool arguments are invalid JSON"))?;
                    functions.push(json!({"id":f.id,"type":"function","function":{"name":f.name,"arguments":f.arguments}}));
                    calls.push(Call {
                        id: f.id,
                        name: f.name,
                        arguments,
                    });
                }
                let mut message = json!({"role":"assistant","content":text});
                if !functions.is_empty() {
                    message["tool_calls"] = json!(functions);
                }
                if !self.thinking.is_empty() {
                    message["reasoning_content"] = json!(self.thinking);
                }
                vec![message]
            }
            Provider::Ollama => {
                for (i, call) in self.output.iter().enumerate() {
                    calls.push(Call {
                        id: format!("ollama-{i}"),
                        name: string(&call["function"], "name"),
                        arguments: call["function"]["arguments"].clone(),
                    });
                }
                let mut message = json!({"role":"assistant","content":text});
                if !self.output.is_empty() {
                    message["tool_calls"] = json!(self.output);
                }
                if !self.thinking.is_empty() {
                    message["thinking"] = json!(self.thinking);
                }
                vec![message]
            }
        };
        let mut ids = std::collections::HashSet::new();
        for call in &calls {
            ensure!(
                ids.insert(&call.id)
                    && call.id.len() <= 256
                    && call.name.len() <= 128
                    && serde_json::to_vec(&call.arguments)?.len() <= 65536,
                "AI provider returned duplicate or oversized tool calls"
            );
            ensure!(
                !call.id.is_empty() && !call.name.is_empty() && call.arguments.is_object(),
                "AI provider returned an invalid tool call"
            );
        }
        Ok(Decoded {
            text,
            streamed_text: self.text,
            calls,
            messages,
            usage: self.usage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_utf8_multiline_sse_and_ndjson_frames() {
        let mut f = Framer::new(false);
        let bytes = "data: {\"text\":\"café 🔎\"}\r\n\r\n".as_bytes();
        let mut frames = vec![];
        for byte in bytes {
            frames.extend(f.push(&[*byte]).unwrap());
        }
        assert_eq!(frames, vec!["{\"text\":\"café 🔎\"}"]);
        assert!(f.finish().unwrap().is_empty());
        let mut f = Framer::new(true);
        assert!(f.push(b"{\"done\":true}").unwrap().is_empty());
        assert_eq!(f.finish().unwrap(), vec!["{\"done\":true}"]);
        let mut f = Framer::new(false);
        f.push(b"data: {\"part\":true}\n").unwrap();
        assert!(f.finish().is_err());
    }
    #[test]
    fn responses_retain_reasoning_and_reject_unfinished_calls() {
        let mut d = Decoder::new(Provider::Openai);
        d.push(&json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"one","name":"list_apks","arguments":"{}"}}).to_string()).unwrap();
        assert!(d.finish().is_err());
        let mut d = Decoder::new(Provider::Openai);
        d.push(&json!({"type":"response.completed","response":{"output":[{"type":"reasoning","encrypted_content":"opaque"},{"type":"function_call","call_id":"one","name":"list_apks","arguments":"{}"}]}}).to_string()).unwrap();
        let result = d.finish().unwrap();
        assert_eq!(result.calls.len(), 1);
        assert_eq!(result.messages[0]["encrypted_content"], "opaque");
        assert!(result.text.is_empty());
    }
    #[test]
    fn truncated_anthropic_arguments_are_never_executed() {
        let mut d = Decoder::new(Provider::Anthropic);
        for value in [
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"one","name":"list_apks","input":{}}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{"}}),
            json!({"type":"message_stop"}),
        ] {
            d.push(&value.to_string()).unwrap();
        }
        assert!(d.finish().is_err());
    }
    #[test]
    fn chat_call_fragments_preserve_thinking_without_displaying_it() {
        let mut d = Decoder::new(Provider::OpenaiCompatible);
        d.push(&json!({"choices":[{"delta":{"reasoning_content":"private","tool_calls":[{"index":0,"id":"call-1","function":{"name":"list_apks","arguments":"{"}}]},"finish_reason":null}]}).to_string()).unwrap();
        d.push(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]},"finish_reason":"tool_calls"}]}).to_string()).unwrap();
        d.push("[DONE]").unwrap();
        let result = d.finish().unwrap();
        assert!(result.text.is_empty());
        assert_eq!(result.calls[0].arguments, json!({}));
        assert_eq!(result.messages[0]["reasoning_content"], "private");
    }
}
