//! Reusable Dynamic script transactions and bounded instrumentation.
use super::{Application, Workspace};
use crate::dynamic::{
    self,
    component::Intent,
    session::{Event, RunOptions},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicScriptInput {
    pub tab_id: Option<u64>,
    pub component: Option<String>,
    pub name: String,
    pub source: String,
    pub expected_source_hash: Option<String>,
    pub intent: Option<Intent>,
    pub spawn: Option<bool>,
}
#[derive(Debug, Serialize)]
pub struct SavedScript {
    pub tab_id: u64,
    pub name: String,
    pub path: PathBuf,
    pub source_hash: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicExecution {
    pub tab_id: u64,
    pub script: String,
    pub source_hash: String,
    pub serial: Option<String>,
    pub spawn: bool,
    pub wait_seconds: u32,
    pub duration_seconds: u32,
    pub send_intent: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct PreparedExecution {
    pub package: String,
    pub serial: String,
    pub tab: dynamic::Tab,
    pub options: DynamicExecution,
}
#[derive(Debug, Serialize)]
pub struct ExecutionResult {
    pub ready: bool,
    pub intent_sent: bool,
    pub script_errors: u32,
    pub output: Vec<Event>,
    pub truncated: bool,
}
impl Workspace {
    /// Create/select a real component workspace and save a script using revision checks.
    /// Existing scripts require their exact current hash; unrelated scripts are preserved.
    pub fn put_dynamic_script(
        &self,
        app: &Application,
        input: DynamicScriptInput,
    ) -> Result<SavedScript> {
        self.check_cancel()?;
        ensure!(
            !(input.tab_id.is_some() && input.component.is_some()),
            "Choose a tab ID or component, not both"
        );
        ensure!(
            !input.source.trim().is_empty()
                && input.source.len() <= 256 * 1024
                && !input.source.contains('\0'),
            "Script must contain 1 byte–256 KiB of JavaScript"
        );
        let name = dynamic::script_name(&input.name)?;
        let (mut config, revision) = self.dynamic(app)?;
        if let Some(component) = &input.component {
            self.configure_component(app, &mut config, component)?;
        } else {
            config.active = config
                .tabs
                .iter()
                .position(|t| t.id == input.tab_id.unwrap_or(0))
                .context("Dynamic tab was not found")?;
        }
        let tab = &mut config.tabs[config.active];
        if let Some(intent) = input.intent {
            let target = tab
                .target
                .as_mut()
                .context("Intent configuration needs a component tab")?;
            target.intent = intent;
            dynamic::component::intent_args(target)?;
        }
        if let Some(spawn) = input.spawn {
            tab.spawn = spawn;
        }
        if let Some(index) = tab.scripts.iter().position(|s| s.name == name) {
            let script = &mut tab.scripts[index];
            ensure!(
                input.expected_source_hash.as_deref()
                    == Some(dynamic::script_hash(&script.source).as_str()),
                "Script already exists or changed; read_dynamic and supply its current source_hash before updating"
            );
            script.source = input.source;
            script.enabled = true;
            tab.selected_script = index;
        } else {
            ensure!(
                input.expected_source_hash.is_none(),
                "Script no longer exists; reload the workspace"
            );
            tab.add_script(name.clone(), input.source)?;
        }
        let saved = SavedScript {
            tab_id: tab.id,
            path: dynamic::script_path(&app.base, tab.id, &name)?,
            source_hash: dynamic::script_hash(&tab.scripts[tab.selected_script].source),
            name,
        };
        self.save_dynamic(app, &config, revision.as_deref())?;
        Ok(saved)
    }
    /// Resolve the exact device and script snapshot before asking a user to approve it.
    pub fn prepare_dynamic_execution(
        &self,
        app: &Application,
        options: DynamicExecution,
    ) -> Result<PreparedExecution> {
        self.check_cancel()?;
        ensure!(
            (1..=120).contains(&options.duration_seconds) && options.wait_seconds <= 60,
            "Run for 1–120 seconds; wait for an app for at most 60 seconds"
        );
        ensure!(
            !options.spawn || options.wait_seconds == 0,
            "Spawn mode does not wait for an existing process"
        );
        let (config, _) = self.dynamic(app)?;
        let mut tab = config
            .tabs
            .into_iter()
            .find(|t| t.id == options.tab_id)
            .context("Dynamic tab was not found")?;
        let name = dynamic::script_name(&options.script)?;
        let script = tab
            .scripts
            .iter()
            .find(|s| s.name == name)
            .context("Script was not found")?
            .clone();
        ensure!(
            dynamic::script_hash(&script.source) == options.source_hash,
            "Script changed; read_dynamic before running"
        );
        if options.send_intent {
            let target = tab
                .target
                .as_ref()
                .context("Select a component tab to send an intent")?;
            ensure!(
                target.package == app.apk.package
                    && self
                        .info_readonly(app)?
                        .components
                        .iter()
                        .any(|component| component.name == target.component.name
                            && component.kind == target.component.kind),
                "Intent target is not a manifest component of this APK"
            );
            dynamic::component::intent_args(
                tab.target
                    .as_ref()
                    .context("Select a component tab to send an intent")?,
            )?;
        }
        tab.scripts = vec![dynamic::Script {
            enabled: true,
            ..script
        }];
        tab.selected_script = 0;
        tab.builtins.clear();
        tab.spawn = options.spawn;
        let serial = crate::device::connected_serial_for(
            self.device_selection(options.serial.as_deref())?.as_deref(),
            &self.cancel,
        )?;
        // An environment override must not silently send approved instrumentation elsewhere.
        if let Ok(selected) = std::env::var("F1_FRIDA_DEVICE") {
            ensure!(
                selected == serial,
                "F1_FRIDA_DEVICE differs from the approved ADB device; use matching device IDs"
            );
        }
        Ok(PreparedExecution {
            package: app.apk.package.clone(),
            serial,
            tab,
            options,
        })
    }
    /// Runs only the approved snapshot. The owner must obtain any required user approval first.
    pub fn execute_dynamic(
        &self,
        plan: PreparedExecution,
        mut output: impl FnMut(Event),
    ) -> Result<ExecutionResult> {
        self.check_cancel()?;
        let mut run = dynamic::session::Run::start_with_options(
            plan.tab.clone(),
            plan.package,
            Some(plan.serial.clone()),
            Some(self.cancel.clone()),
            RunOptions {
                event_capacity: None,
                wait_seconds: plan.options.wait_seconds,
                library: Some(crate::scripts::Store::for_workspace(&self.store)),
            },
        )?;
        let started = Instant::now();
        let mut active = None;
        let mut result = ExecutionResult {
            ready: false,
            intent_sent: false,
            script_errors: 0,
            output: vec![],
            truncated: false,
        };
        let mut bytes = 0usize;
        loop {
            self.check_cancel()?;
            if active.is_some_and(|at: Instant| {
                at.elapsed() >= Duration::from_secs(plan.options.duration_seconds.into())
            }) {
                run.stop();
            }
            ensure!(
                started.elapsed()
                    < Duration::from_secs(
                        u64::from(plan.options.wait_seconds + plan.options.duration_seconds) + 45
                    ),
                "Instrumentation exceeded its execution limit"
            );
            let (events, done) = run.poll();
            for event in events {
                let ready = event.kind == "ready";
                if event.kind == "error" {
                    result.script_errors = result.script_errors.saturating_add(1);
                }
                bytes = bytes.saturating_add(event.message.len());
                if result.output.len() < 128 && bytes <= 32768 {
                    result.output.push(event.clone());
                } else {
                    result.truncated = true;
                }
                output(event);
                if ready && !result.ready {
                    result.ready = true;
                    active = Some(Instant::now());
                    if plan.options.send_intent {
                        self.check_cancel()?;
                        let text = dynamic::component::launch(
                            plan.tab.target.as_ref().unwrap(),
                            Some(&plan.serial),
                            &self.cancel,
                        )?;
                        result.intent_sent = true;
                        let event = Event::new("intent", text);
                        bytes = bytes.saturating_add(event.message.len());
                        if result.output.len() < 128 && bytes <= 32768 {
                            result.output.push(event.clone());
                        } else {
                            result.truncated = true;
                        }
                        output(event);
                    }
                }
            }
            if let Some(done) = done {
                done.map_err(anyhow::Error::msg)?;
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        Ok(result)
    }
}
