//! AI adapters for the same Dynamic API used by terminal frontends.
use super::tools::{self, Definition};
use serde_json::json;

pub(super) fn definitions() -> Vec<Definition> {
    let mut list = vec![Definition {
        name: "ask_user",
        read_only: true,
        execution: false,
        destructive: false,
        description: "Ask one missing detail/preference; options=[] for free text, max eight suggestions. Respect decline. Never request credentials or infer execution approval from an answer.",
        parameters: tools::schema(
            json!({"question":{"type":"string"},"options":{"type":"array","items":{"type":"string"},"maxItems":8}}),
        ),
    }];
    list.push(Definition {
            name:"save_dynamic_script", read_only:false, execution:false,destructive:true,
            description:"Save JS<=32KiB, never execute. component/tab_id select scope (nulls=Global). Names gain .js. Updates need expected_source_hash from read_dynamic; new=null. Intent is saved, not sent.",
            parameters:tools::schema(json!({"package":tools::package(),"tab_id":{"type":["integer","null"],"minimum":0},"component":{"type":["string","null"]},"name":{"type":"string"},"source":{"type":"string"},"expected_source_hash":{"type":["string","null"]},"spawn":{"type":["boolean","null"]},"intent":{"anyOf":[{"type":"null"},tools::schema(json!({"action":{"type":"string"},"uri":{"type":"string"},"category":{"type":"string"},"flags":{"type":"string"},"extras":{"type":"string","description":"JSON object of primitive extras, or empty string"}}))]}})),
        });
    list.push(Definition {
            name:"run_dynamic_script", read_only:false, execution:true,destructive:true,
            description:"Run one saved script/hash from read_dynamic via Ask/Auto consent. Wait<=60s, run<=120s, then unload. send_intent follows load, not Java callbacks; coordinate dependencies in JS.",
            parameters:tools::schema(json!({"package":tools::package(),"tab_id":{"type":"integer","minimum":0},"script":{"type":"string"},"source_hash":{"type":"string"},"serial":{"type":["string","null"]},"spawn":{"type":"boolean"},"wait_seconds":{"type":"integer","minimum":0,"maximum":60},"duration_seconds":{"type":"integer","minimum":1,"maximum":120},"send_intent":{"type":"boolean"}})),
        });
    list
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode"))]
mod runtime {
    use super::*;
    use crate::ai::{QuestionKind, Response, session::Event, tool_session::Session};
    use crate::api::{DynamicExecution, DynamicScriptInput};
    use anyhow::{Result, ensure};
    use serde::Deserialize;
    use serde_json::Value;
    use std::sync::Arc;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Ask {
        question: String,
        options: Vec<String>,
    }
    fn scoped_input<T: serde::de::DeserializeOwned>(
        mut value: Value,
    ) -> Result<(Option<String>, T)> {
        let fields = value
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("Tool arguments must be an object"))?;
        let package = serde_json::from_value(fields.remove("package").unwrap_or(Value::Null))?;
        Ok((package, serde_json::from_value(value)?))
    }

    impl Session {
        pub(in crate::ai) async fn invoke_dynamic(
            self: &Arc<Self>,
            name: &str,
            arguments: Value,
        ) -> Result<Value> {
            if name == "ask_user" {
                let input: Ask = serde_json::from_value(arguments)?;
                let reply = self
                    .events
                    .interactions
                    .ask(
                        &self.events,
                        QuestionKind::Question,
                        input.question,
                        input.options,
                        String::new(),
                    )
                    .await?;
                return Ok(match reply {
                    Response::Answer { value } => json!({"answered":true,"answer":value}),
                    _ => {
                        json!({"answered":false,"declined":true,"instruction":"The user declined or this interface cannot answer. Do not assume an answer or repeat the same question."})
                    }
                });
            }
            ensure!(
                self.writable,
                "This AI profile is read-only; Dynamic changes and execution are disabled"
            );
            match name {
                "save_dynamic_script" => {
                    let (package, input): (_, DynamicScriptInput) = scoped_input(arguments)?;
                    ensure!(
                        input.source.len() <= 32768,
                        "AI scripts may contain at most 32 KiB; split larger scripts"
                    );
                    let session = self.clone();
                    let (package, saved) = tokio::task::spawn_blocking(move || -> Result<_> {
                        session.check()?;
                        let scope = tools::scoped(session.package.as_deref(), package.as_deref())?;
                        let app = tools::application(&session.workspace, &session.project, scope)?;
                        let saved = session.workspace.put_dynamic_script(&app, input)?;
                        Ok((app.apk.package, saved))
                    })
                    .await??;
                    let event = Event::DynamicSaved {
                        package: package.clone(),
                        tab_id: saved.tab_id,
                        script: saved.name.clone(),
                    };
                    // Committed files remain visible even if cancellation races with the save.
                    if self.events.control.check().is_ok() {
                        self.events.send(event).await?;
                    } else {
                        let _ = self.events.tx.try_send(event);
                    }
                    Ok(json!({"saved":true,"package":package,"script":saved}))
                }
                "run_dynamic_script" => {
                    let (package, mut input): (_, DynamicExecution) = scoped_input(arguments)?;
                    if let Some(selected) = &self.device {
                        ensure!(
                            input
                                .serial
                                .as_ref()
                                .is_none_or(|serial| serial == selected),
                            "This task is bound to device {selected}; start a new task to select another device"
                        );
                        input.serial = Some(selected.clone());
                    }
                    let session = self.clone();
                    let plan = tokio::task::spawn_blocking(move || -> Result<_> {
                        session.check()?;
                        let scope = tools::scoped(session.package.as_deref(), package.as_deref())?;
                        let app = tools::application(&session.workspace, &session.project, scope)?;
                        session.workspace.prepare_dynamic_execution(&app, input)
                    })
                    .await??;
                    let details = format!(
                        "Device: {}\nPackage: {}\nMode: {} · wait {}s · run {}s\nIntent to send: {}\n\n{}\n{}",
                        plan.serial,
                        plan.package,
                        if plan.options.spawn {
                            "spawn"
                        } else {
                            "attach"
                        },
                        plan.options.wait_seconds,
                        plan.options.duration_seconds,
                        if plan.options.send_intent {
                            serde_json::to_string_pretty(&plan.tab.target)?
                        } else {
                            "none".into()
                        },
                        plan.tab.scripts[0].name,
                        plan.tab.scripts[0].source
                    );
                    let reply = self
                        .approve(
                            format!(
                                "Run {} on {} ({})? {} mode, {}s active, {}s wait. {}",
                                plan.tab.scripts[0].name,
                                plan.package,
                                plan.serial,
                                if plan.options.spawn {
                                    "Spawn"
                                } else {
                                    "Attach"
                                },
                                plan.options.duration_seconds,
                                plan.options.wait_seconds,
                                if plan.options.send_intent {
                                    "The saved component intent will also be sent."
                                } else {
                                    "No host intent will be sent."
                                }
                            ),
                            details,
                        )
                        .await?;
                    if !matches!(reply, Response::Approve) {
                        return Ok(
                            json!({"executed":false,"declined":true,"instruction":"Execution was declined. Keep the saved script; do not retry this action without a new user request."}),
                        );
                    }
                    self.check()?;
                    let executed_script = json!({"package":plan.package,"tab_id":plan.tab.id,"script":plan.tab.scripts[0].name,"source_hash":plan.options.source_hash});
                    let session = self.clone();
                    let result = tokio::task::spawn_blocking(move || {
                    let package = plan.package.clone();
                    let tab_id = plan.tab.id;
                    let mut dropped = 0usize;
                    let result = session.workspace.execute_dynamic(plan, |event| {
                        if session.events.tx.try_send(Event::DynamicOutput { package:package.clone(), tab_id, event }).is_err() { dropped += 1; }
                    });
                    if dropped > 0 { let _ = session.events.tx.try_send(Event::Status { message: format!("{dropped} live Frida messages omitted; output exceeded the interface buffer") }); }
                    result
                }).await??;
                    Ok(json!({"executed":true,"tested_script":executed_script,"result":result}))
                }
                _ => anyhow::bail!("Unknown Dynamic tool"),
            }
        }
    }
}
