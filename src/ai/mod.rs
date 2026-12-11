//! Provider-independent AI configuration and contextual analysis.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

/// Selects who owns the agent loop. Frontends submit the same Request for every backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    #[default]
    ModelApi,
    Opencode,
}
impl BackendKind {
    pub fn available(self) -> bool {
        match self {
            Self::ModelApi => cfg!(feature = "ai-model-api"),
            Self::Opencode => cfg!(feature = "ai-opencode"),
        }
    }
}
impl std::str::FromStr for BackendKind {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        match value {
            "model-api" => Ok(Self::ModelApi),
            "opencode" => Ok(Self::Opencode),
            _ => bail!("Backend must be model-api or opencode"),
        }
    }
}
/// Active-time budget for newly created AI profiles; user interaction pauses it. Saved profile limits are preserved.
pub const DEFAULT_TIMEOUT_SECONDS: u32 = 600;

fn default_executable() -> String {
    "opencode".into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    Openai,
    Anthropic,
    Ollama,
    OpenaiCompatible,
}
impl Provider {
    pub const ALL: [Self; 4] = [
        Self::Openai,
        Self::Anthropic,
        Self::Ollama,
        Self::OpenaiCompatible,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI",
            Self::Anthropic => "Anthropic / Claude",
            Self::Ollama => "Ollama",
            Self::OpenaiCompatible => "OpenAI-compatible",
        }
    }
    pub fn endpoint(self) -> &'static str {
        match self {
            Self::Openai => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Ollama => "http://localhost:11434",
            Self::OpenaiCompatible => "http://localhost:1234/v1",
        }
    }
    pub fn credential(self) -> Credential {
        match self {
            Self::Openai => Credential::Environment {
                variable: "OPENAI_API_KEY".into(),
            },
            Self::Anthropic => Credential::Environment {
                variable: "ANTHROPIC_API_KEY".into(),
            },
            Self::Ollama => Credential::None,
            Self::OpenaiCompatible => Credential::Environment {
                variable: "F1_AI_API_KEY".into(),
            },
        }
    }
}
impl std::str::FromStr for Provider {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "openai" => Ok(Self::Openai),
            "anthropic" => Ok(Self::Anthropic),
            "ollama" => Ok(Self::Ollama),
            "openai-compatible" => Ok(Self::OpenaiCompatible),
            _ => bail!("Provider must be openai, anthropic, ollama, or openai-compatible"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Credential {
    None,
    Environment { variable: String },
    Keychain,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Access {
    ReadOnly,
    #[default]
    #[serde(alias = "review-changes")]
    TrustedProject,
}
impl Access {
    pub const ALL: [Self; 2] = [Self::ReadOnly, Self::TrustedProject];
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read only",
            Self::TrustedProject => "Allow writes",
        }
    }
}
impl std::str::FromStr for Access {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "read-only" => Ok(Self::ReadOnly),
            "review-changes" => Ok(Self::TrustedProject),
            "trusted-project" => Ok(Self::TrustedProject),
            _ => bail!("Access must be read-only or trusted-project"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub provider: Provider,
    #[serde(default)]
    pub backend: BackendKind,
    #[serde(default = "default_executable")]
    pub executable: String,
    pub model: String,
    pub endpoint: String,
    pub credential: Credential,
    pub context_tokens: u32,
    pub output_tokens: u32,
    pub max_tool_calls: u32,
    pub timeout_seconds: u32,
    pub access: Access,
    #[serde(default)]
    pub execution: ExecutionMode,
    pub save_history: bool,
}
impl Profile {
    pub fn new(name: String, provider: Provider, model: String) -> Self {
        Self {
            id: format!(
                "p{}-{}",
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(),
                std::process::id()
            ),
            name,
            provider,
            backend: BackendKind::default(),
            executable: default_executable(),
            model,
            endpoint: provider.endpoint().into(),
            credential: provider.credential(),
            context_tokens: 32768,
            output_tokens: 4096,
            max_tool_calls: 24,
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            access: Access::default(),
            execution: ExecutionMode::default(),
            save_history: false,
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty()
                && self.id.len() <= 100
                && self
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "Invalid profile ID"
        );
        text(&self.name, 80, "Profile name")?;
        text(&self.model, 200, "Model")?;
        if self.backend == BackendKind::Opencode {
            text(&self.executable, 2048, "Agent executable")?;
            let path = std::path::Path::new(&self.executable);
            ensure!(
                path.is_absolute() || path.components().count() == 1,
                "Agent executable must be an absolute path or a command name on PATH"
            );
            ensure!(
                self.credential == Credential::None,
                "OpenCode manages its own authentication; use --auth none"
            );
            ensure!(
                self.model
                    .split_once('/')
                    .is_some_and(|(p, m)| !p.is_empty() && !m.is_empty()),
                "OpenCode model must include its provider, for example opencode/deepseek-v4.1-flash-free"
            );
        }
        ensure!(self.endpoint.len() <= 2048, "Endpoint is too long");
        let url =
            url::Url::parse(&self.endpoint).context("Endpoint must be a complete HTTP(S) URL")?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "Endpoint must use HTTP(S), without credentials, query, or fragment"
        );
        if let Credential::Environment { variable } = &self.credential {
            validate_variable(variable)?;
        }
        ensure!(
            (1024..=2_000_000).contains(&self.context_tokens)
                && self.output_tokens > 0
                && self.output_tokens < self.context_tokens,
            "Output tokens must be positive and below context tokens (1024–2000000)"
        );
        ensure!(
            (1..=1000).contains(&self.max_tool_calls),
            "Tool call limit must be between 1 and 1000"
        );
        ensure!(
            (1..=3600).contains(&self.timeout_seconds),
            "Timeout must be between 1 and 3600 seconds"
        );
        Ok(())
    }
    pub fn backend_label(&self) -> &'static str {
        match self.backend {
            BackendKind::ModelApi => self.provider.label(),
            BackendKind::Opencode => "OpenCode Agent",
        }
    }
}
fn text(s: &str, max: usize, name: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s == s.trim() && s.len() <= max && !s.chars().any(char::is_control),
        "{name} must contain 1–{max} characters without surrounding whitespace or control characters"
    );
    Ok(())
}
pub fn validate_variable(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 128
            && s.bytes().enumerate().all(|(i, c)| c == b'_'
                || c.is_ascii_alphabetic()
                || (i > 0 && c.is_ascii_digit())),
        "Enter an environment variable name, not its value"
    );
    Ok(())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version: u32,
    pub active: Option<String>,
    pub profiles: Vec<Profile>,
    #[serde(skip)]
    pub fingerprint: Option<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            active: None,
            profiles: vec![],
            fingerprint: None,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.profiles.len() <= 100,
            "Unsupported AI settings version or too many profiles"
        );
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for p in &self.profiles {
            p.validate()?;
            ensure!(
                ids.insert(&p.id) && names.insert(&p.name),
                "Profile names and IDs must be unique"
            );
        }
        ensure!(
            self.active.as_ref().is_none_or(|id| ids.contains(id)),
            "Default AI profile does not exist"
        );
        Ok(())
    }
    pub fn profile(&self, name: &str) -> Result<&Profile> {
        self.profiles
            .iter()
            .find(|p| p.name == name || p.id == name)
            .context("AI profile was not found")
    }
    pub fn upsert(&mut self, profile: Profile) -> Result<()> {
        profile.validate()?;
        let mut next = self.clone();
        if let Some(p) = next.profiles.iter_mut().find(|p| p.id == profile.id) {
            *p = profile;
        } else {
            next.profiles.push(profile);
        }
        if next.active.is_none() {
            next.active = next.profiles.first().map(|p| p.id.clone());
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
    pub fn remove(&mut self, name: &str) -> Result<Profile> {
        let id = self.profile(name)?.id.clone();
        let i = self.profiles.iter().position(|p| p.id == id).unwrap();
        let p = self.profiles.remove(i);
        if self.active.as_deref() == Some(&id) {
            self.active = self.profiles.first().map(|p| p.id.clone());
        }
        Ok(p)
    }
}

mod credentials;
pub mod skills;
mod store;
pub use credentials::{CredentialStatus, NativeVault, Secret, Vault};
pub use store::Store;
#[cfg(test)]
mod tests;

mod backend;
mod budget;
mod diagnostics;
pub use budget::BudgetSnapshot;
pub use diagnostics::{TaskDiagnostics, ToolRecord};
mod history;
mod interaction;
mod progress;
#[cfg(feature = "ai-model-api")]
mod provider;
mod session;
pub use interaction::{Question, QuestionKind, Response};
pub use progress::{ProgressTask, TaskStatus, TaskStep};
mod registry;
mod tools;
/// Shared skill management API; available even when no AI backend is compiled.
pub fn skill_catalog(store: &Store) -> Result<skills::Catalog> {
    skills::Catalog::load(store, &registry::known_names())
}
pub use session::{Conversation, Event, Exchange, Outcome, Request, Run, Selection};

#[cfg(test)]
mod tool_tests;

#[cfg(all(test, feature = "ai-model-api"))]
mod runtime_tests;

#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
mod tool_session;

pub const ANALYZE_PROMPT: &str = "Analyze this code and save useful annotations.";

#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod annotation_tests;

mod dynamic_tools;
mod endpoint_tools;
mod poc_tools;
mod vulnerability_tools;

#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod dynamic_tests;

#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod poc_tests;

#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod reliability_tests;

mod approval;
pub use approval::ExecutionMode;
