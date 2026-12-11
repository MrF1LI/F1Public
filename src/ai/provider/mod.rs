use super::session::{Event, Events};
use super::tools::Definition;
use super::{Conversation, Profile, Provider, Secret};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::Duration;
mod decode;
use decode::{Decoder, Framer};
pub(crate) struct Call {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}
pub(crate) struct Turn {
    pub text: String,
    pub calls: Vec<Call>,
}
pub(crate) struct Client {
    profile: Profile,
    http: reqwest::Client,
    secret: Option<Secret>,
    messages: Vec<Value>,
    system: String,
}
impl Client {
    pub fn new(profile: &Profile, secret: Option<Secret>) -> Result<Self> {
        let url = url::Url::parse(&profile.endpoint)?;
        let local = url.host_str().is_some_and(|s| {
            s == "localhost"
                || s.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        ensure!(
            secret.is_none() || url.scheme() == "https" || local,
            "Endpoints carrying API keys must use HTTPS (HTTP is allowed for loopback servers)"
        );
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10.min(profile.timeout_seconds as u64)))
            .build()
            .context("Cannot initialize AI HTTP client")?;
        Ok(Self {
            profile: profile.clone(),
            http,
            secret,
            messages: vec![],
            system: String::new(),
        })
    }
    pub fn begin(&mut self, system: &str, conversation: &Conversation, user: &str) {
        self.system = system.into();
        self.messages.clear();
        if matches!(
            self.profile.provider,
            Provider::Ollama | Provider::OpenaiCompatible
        ) {
            self.messages
                .push(json!({"role":"system","content":system}));
        }
        for exchange in &conversation.exchanges {
            self.messages
                .push(json!({"role":"user","content":exchange.user}));
            self.messages
                .push(json!({"role":"assistant","content":exchange.assistant}));
        }
        self.messages.push(json!({"role":"user","content":user}));
    }
    fn body(&self, tools: &[Definition]) -> Value {
        let functions:Vec<_>=tools.iter().map(|t|match self.profile.provider {
            Provider::Openai=>json!({"type":"function","name":t.name,"description":t.description,"parameters":t.parameters,"strict":true}),
            Provider::Anthropic=>json!({"name":t.name,"description":t.description,"input_schema":t.parameters}),
            _=>json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.parameters}}),
        }).collect();
        let mut body = match self.profile.provider {
            Provider::Openai => {
                json!({"model":self.profile.model,"instructions":self.system,"input":self.messages,"tools":functions,"stream":true,"store":false,"include":["reasoning.encrypted_content"],"max_output_tokens":self.profile.output_tokens})
            }
            Provider::Anthropic => {
                json!({"model":self.profile.model,"system":self.system,"messages":self.messages,"tools":functions,"stream":true,"max_tokens":self.profile.output_tokens})
            }
            Provider::Ollama => {
                json!({"model":self.profile.model,"messages":self.messages,"tools":functions,"stream":true,"options":{"num_ctx":self.profile.context_tokens,"num_predict":self.profile.output_tokens}})
            }
            Provider::OpenaiCompatible => {
                json!({"model":self.profile.model,"messages":self.messages,"tools":functions,"stream":true,"max_tokens":self.profile.output_tokens})
            }
        };
        if tools.is_empty() {
            body.as_object_mut().unwrap().remove("tools");
        }
        body
    }
    pub fn size(&self, tools: &[Definition]) -> Result<usize> {
        Ok(serde_json::to_vec(&self.body(tools))?.len())
    }
    pub async fn turn(&mut self, tools: &[Definition], events: &Events) -> Result<Turn> {
        let route = match self.profile.provider {
            Provider::Openai => "responses",
            Provider::Anthropic if self.profile.endpoint.trim_end_matches('/').ends_with("/v1") => {
                "messages"
            }
            Provider::Anthropic => "v1/messages",
            Provider::Ollama
                if self
                    .profile
                    .endpoint
                    .trim_end_matches('/')
                    .ends_with("/api") =>
            {
                "chat"
            }
            Provider::Ollama => "api/chat",
            Provider::OpenaiCompatible => "chat/completions",
        };
        let endpoint = format!("{}/{}", self.profile.endpoint.trim_end_matches('/'), route);
        let mut request = self.http.post(&endpoint).json(&self.body(tools));
        if let Some(secret) = &self.secret {
            let value = if self.profile.provider == Provider::Anthropic {
                secret.expose().to_owned()
            } else {
                format!("Bearer {}", secret.expose())
            };
            let mut header = reqwest::header::HeaderValue::from_str(&value)
                .map_err(|_| anyhow::anyhow!("AI credential contains invalid header characters"))?;
            header.set_sensitive(true);
            request = request.header(
                if self.profile.provider == Provider::Anthropic {
                    "x-api-key"
                } else {
                    "authorization"
                },
                header,
            );
        }
        if self.profile.provider == Provider::Anthropic {
            request = request.header("anthropic-version", "2023-06-01");
        }
        let mut response = request.send().await.map_err(|_| {
            anyhow::anyhow!("AI connection failed; check endpoint, network, and TLS configuration")
        })?;
        let status = response.status();
        ensure!(
            status.is_success(),
            "AI provider returned HTTP {}. Check the model ID, endpoint, authentication, quotas, and tool support",
            status.as_u16()
        );
        let mut framer = Framer::new(self.profile.provider == Provider::Ollama);
        let mut decoder = Decoder::new(self.profile.provider);
        let mut total = 0usize;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("AI response stream was interrupted"))?
        {
            events.control.check()?;
            total += chunk.len();
            ensure!(
                total <= 8 * 1024 * 1024,
                "AI response stream exceeded 8 MiB"
            );
            for payload in framer.push(&chunk)? {
                if let Some(delta) = decoder.push(&payload)? {
                    events.send(Event::Text { delta }).await?;
                }
            }
            if decoder.complete() {
                break;
            }
        }
        if !decoder.complete() {
            for payload in framer.finish()? {
                if let Some(delta) = decoder.push(&payload)? {
                    events.send(Event::Text { delta }).await?;
                }
            }
        }
        let decoded = decoder.finish()?;
        if decoded.streamed_text.is_empty() && !decoded.text.is_empty() {
            events
                .send(Event::Text {
                    delta: decoded.text.clone(),
                })
                .await?;
        }
        if let Some((input_tokens, output_tokens)) = decoded.usage {
            events
                .send(Event::Usage {
                    input_tokens,
                    output_tokens,
                })
                .await?;
        }
        self.messages.extend(decoded.messages);
        Ok(Turn {
            text: decoded.text,
            calls: decoded.calls,
        })
    }
    pub fn tool_result(&mut self, id: &str, name: &str, content: &str) {
        if self.profile.provider == Provider::Anthropic
            && let Some(last) = self.messages.last_mut()
            && last["role"] == "user"
            && let Some(blocks) = last["content"].as_array_mut()
            && blocks.iter().all(|b| b["type"] == "tool_result")
        {
            blocks.push(json!({"type":"tool_result","tool_use_id":id,"content":content}));
            return;
        }
        self.messages.push(match self.profile.provider {
            Provider::Openai=>json!({"type":"function_call_output","call_id":id,"output":content}),
            Provider::Anthropic=>json!({"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":content}]}),
            Provider::Ollama=>json!({"role":"tool","tool_name":name,"content":content}),
            Provider::OpenaiCompatible=>json!({"role":"tool","tool_call_id":id,"content":content}),
        });
    }
}
