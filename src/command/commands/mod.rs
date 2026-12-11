use super::run::Effect;
use super::run::{app, interrupted, notice, project, project_target};
use super::*;
use anyhow::{Context, Result, bail, ensure};
use f1tool::{annotations::Position, api::Workspace};
use serde_json::json;
use std::{
    io::{self, IsTerminal, Write},
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};
mod annotations;
mod apks;
mod decompiler;
mod devices;
mod doctor;
mod projects;
mod static_info;
mod streams;
pub(super) use annotations::annotation_command;
pub(super) use apks::apk_command;
pub(super) use decompiler::decompile_command;
pub(super) use devices::device_command;
pub(super) use doctor::doctor;
pub(super) use projects::project_command;
pub(super) use static_info::show_command;
pub(super) use streams::install;
pub(super) use streams::logcat;
pub(super) use streams::memory;

mod dynamic;
pub(super) use dynamic::dynamic_command;

mod ai;
pub(super) use ai::ai_command;

mod ai_analysis;
mod ai_skills;

mod poc;
pub(super) use poc::poc_command;

mod vulnerabilities;
pub(super) use vulnerabilities::vulnerability_command;
mod endpoints;
pub(super) use endpoints::endpoint_command;
