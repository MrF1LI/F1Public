//! Visible work summaries, never private model reasoning or raw tool arguments.
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}
impl TaskStatus {
    pub fn symbol(&self) -> &'static str {
        match self {
            Self::Pending => "○",
            Self::InProgress => "→",
            Self::Completed => "✓",
            Self::Failed => "×",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskStep {
    pub title: String,
    pub status: TaskStatus,
}
#[derive(Clone, Debug, Serialize)]
pub struct ProgressTask {
    pub id: String,
    pub title: String,
    pub status: TaskStatus,
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
pub(super) fn clean(text: &str, max: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
pub(super) fn validate(steps: &mut [TaskStep]) -> Result<()> {
    ensure!(
        !steps.is_empty() && steps.len() <= 8,
        "Plan must contain 1–8 short tasks"
    );
    ensure!(
        steps
            .iter()
            .filter(|s| s.status == TaskStatus::InProgress)
            .count()
            <= 1,
        "Only one plan task can be in progress"
    );
    for step in steps {
        ensure!(
            !step.title.trim().is_empty() && step.title.len() <= 512,
            "Task title must contain 1–512 bytes"
        );
        step.title = clean(&step.title, 160);
    }
    Ok(())
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
pub(super) fn describe(name: &str, args: &Value) -> String {
    let text = |key: &str| clean(args[key].as_str().unwrap_or_default(), 180);
    let package = text("package");
    let scope = if package.is_empty() {
        String::new()
    } else {
        format!(" · {package}")
    };
    match name {
        "save_vulnerability" => format!("Save finding · {}{scope}", text("name")),
        "list_vulnerabilities" => format!("List vulnerability findings{scope}"),
        "record_scan_coverage" => format!("Save scan coverage and missing capabilities{scope}"),
        "list_pocs" => "List PoC notebooks".into(),
        "read_poc" | "create_poc" | "put_poc_cell" | "edit_poc" | "export_poc" | "run_poc_cell" => {
            format!(
                "{} · notebook {}",
                name.replace('_', " "),
                args["notebook_id"]
            )
        }
        "read_api_endpoint" => format!("Inspect API endpoint {}{scope}", text("id")),
        "update_api_endpoint" => format!(
            "Correct API endpoint {}: {} {}{scope}",
            text("id"),
            text("method"),
            text("path")
        ),
        "remove_api_endpoint" => format!(
            "Remove false API finding {}: {}{scope}",
            text("id"),
            text("reason")
        ),
        "list_api_endpoints" => format!("List saved API endpoints{scope}"),
        "save_api_endpoint" => format!(
            "Save API endpoint: {} {}{scope}",
            text("method"),
            text("path")
        ),
        "list_apks" => "List project applications".into(),
        "go_to_definition" => format!(
            "Resolve definition: {}:{}:{}{scope}",
            text("file"),
            args["line"],
            args["column"]
        ),
        "list_symbols" => format!("Resolve JADX symbols: {}{scope}", text("file")),
        "rename_symbol" => format!(
            "Rename JADX symbol in {} to {}{scope}",
            text("file"),
            text("new_name")
        ),
        "list_files" => format!("Find decompiled files: {}{scope}", text("filter")),
        "read_file" => format!(
            "Read {} · lines {}–{}{scope}",
            text("file"),
            args["start_line"],
            args["end_line"]
        ),
        "read_poc_output" => format!(
            "Read PoC {} run {} output · offset {}",
            args["notebook_id"],
            text("run_id"),
            args["offset"]
        ),
        "search_project" => format!(
            "Search {} for “{}”{scope}",
            if args["filenames"] == true {
                "file names"
            } else {
                "project code"
            },
            text("query")
        ),
        "get_static_info" => format!(
            "Read {} metadata{}{}",
            text("section"),
            if text("name").is_empty() {
                String::new()
            } else {
                format!(": {}", text("name"))
            },
            scope
        ),
        "list_annotations" => format!("Read annotations: {}{scope}", text("file")),
        "annotate_code" => format!("Annotate {} · {}{scope}", text("file"), text("category")),
        "read_dynamic" => format!(
            "Read Dynamic {}{scope}",
            if text("script").is_empty() {
                "tabs and scripts".into()
            } else {
                format!("script {}", text("script"))
            }
        ),
        "save_dynamic_script" => format!(
            "Save Frida script {}{}{}",
            text("name"),
            if text("component").is_empty() {
                String::new()
            } else {
                format!(" in {}", text("component"))
            },
            scope
        ),
        "run_dynamic_script" => format!(
            "Request approval to run {} · {} mode{scope}",
            text("script"),
            if args["spawn"] == true {
                "spawn"
            } else {
                "attach"
            }
        ),
        "ask_user" => format!("Ask: {}", text("question")),
        "update_plan" => "Update analysis tasks".into(),
        _ => clean(name, 180),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn descriptions_include_targets_without_copying_code_or_arbitrary_arguments() {
        let args = json!({"file":"sources/Main.java","start_line":12,"end_line":40,"source":"PRIVATE SOURCE","api_key":"SECRET"});
        let result = describe("read_file", &args);
        assert!(result.contains("sources/Main.java") && result.contains("12–40"));
        assert!(!result.contains("SECRET") && !result.contains("PRIVATE"));
        assert!(
            describe("search_project", &json!({"query":"KLOW","filenames":false})).contains("KLOW")
        );
    }
}
