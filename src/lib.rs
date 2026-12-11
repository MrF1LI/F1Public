//! Shared workspace API and terminal interface for F1.
pub mod ai;
pub mod analysis;
pub mod android;
#[cfg(feature = "tui")]
mod android_tui;
#[cfg(feature = "tui")]
mod annotation_note;
pub mod annotations;
#[cfg(feature = "tui")]
mod app;
pub mod code_edit;
#[cfg(feature = "tui")]
mod code_menu;
pub mod codeshare;
pub mod completion;
#[cfg(feature = "tui")]
mod completion_tui;
#[cfg(feature = "tui")]
mod content;
pub mod definitions;
pub mod deobfuscation;
pub mod device;
pub mod dynamic;
#[cfg(feature = "tui")]
mod dynamic_tui;
pub mod editor;
pub mod editor_session;
pub mod endpoints;
#[cfg(feature = "tui")]
mod endpoints_tui;
pub mod filesystem;
pub mod frida;
pub mod highlight;
pub mod icon;
pub mod install;
pub mod item_actions;
pub mod logcat;
pub mod manifest;
pub mod memory;
#[cfg(feature = "tui")]
mod page_focus;
pub mod poc;
pub mod scripts;
pub mod search;
#[cfg(feature = "tui")]
mod settings_tui;
pub mod store;
#[cfg(feature = "tui")]
mod ui;

pub mod api;
pub mod input;
pub mod locking;
pub mod renames;
pub mod report;
pub mod source;
#[cfg(feature = "tui")]
mod static_tui;
pub mod table_filter;
pub mod table_order;
#[cfg(feature = "tui")]
pub mod tui;

#[cfg(feature = "tui")]
mod ai_poc_tui;
#[cfg(feature = "tui")]
mod ai_tui;

#[cfg(feature = "tui")]
mod deobfuscation_tui;
#[cfg(feature = "tui")]
mod rename_tui;
#[cfg(feature = "tui")]
mod workflow_tui;

#[cfg(feature = "tui")]
mod definition_tui;
#[cfg(feature = "tui")]
mod terminal_keyboard;

#[cfg(feature = "tui")]
mod poc_tui;

#[cfg(all(test, feature = "tui"))]
mod file_menu_tests;

#[cfg(feature = "tui")]
mod markdown;

#[cfg(feature = "tui")]
mod project_panels;

#[cfg(feature = "tui")]
mod shortcut_tui;
#[cfg(feature = "tui")]
pub mod shortcuts;

pub mod sqlite;

pub mod vulnerabilities;
#[cfg(feature = "tui")]
mod vulnerabilities_tui;

mod code_syntax;
mod code_tree;
pub mod webviews;
#[cfg(feature = "tui")]
mod webviews_tui;
