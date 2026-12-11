//! Provider-independent operation receipts. Never stores tool output, code or credentials.
use super::budget::BudgetSnapshot;
use serde::Serialize;
#[derive(Clone, Debug, Serialize)]
pub struct ToolRecord {
    pub sequence: u32,
    pub name: String,
    pub file: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct TaskDiagnostics {
    pub budget: BudgetSnapshot,
    pub annotation_attempts: u32,
    pub annotations_created: u32,
    pub annotations_existing: u32,
    pub annotation_failures: u32,
    pub tool_calls: Vec<ToolRecord>,
    pub omitted_tool_records: u32,
}
impl TaskDiagnostics {
    pub fn annotations_incomplete(&self) -> bool {
        self.annotations_created == 0
            && self.annotations_existing == 0
            && self.annotation_failures > 0
    }
    pub fn annotation_warning(&self, expected: bool) -> Option<String> {
        if !expected || self.annotations_created > 0 || self.annotations_existing > 0 {
            return None;
        }
        Some(if self.annotation_attempts == 0 {
            "No annotations were saved: the model did not call annotate_code; this response is analysis text only.".into()
        } else {
            let reason = self
                .tool_calls
                .iter()
                .rev()
                .find(|t| t.name == "annotate_code" && t.error.is_some())
                .and_then(|t| t.error.as_deref())
                .unwrap_or("annotation calls failed");
            format!("No annotations were saved: {reason}. The annotation work is incomplete.")
        })
    }
    pub fn annotation_status(&self, writable: bool) -> String {
        if !writable {
            return "Analysis complete · annotations disabled".into();
        }
        if self.annotations_incomplete() {
            return "Analysis incomplete · 0 annotations saved".into();
        }
        let mut status = format!(
            "Analysis complete · {} annotations saved · {} existing confirmed",
            self.annotations_created, self.annotations_existing
        );
        if self.annotation_failures > 0 {
            status.push_str(&format!(" · {} failed attempts", self.annotation_failures));
        }
        status
    }
}
