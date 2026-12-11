//! Independent, versioned TUI key bindings. All frontends continue using the existing workspace API.
mod key;
mod registry;
mod store;
use anyhow::{Result, ensure};
use crossterm::event::{KeyEvent, KeyEventKind};
pub use key::Key;
pub use registry::{Context, OPERATIONS, Operation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub use store::Store;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keymap {
    pub version: u32,
    #[serde(default)]
    pub bindings: BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    pub(crate) fingerprint: Option<String>,
}
impl Default for Keymap {
    fn default() -> Self {
        Self {
            version: 2,
            bindings: BTreeMap::new(),
            fingerprint: None,
        }
    }
}
impl Keymap {
    pub(crate) fn migrate(&mut self) -> Result<()> {
        if self.version != 1 {
            return Ok(());
        }
        self.version = 2;
        // Keep explicit user bindings. Move only implicit defaults if an old binding owns them.
        for (id, default) in [
            ("page.poc", "7"),
            ("page.settings", "8"),
            ("page.vulnerabilities", "6"),
        ] {
            if self.bindings.contains_key(id) {
                continue;
            }
            let operation = Self::operation(id)?;
            let key = Key::parse(default)?;
            if OPERATIONS.iter().any(|other| {
                other.id != id
                    && other.contexts & operation.contexts != 0
                    && self.keys(other).contains(&key)
            }) {
                let fallback = (1..=12)
                    .map(|n| format!("Alt+{n}"))
                    .filter_map(|s| Key::parse(&s).ok())
                    .find(|candidate| {
                        !OPERATIONS.iter().any(|other| {
                            other.id != id
                                && other.contexts & operation.contexts != 0
                                && self.keys(other).contains(candidate)
                        })
                    })
                    .ok_or_else(|| {
                        anyhow::anyhow!("Cannot migrate navigation shortcuts without conflict")
                    })?;
                self.bindings.insert(id.into(), vec![fallback.to_string()]);
            }
        }
        self.validate()
    }
    pub fn keys(&self, operation: &Operation) -> Vec<Key> {
        self.bindings
            .get(operation.id)
            .map(|keys| keys.iter().filter_map(|k| Key::parse(k).ok()).collect())
            .unwrap_or_else(|| operation.defaults.clone())
    }
    pub fn label(&self, operation: &Operation) -> String {
        self.keys(operation)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" / ")
    }
    pub fn operation(id: &str) -> Result<&'static Operation> {
        OPERATIONS
            .iter()
            .find(|o| o.id == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown shortcut operation: {id}"))
    }
    pub fn set(&mut self, id: &str, key: Key) -> Result<()> {
        let operation = Self::operation(id)?;
        validate_key(operation, key)?;
        for other in OPERATIONS
            .iter()
            .filter(|o| o.id != id && o.contexts & operation.contexts != 0)
        {
            ensure!(
                !self.keys(other).contains(&key),
                "{key} conflicts with {} ({})",
                other.label,
                other.group
            );
        }
        let mut next = self.clone();
        next.bindings.insert(id.into(), vec![key.to_string()]);
        next.validate()?;
        *self = next;
        Ok(())
    }
    pub fn reset(&mut self, id: Option<&str>) -> Result<()> {
        let mut next = self.clone();
        if let Some(id) = id {
            Self::operation(id)?;
            next.bindings.remove(id);
        } else {
            next.bindings.clear();
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 2,
            "Unsupported shortcuts configuration version"
        );
        for (id, keys) in &self.bindings {
            let operation = Self::operation(id)?;
            ensure!(
                !keys.is_empty() && keys.len() <= 4,
                "Each operation needs one to four keys"
            );
            for text in keys {
                let key = Key::parse(text)?;
                validate_key(operation, key)?;
            }
        }
        for (index, left) in OPERATIONS.iter().enumerate() {
            let keys = self.keys(left);
            for right in &OPERATIONS[index + 1..] {
                if left.contexts & right.contexts != 0
                    && let Some(key) = self.keys(right).iter().find(|key| keys.contains(key))
                {
                    anyhow::bail!(
                        "{key} is shared by {} and {} in overlapping contexts",
                        left.label,
                        right.label
                    );
                }
            }
        }
        Ok(())
    }
    /// Resolve once, before dispatch: moved defaults are consumed, and key swaps never cascade.
    /// Text and modal handlers remain authoritative for navigation/typing keys.
    pub fn resolve(&self, key: KeyEvent, context: Context, typing: bool) -> Option<KeyEvent> {
        if key.kind == KeyEventKind::Release {
            return matches!(key.code, crossterm::event::KeyCode::Modifier(_)).then_some(key);
        }
        if key.modifiers.intersects(
            crossterm::event::KeyModifiers::SUPER
                | crossterm::event::KeyModifiers::HYPER
                | crossterm::event::KeyModifiers::META,
        ) {
            return Some(key);
        }
        let stroke = Key::from_event(key);
        let operations = OPERATIONS
            .iter()
            .filter(|o| o.active(context, typing))
            .collect::<Vec<_>>();
        if let Some(operation) = operations.iter().find(|o| self.keys(o).contains(&stroke)) {
            // Retain aliases (e.g. Shift+V) where the existing handler distinguishes them.
            let canonical = if operation.defaults.contains(&stroke) {
                stroke
            } else {
                operation.defaults[0]
            };
            let mut event = canonical.event();
            event.kind = key.kind;
            event.state = key.state;
            return Some(event);
        }
        if operations.iter().any(|o| {
            self.bindings.contains_key(o.id)
                && o.defaults.iter().any(|default| {
                    *default == stroke
                        || (default.modifiers.is_empty()
                            && default.code == stroke.code
                            && (!typing || matches!(default.code, crossterm::event::KeyCode::F(_))))
                })
        }) {
            return None;
        }
        Some(key)
    }
    pub fn hint(&self, hint: &str, context: Context, typing: bool) -> String {
        hint.split_whitespace()
            .map(|word| {
                OPERATIONS
                    .iter()
                    .filter(|o| o.active(context, typing) && self.bindings.contains_key(o.id))
                    .find(|o| o.defaults.iter().any(|k| Key::parse(word).ok() == Some(*k)))
                    .map(|o| self.label(o))
                    .unwrap_or_else(|| word.into())
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn validate_key(operation: &Operation, key: Key) -> Result<()> {
    use Context::*;
    ensure!(
        key.assignable() || operation.defaults.contains(&key),
        "This key is reserved for text entry or navigation; use a letter, F-key, Ctrl or Alt combination"
    );
    ensure!(
        !operation.typing || !key.text_key(),
        "This operation also works during text entry; use an F-key or Ctrl/Alt combination"
    );
    if operation.defaults.contains(&key) {
        return Ok(());
    }
    ensure!(
        !operation.typing
            || ![
                "Ctrl+a", "Ctrl+u", "Ctrl+z", "Ctrl+y", "Ctrl+v", "Ctrl+x", "Ctrl+t"
            ]
            .iter()
            .any(|k| Key::parse(k).ok() == Some(key)),
        "This combination is reserved for text editing"
    );
    for (contexts, keys, label) in [
        (&[Code, Script][..], "h j k l g G 0", "code cursor movement"),
        (
            &[
                Files,
                Projects,
                ApiTable,
                ApiSource,
                ApiResponse,
                Vulnerabilities,
            ][..],
            "j k",
            "list navigation",
        ),
        (&[Files][..], "h l", "folder navigation"),
        (&[Shortcuts][..], "e r R l /", "shortcut configuration"),
    ] {
        if contexts.iter().any(|c| operation.contexts & c.bit() != 0) {
            ensure!(
                !keys
                    .split_whitespace()
                    .any(|k| Key::parse(k).ok() == Some(key)),
                "{key} conflicts with {label}"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
