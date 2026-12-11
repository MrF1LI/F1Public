use super::*;
use crossterm::event::{KeyCode, KeyModifiers};
fn key(text: &str) -> Key {
    Key::parse(text).unwrap()
}
#[test]
fn defaults_are_unambiguous_and_existing_aliases_keep_their_actions() {
    let map = Keymap::default();
    map.validate().unwrap();
    for op in OPERATIONS.iter() {
        for context in Context::ALL {
            if op.active(context, false) {
                for stroke in &op.defaults {
                    assert_eq!(
                        map.resolve(stroke.event(), context, false).unwrap(),
                        stroke.event(),
                        "{} {context:?}",
                        op.id
                    );
                }
            }
        }
    }
    assert_eq!(
        key("?"),
        Key::from_event(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::SHIFT))
    );
    assert_eq!(key("A"), key("Shift+a"));
    assert_ne!(key("A"), key("a"));
    assert_eq!(key("!"), key("Shift+1"));
    assert_eq!(key("{"), key("Shift+["));
    assert_eq!(key(":"), key("Shift+;"));
    assert_eq!(key("Ctrl+S"), key("Ctrl+s"));
}
#[test]
fn conflicts_are_contextual_include_defaults_and_do_not_mutate_on_failure() {
    let mut map = Keymap::default();
    map.set("symbol.rename", key("F5")).unwrap(); // Frida/PoC F5 lives elsewhere.
    let before = map.bindings.clone();
    let error = map.set("ai.toggle", key("F5")).unwrap_err().to_string();
    assert!(
        error.contains("conflicts") && error.contains("Rename symbol"),
        "{error}"
    );
    assert_eq!(map.bindings, before);
    assert!(
        map.set("table.sort", key("f"))
            .unwrap_err()
            .to_string()
            .contains("Filter table")
    );
    assert!(map.set("code.copy", key("h")).is_err());
    assert!(map.set("ai.toggle", key("a")).is_err());
    assert!(map.set("ai.toggle", key("Ctrl+a")).is_err());
    assert!(map.set("poc.add", key("Esc")).is_err());
    assert!(map.set("project.new", key("Ctrl+i")).is_err());
}
#[test]
fn moved_defaults_are_disabled_without_cascading_or_breaking_text_entry() {
    let mut map = Keymap::default();
    map.set("search.local", key("Alt+f")).unwrap();
    assert!(
        map.resolve(key("/").event(), Context::Code, false)
            .is_none()
    );
    assert_eq!(
        map.resolve(key("Alt+f").event(), Context::Code, false)
            .unwrap()
            .code,
        KeyCode::Char('/')
    );
    assert_eq!(
        map.resolve(key("/").event(), Context::Code, true)
            .unwrap()
            .code,
        KeyCode::Char('/')
    );
    map.set("symbol.rename", key("F12")).unwrap();
    map.set("decompiler.rebuild", key("F6")).unwrap();
    assert_eq!(
        map.resolve(key("F6").event(), Context::Code, false)
            .unwrap()
            .code,
        KeyCode::Char('r')
    );
    assert_eq!(
        map.resolve(key("F12").event(), Context::Code, false)
            .unwrap()
            .code,
        KeyCode::F(6)
    );
    assert!(
        map.resolve(key("R").event(), Context::Code, false)
            .is_none()
    );
    assert!(map.reset(Some("symbol.rename")).is_err()); // F6 has been deliberately reassigned.
    map.reset(None).unwrap();
    assert!(map.bindings.is_empty());
    map.set("ai.toggle", key("F12")).unwrap();
    assert_eq!(
        map.resolve(key("F12").event(), Context::Modal, true)
            .unwrap()
            .code,
        KeyCode::F(8)
    );
    assert!(
        map.resolve(key("F8").event(), Context::Modal, true)
            .is_none()
    );
    assert!(
        map.hint("F8 AI / find", Context::Code, false)
            .contains("F12 AI")
    );
}
#[test]
fn settings_are_atomic_versioned_and_reject_stale_or_invalid_writes() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        path: temp.path().join("config/shortcuts.json"),
    };
    let mut map = store.load().unwrap();
    map.set("ai.toggle", key("F12")).unwrap();
    let saved = store.save(&map).unwrap();
    assert_eq!(store.load().unwrap().bindings, saved.bindings);
    assert!(store.save(&map).is_err());
    let bytes = std::fs::read(&store.path).unwrap();
    let mut invalid = saved.clone();
    invalid
        .bindings
        .insert("ai.toggle".into(), vec!["F2".into()]);
    assert!(store.save(&invalid).is_err());
    assert_eq!(std::fs::read(&store.path).unwrap(), bytes);
    std::fs::write(&store.path, b"{invalid").unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&saved).is_err());
    assert_eq!(std::fs::read(&store.path).unwrap(), b"{invalid");
}
#[test]
fn navigation_migration_preserves_custom_keys_without_new_default_collisions() {
    let mut map = Keymap {
        version: 1,
        ..Default::default()
    };
    map.bindings.insert("page.poc".into(), vec!["8".into()]);
    map.bindings.insert("page.api".into(), vec!["6".into()]);
    map.migrate().unwrap();
    map.validate().unwrap();
    assert_eq!(map.version, 2);
    assert_eq!(map.bindings["page.poc"], vec!["8"]);
    assert_eq!(map.bindings["page.api"], vec!["6"]);
    assert_ne!(
        map.keys(Keymap::operation("page.settings").unwrap()),
        vec![key("8")]
    );
    assert_ne!(
        map.keys(Keymap::operation("page.vulnerabilities").unwrap()),
        vec![key("6")]
    );
}
