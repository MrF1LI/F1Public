//! Execution consent is owned by F1, shared by direct models and external agents.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionMode {
    #[default]
    Ask,
    Auto,
}
impl ExecutionMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask each time",
            Self::Auto => "Auto",
        }
    }
}
impl std::str::FromStr for ExecutionMode {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Self> {
        match s {
            "ask" => Ok(Self::Ask),
            "auto" => Ok(Self::Auto),
            _ => anyhow::bail!("Execution mode must be ask or auto"),
        }
    }
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
impl super::tool_session::Session {
    pub(super) async fn approve(
        &self,
        prompt: String,
        details: String,
    ) -> anyhow::Result<super::Response> {
        self.check()?;
        anyhow::ensure!(self.writable, "Execution requires write access");
        if self.execution == ExecutionMode::Auto {
            self.events
                .send(super::Event::Progress {
                    task: super::ProgressTask {
                        id: format!(
                            "auto:{}",
                            crate::dynamic::script_hash(&format!("{prompt}\n{details}"))
                        ),
                        title: format!("Auto approved · {prompt}"),
                        status: super::TaskStatus::Completed,
                    },
                })
                .await?;
            return Ok(super::Response::Approve);
        }
        self.events
            .interactions
            .ask(
                &self.events,
                super::QuestionKind::Approval,
                prompt,
                vec![],
                details,
            )
            .await
    }
}
