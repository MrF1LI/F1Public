//! Optional AI discovery adapter. Core endpoint storage and parsing do not depend on AI.
use super::tools::{self, Definition};
use serde_json::json;
pub(super) fn definitions() -> Vec<Definition> {
    let proof = tools::schema(
        json!({"file":{"type":"string"},"source_hash":{"type":"string"},"quote":{"type":"string"}}),
    );
    vec![
        Definition {
            name: "read_api_request",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Read an endpoint/capture as an HTTP PoC cell; no network. Save via put_poc_cell and validate via run_poc_cell. Missing URL needs confirmation.",
            parameters: tools::schema(json!({"package":tools::package(),"id":{"type":"string"}})),
        },
        Definition {
            name: "read_api_endpoint",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Read one endpoint including its declaration, validation evidence and revision for optimistic edits.",
            parameters: tools::schema(json!({"package":tools::package(),"id":{"type":"string"}})),
        },
        Definition {
            name: "update_api_endpoint",
            read_only: false,
            execution: false,
            destructive: true,
            description: "Correct one existing endpoint by ID and expected_revision from list/read. Read supporting source first; evidence must be current, observed and uniquely quoted. Preserve meaningful query/path punctuation unless source proves a correction. Verify service-to-base linkage; null base_url explicitly clears an unproven domain. Does not send requests. Changes survive rescans of unchanged source.",
            parameters: tools::schema(
                json!({"package":tools::package(),"id":{"type":"string"},"expected_revision":{"type":"string"},"method":{"type":"string"},"path":{"type":"string"},"base_url":{"type":["string","null"]},"notes":{"type":"string"},"evidence":proof.clone()}),
            ),
        },
        Definition {
            name: "remove_api_endpoint",
            read_only: false,
            execution: false,
            destructive: true,
            description: "Remove a proven false-positive or duplicate endpoint with ID, expected_revision, reason and current observed source evidence. Uncertainty alone is not a reason to remove. Changes survive rescans while the original source is unchanged. Removes only the inventory finding, never source files.",
            parameters: tools::schema(
                json!({"package":tools::package(),"id":{"type":"string"},"expected_revision":{"type":"string"},"reason":{"type":"string"},"evidence":proof}),
            ),
        },
        Definition {
            name: "list_api_endpoints",
            read_only: true,
            execution: false,
            destructive: false,
            description: "Page saved endpoints/configuration for the scoped APK. List before adding to avoid duplicates. Does not scan or contact endpoints.",
            parameters: tools::schema(
                json!({"package":tools::package(),"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100}}),
            ),
        },
        Definition {
            name: "save_api_endpoint",
            read_only: false,
            execution: false,
            destructive: false,
            description: "Save a source-supported additional API endpoint. Read the evidence first; supply current source_hash and exact unique quote. Unresolved base_url is null. Never guess domain associations. Adds AI provenance; does not execute or contact an endpoint.",
            parameters: tools::schema(
                json!({"package":tools::package(),"method":{"type":"string"},"path":{"type":"string"},"base_url":{"type":["string","null"]},"notes":{"type":"string"},"file":{"type":"string"},"source_hash":{"type":"string"},"quote":{"type":"string"}}),
            ),
        },
    ]
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
impl super::tool_session::Session {
    pub(super) fn endpoint_tool(
        &self,
        name: &str,
        args: serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        use anyhow::ensure;
        use serde::Deserialize;
        self.check()?;
        if matches!(name, "read_api_endpoint" | "read_api_request") {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Read {
                package: Option<String>,
                id: String,
            }
            let input: Read = serde_json::from_value(args)?;
            let package = tools::scoped(self.package.as_deref(), input.package.as_deref())?;
            let app = tools::application(&self.workspace, &self.project, package)?;
            if name == "read_api_request" {
                return Ok(
                    json!({"cell":self.workspace.api_endpoint_http_cell(&app,&input.id)?,"executed":false}),
                );
            }
            let entry = self.workspace.api_endpoint(&app, &input.id)?;
            return Ok(json!({"endpoint":entry,"revision":entry.revision()}));
        }
        if matches!(name, "update_api_endpoint" | "remove_api_endpoint") {
            ensure!(self.writable, "This AI profile is read-only");
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Change {
                package: Option<String>,
                id: String,
                expected_revision: String,
                method: Option<String>,
                path: Option<String>,
                base_url: Option<String>,
                notes: Option<String>,
                reason: Option<String>,
                evidence: Proof,
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Proof {
                file: String,
                source_hash: String,
                quote: String,
            }
            let input: Change = serde_json::from_value(args)?;
            let package = tools::scoped(self.package.as_deref(), input.package.as_deref())?;
            let app = tools::application(&self.workspace, &self.project, package)?;
            let file = tools::relative(&input.evidence.file)?;
            let source = self.workspace.source(&app, file)?;
            let (start, end) = crate::annotations::locate(&source.code, &input.evidence.quote)?;
            self.require_observed_source(
                &app.apk.package,
                &source,
                &input.evidence.source_hash,
                start.line + 1,
                if end.column == 0 {
                    end.line
                } else {
                    end.line + 1
                },
            )?;
            let evidence = crate::endpoints::verify(
                &app.decompiler(),
                file,
                &input.evidence.source_hash,
                &input.evidence.quote,
            )?;
            let data = if name == "update_api_endpoint" {
                self.workspace.edit_api_endpoint(
                    &app,
                    &input.id,
                    crate::endpoints::Edit {
                        input: crate::endpoints::Input {
                            method: input
                                .method
                                .ok_or_else(|| anyhow::anyhow!("method required"))?,
                            path: input.path.ok_or_else(|| anyhow::anyhow!("path required"))?,
                            base_url: input.base_url,
                            notes: input
                                .notes
                                .ok_or_else(|| anyhow::anyhow!("notes required"))?,
                        },
                        expected_revision: input.expected_revision,
                        validation: Some(evidence),
                    },
                )?
            } else {
                self.workspace.remove_reviewed_api_endpoint(
                    &app,
                    &input.id,
                    &input.expected_revision,
                    input
                        .reason
                        .as_deref()
                        .ok_or_else(|| anyhow::anyhow!("reason required"))?,
                    evidence,
                )?
            };
            let entry = data.endpoints.iter().find(|e| e.id == input.id);
            return Ok(
                json!({"updated":true,"remaining":data.endpoints.len(),"endpoint":entry,"revision":entry.map(|e|e.revision())}),
            );
        }
        if name == "list_api_endpoints" {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Query {
                package: Option<String>,
                offset: usize,
                limit: usize,
            }
            let input: Query = serde_json::from_value(args)?;
            ensure!(
                (1..=100).contains(&input.limit),
                "Read 1–100 endpoints at a time"
            );
            let package = tools::scoped(self.package.as_deref(), input.package.as_deref())?;
            let app = tools::application(&self.workspace, &self.project, package)?;
            let mut inventory = self.workspace.api_endpoints(&app)?;
            let total = inventory.endpoints.len();
            inventory.endpoints = inventory
                .endpoints
                .into_iter()
                .skip(input.offset)
                .take(input.limit)
                .collect();
            let total_bases = inventory.base_urls.len();
            inventory.base_urls.truncate(100);
            let mut inventory_json = serde_json::to_value(&inventory)?;
            inventory_json
                .as_object_mut()
                .unwrap()
                .remove("adjustments");
            if let Some(entries) = inventory_json["endpoints"].as_array_mut() {
                for (value, entry) in entries.iter_mut().zip(&inventory.endpoints) {
                    value["revision"] = json!(entry.revision());
                }
            }
            return Ok(
                json!({"package":app.apk.package,"total":total,"offset":input.offset,"total_base_candidates":total_bases,"inventory":inventory_json}),
            );
        }
        ensure!(name == "save_api_endpoint", "Unknown endpoint tool");
        ensure!(self.writable, "This AI profile is read-only");
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            package: Option<String>,
            method: String,
            path: String,
            base_url: Option<String>,
            notes: String,
            file: String,
            source_hash: String,
            quote: String,
        }
        let input: Input = serde_json::from_value(args)?;
        let package = tools::scoped(self.package.as_deref(), input.package.as_deref())?;
        let app = tools::application(&self.workspace, &self.project, package)?;
        let file = tools::relative(&input.file)?;
        let source = self.workspace.source(&app, file)?;
        let (start, end) = crate::annotations::locate(&source.code, &input.quote)?;
        self.require_observed_source(
            &app.apk.package,
            &source,
            &input.source_hash,
            start.line + 1,
            if end.column == 0 {
                end.line
            } else {
                end.line + 1
            },
        )?;
        let method = input.method.trim().to_ascii_uppercase();
        let path = input.path.clone();
        let existing = self
            .workspace
            .api_endpoints(&app)?
            .endpoints
            .into_iter()
            .find(|e| {
                e.method == method
                    && e.path == path
                    && input
                        .base_url
                        .as_ref()
                        .is_none_or(|b| e.base_urls.contains(b))
            });
        if let Some(entry) = existing {
            return Ok(json!({"created":false,"endpoint":entry}));
        }
        let entry = self.workspace.save_ai_endpoint(
            &app,
            crate::endpoints::Input {
                method,
                path,
                base_url: input.base_url,
                notes: input.notes,
            },
            file,
            &input.source_hash,
            &input.quote,
        )?;
        Ok::<_, anyhow::Error>(json!({"created":true,"endpoint":entry}))
    }
}
#[cfg(all(test, any(feature = "ai-model-api", feature = "ai-opencode")))]
mod tests {
    use crate::ai::{Access, annotation_tests::Fixture};
    use serde_json::json;
    #[tokio::test(flavor = "current_thread")]
    async fn optional_skill_enforces_scope_read_evidence_and_write_policy() {
        let mut f = Fixture::new();
        let app =
            f.ws.application(&f.request.project, f.request.package.as_deref())
                .unwrap();
        let file = std::path::Path::new("sources/Endpoints.java");
        std::fs::write(
            app.decompiler().join(file),
            "class Endpoints { String endpoint = \"https://fixture.test/v1/test\"; }\n",
        )
        .unwrap();
        assert!(!f.session().permits("save_api_endpoint"));
        f.request.task = crate::ai::skills::TaskKind::DiscoverApi;
        f.request.skills.clear();
        let session = f.session();
        assert!(
            !session.permits("run_poc_cell")
                && !session.permits("save_dynamic_script")
                && !session.permits("annotate_code")
        );
        let source = f.ws.source(&app, file).unwrap();
        let input = json!({"package":null,"method":"GET","path":"https://fixture.test/v1/test","base_url":null,"notes":"Observed URL; method requires caller review.","file":"sources/Endpoints.java","source_hash":source.source_hash(),"quote":source.code[0]});
        assert!(
            session
                .invoke("save_api_endpoint", input.clone())
                .await
                .unwrap_err()
                .to_string()
                .contains("Read this source")
        );
        session
            .invoke(
                "read_file",
                json!({"package":null,"file":"sources/Endpoints.java","start_line":1,"end_line":1}),
            )
            .await
            .unwrap();
        let saved = session
            .invoke("save_api_endpoint", input.clone())
            .await
            .unwrap();
        assert_eq!(saved["created"], true);
        assert_eq!(saved["endpoint"]["origin"], "ai");
        let again = session
            .invoke("save_api_endpoint", input.clone())
            .await
            .unwrap();
        assert_eq!(again["created"], false);
        let list = session
            .invoke(
                "list_api_endpoints",
                json!({"package":null,"offset":0,"limit":25}),
            )
            .await
            .unwrap();
        assert_eq!(list["total"], 1);
        let mut escaped = input.clone();
        escaped["package"] = json!("com.outside");
        assert!(session.invoke("save_api_endpoint", escaped).await.is_err());
        f.profile.access = Access::ReadOnly;
        let read_only = f.session();
        assert!(read_only.permits("list_api_endpoints"));
        assert!(!read_only.permits("save_api_endpoint"));
        assert!(read_only.invoke("save_api_endpoint", input).await.is_err());
        assert_eq!(f.ws.api_endpoints(&app).unwrap().endpoints.len(), 1);
    }
    #[tokio::test(flavor = "current_thread")]
    async fn cleanup_tools_require_observed_evidence_revisions_and_a_writable_review_skill() {
        let mut f = Fixture::new();
        let app =
            f.ws.application(&f.request.project, f.request.package.as_deref())
                .unwrap();
        let file = std::path::Path::new("sources/Api.java");
        std::fs::write(
            app.decompiler().join(file),
            "interface Api { @GET(\"v1/test.?parameter=value\") Call test(); }\n",
        )
        .unwrap();
        let inventory = f.ws.discover_api_endpoints(&app, |_, _| {}).unwrap();
        let entry = &inventory.endpoints[0];
        f.request.task = crate::ai::skills::TaskKind::CleanApi;
        f.request.skills.clear();
        let session = f.session();
        assert!(session.permits("update_api_endpoint") && session.permits("remove_api_endpoint"));
        assert!(!session.permits("run_poc_cell") && !session.permits("run_dynamic_script"));
        let source = f.ws.source(&app, file).unwrap();
        let proof = json!({"file":"sources/Api.java","source_hash":source.source_hash(),"quote":source.code[0]});
        let args = json!({"package":null,"id":entry.id,"expected_revision":entry.revision(),"method":"GET","path":"v1/test.?parameter=value","base_url":"https://fixture.test/","notes":"Synthetic tool-contract test; not a real target.","evidence":proof});
        assert!(
            session
                .invoke("update_api_endpoint", args.clone())
                .await
                .is_err()
        );
        session
            .invoke(
                "read_file",
                json!({"package":null,"file":"sources/Api.java","start_line":1,"end_line":1}),
            )
            .await
            .unwrap();
        let result = session
            .invoke("update_api_endpoint", args.clone())
            .await
            .unwrap();
        assert_eq!(result["endpoint"]["id"], entry.id);
        assert_eq!(result["endpoint"]["path"], "v1/test.?parameter=value");
        assert!(session.invoke("update_api_endpoint", args).await.is_err());
        let remove = json!({"package":null,"id":entry.id,"expected_revision":result["revision"],"reason":"Synthetic false-positive removal test","evidence":proof});
        session
            .invoke("remove_api_endpoint", remove.clone())
            .await
            .unwrap();
        assert!(f.ws.api_endpoints(&app).unwrap().endpoints.is_empty());
        assert!(
            f.ws.discover_api_endpoints(&app, |_, _| {})
                .unwrap()
                .endpoints
                .is_empty()
        );
        f.profile.access = Access::ReadOnly;
        let read_only = f.session();
        assert!(read_only.permits("read_api_endpoint"));
        assert!(
            !read_only.permits("update_api_endpoint") && !read_only.permits("remove_api_endpoint")
        );
        assert!(
            read_only
                .invoke("remove_api_endpoint", remove)
                .await
                .is_err()
        );
    }
}
