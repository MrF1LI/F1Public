//! The single catalog used for model tool discovery, authorization and dispatch.
//! Protocol adapters translate entries; project operations remain in Workspace.
use super::tools::{self, Definition};
#[cfg(any(feature = "ai-opencode", test))]
use serde_json::Value;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Workspace,
    Endpoints,
    Vulnerabilities,
    Annotation,
    Rename,
    Plan,
    Dynamic,
    Poc,
}

#[derive(Clone)]
#[cfg_attr(
    not(any(feature = "ai-model-api", feature = "ai-opencode", test)),
    allow(dead_code)
)]
pub(crate) struct Entry {
    pub definition: Definition,
    pub route: Route,
}
impl Entry {
    fn new(route: Route, definition: Definition) -> Self {
        Self { route, definition }
    }
    #[cfg(any(feature = "ai-opencode", test))]
    pub fn mcp(&self) -> Value {
        let definition = &self.definition;
        json!({"name":definition.name,"description":definition.description,"inputSchema":definition.parameters,
            "annotations":{"readOnlyHint":definition.read_only,"destructiveHint":definition.destructive,"openWorldHint":definition.execution}})
    }
}

pub(crate) fn catalog() -> Vec<Entry> {
    let mut entries: Vec<_> = tools::definitions()
        .into_iter()
        .map(|d| Entry::new(Route::Workspace, d))
        .collect();
    entries.push(Entry::new(Route::Rename, tools::Definition {
                name:"rename_symbol",read_only:false,execution:false,destructive:true,
                description:"Semantic JADX rename using source_hash and 1-based Unicode coordinates from list_symbols after reading source. Empty new_name resets. Regenerates references; re-read afterward. APK/runtime names stay unchanged.",
                parameters:tools::schema(json!({"package":tools::package(),"file":{"type":"string"},"line":{"type":"integer","minimum":1},"column":{"type":"integer","minimum":1},"source_hash":{"type":"string"},"new_name":{"type":"string"}})),
            }));
    entries.push(Entry::new(Route::Annotation, tools::Definition {
                name:"annotate_code", read_only:false,execution:false,destructive:false,
                description:"Save an additive annotation: supply source_hash and an EXACT unique quote from read_file or verified selection, preserving whitespace; max 32 KiB. Explain the inspected evidence. Existing highlights stay intact.",
                parameters:tools::schema(json!({"package":tools::package(),"file":{"type":"string"},
                    "source_hash":{"type":"string"},"quote":{"type":"string","description":"Exact, unique code excerpt, preserving indentation and newlines; maximum 32 KiB."},
                    "category":{"type":"string","enum":["needs_review","analyzed_safe","potential_issue","vulnerability","todo","interesting"]},
                    "description":{"type":"string","description":"Explain behavior, dependencies and the evidence for any security concern. Separate observations from hypotheses."}})),
            }));
    entries.push(Entry::new(Route::Plan, tools::Definition { name:"update_plan",read_only:true,execution:false,destructive:false,description:"Publish 1–8 brief task titles/statuses; at most one in-progress. Updates the display only, never private reasoning.",parameters:tools::schema(json!({"steps":{"type":"array","minItems":1,"maxItems":8,"items":tools::schema(json!({"title":{"type":"string"},"status":{"type":"string","enum":["pending","in-progress","completed","failed"]}}))}})) }));

    entries.extend(
        super::dynamic_tools::definitions()
            .into_iter()
            .map(|d| Entry::new(Route::Dynamic, d)),
    );
    entries.extend(
        super::poc_tools::definitions()
            .into_iter()
            .map(|d| Entry::new(Route::Poc, d)),
    );
    entries.extend(
        super::endpoint_tools::definitions()
            .into_iter()
            .map(|d| Entry::new(Route::Endpoints, d)),
    );
    entries.extend(
        super::vulnerability_tools::definitions()
            .into_iter()
            .map(|d| Entry::new(Route::Vulnerabilities, d)),
    );
    entries
}

pub(crate) fn known_names() -> Vec<&'static str> {
    catalog()
        .into_iter()
        .map(|entry| entry.definition.name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    #[test]
    fn every_tool_has_a_unique_strict_contract_and_consistent_effects() {
        let mut names = HashSet::new();
        for entry in catalog() {
            let definition = &entry.definition;
            assert!(names.insert(definition.name));
            assert!(!definition.description.trim().is_empty());
            assert_eq!(definition.parameters["additionalProperties"], false);
            assert!(!definition.execution || !definition.read_only);
            assert!(entry.route != Route::Workspace || definition.read_only);
            assert_eq!(
                entry.mcp()["annotations"]["readOnlyHint"],
                definition.read_only
            );
            assert_eq!(
                entry.mcp()["annotations"]["openWorldHint"],
                definition.execution
            );
        }
        for name in ["run_dynamic_script", "run_poc_cell"] {
            let entry = catalog()
                .into_iter()
                .find(|e| e.definition.name == name)
                .unwrap();
            assert_eq!(entry.mcp()["annotations"]["openWorldHint"], true);
        }
    }
}

#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod authorization_tests {
    use crate::ai::{annotation_tests::Fixture, skills::TaskKind};
    use serde_json::json;

    #[tokio::test(flavor = "current_thread")]
    async fn task_scoped_tools_are_enforced_even_when_a_model_calls_an_unadvertised_name() {
        let mut fixture = Fixture::new();
        fixture.request.task = TaskKind::Analyze;
        let session = fixture.session();
        assert!(session.permits("read_file"));
        assert!(!session.permits("create_poc"));
        assert!(!session.permits("save_dynamic_script"));
        for name in ["create_poc", "save_dynamic_script", "made_up_tool"] {
            let error = session.invoke(name, json!({})).await.unwrap_err();
            assert!(error.to_string().contains("Unknown or disabled"));
        }
        assert!(
            fixture
                .ws
                .pocs(&fixture.request.project)
                .unwrap()
                .notebooks
                .is_empty()
        );
        let source = session.invoke("read_file", json!({"package":null,"file":"sources/MainActivity.java","start_line":1,"end_line":4})).await.unwrap();
        assert!(source["lines"].as_array().unwrap().len() == 4);
    }
}

#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod rejected_call_tests {
    use crate::ai::{Event, annotation_tests::Fixture};
    use serde_json::json;
    #[tokio::test(flavor = "current_thread")]
    async fn rejected_calls_are_visible_and_cannot_bypass_the_call_budget() {
        let mut f = Fixture::new();
        f.profile.max_tool_calls = 1;
        let session = f.session();
        assert!(session.invoke("invented_tool", json!({})).await.is_err());
        assert!(
            session
                .invoke("list_apks", json!({}))
                .await
                .unwrap_err()
                .to_string()
                .contains("limit")
        );
        let mut rejection = false;
        while let Ok(event) = f.received.try_recv() {
            if let Event::Tool { name, status } = event {
                rejection |= name == "invented_tool" && status == "error";
            }
        }
        assert!(rejection);
        assert!(f.ws.pocs(&f.request.project).unwrap().notebooks.is_empty());
    }
}
