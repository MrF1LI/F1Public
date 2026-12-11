use std::fs;

use super::*;
use std::cell::RefCell;
#[derive(Default)]
struct FakeVault {
    values: RefCell<std::collections::HashMap<String, String>>,
    fail: bool,
}
impl Vault for FakeVault {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        self.values
            .borrow()
            .get(key)
            .cloned()
            .map(Secret::new)
            .transpose()
    }
    fn set(&self, key: &str, secret: &Secret) -> Result<()> {
        ensure!(!self.fail, "Credential store unavailable");
        self.values
            .borrow_mut()
            .insert(key.into(), secret.expose().into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        ensure!(!self.fail, "Credential store unavailable");
        self.values.borrow_mut().remove(key);
        Ok(())
    }
}
fn profile() -> Profile {
    Profile::new("Local Qwen".into(), Provider::Ollama, "qwen3:8b".into())
}
#[test]
fn settings_roundtrip_default_and_conflicting_writers() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        path: temp.path().join("ai.json"),
    };
    let mut settings = store.load().unwrap();
    settings.upsert(profile()).unwrap();
    let saved = store.save(&settings).unwrap();
    assert_eq!(saved.profiles[0].model, "qwen3:8b");
    assert_eq!(saved.active, Some(saved.profiles[0].id.clone()));
    assert!(
        store
            .save(&settings)
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    let mut second = profile();
    second.id.push_str("-second");
    second.name = "Second".into();
    let mut next = store.load().unwrap();
    next.upsert(second.clone()).unwrap();
    next.active = Some(second.id);
    let next = store.save(&next).unwrap();
    let removed = store
        .remove_profile_with(&next, "Second", &FakeVault::default())
        .unwrap();
    assert_eq!(removed.profiles.len(), 1);
    assert_eq!(removed.active, saved.active);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&store.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
#[test]
fn secrets_stay_out_of_settings_and_failed_vault_preserves_profile() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        path: temp.path().join("ai.json"),
    };
    let mut p = profile();
    p.credential = Credential::Keychain;
    let mut settings = Settings::default();
    settings.upsert(p.clone()).unwrap();
    let settings = store.save(&settings).unwrap();
    let vault = FakeVault::default();
    store
        .set_key_with(
            &p,
            &Secret::new("secret-fixture-never-serialize".into()).unwrap(),
            &vault,
        )
        .unwrap();
    assert!(matches!(
        store.credential_status_with(&p, &vault).unwrap(),
        CredentialStatus::Available
    ));
    assert!(
        !fs::read_to_string(&store.path)
            .unwrap()
            .contains("secret-fixture")
    );
    let failed = FakeVault {
        fail: true,
        ..Default::default()
    };
    assert!(
        store
            .remove_profile_with(&settings, &p.id, &failed)
            .is_err()
    );
    assert_eq!(store.load().unwrap().profiles.len(), 1);
    let empty = store.remove_profile_with(&settings, &p.id, &vault).unwrap();
    assert!(empty.profiles.is_empty());
    assert!(vault.values.borrow().is_empty());
}
#[test]
fn invalid_settings_and_symlinks_are_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        path: temp.path().join("ai.json"),
    };
    let original = b"{\"accidental-key\":\"secret-value\"}";
    fs::write(&store.path, original).unwrap();
    let error = store.load().unwrap_err().to_string();
    assert!(!error.contains("secret-value"));
    assert!(store.save(&Settings::default()).is_err());
    assert_eq!(fs::read(&store.path).unwrap(), original);
    #[cfg(unix)]
    {
        fs::rename(&store.path, temp.path().join("original")).unwrap();
        std::os::unix::fs::symlink(temp.path().join("original"), &store.path).unwrap();
        assert!(store.load().is_err());
        assert_eq!(fs::read(temp.path().join("original")).unwrap(), original);
    }
}
#[test]
fn endpoint_variable_and_budget_validation() {
    let mut p = profile();
    for endpoint in [
        "file:///tmp/model",
        "https://key:secret@example.com",
        "https://example.com?key=secret",
        "https://example.com/#secret",
    ] {
        p.endpoint = endpoint.into();
        assert!(p.validate().is_err(), "{endpoint}");
    }
    p.endpoint = "http://[::1]:11434".into();
    assert!(p.validate().is_ok());
    p.output_tokens = p.context_tokens;
    assert!(p.validate().is_err());
    for variable in ["", "KEY=value", "secret-api-key", "1KEY", "A\nB"] {
        assert!(validate_variable(variable).is_err());
    }
    assert!(validate_variable("LOCAL_AI_KEY_2").is_ok());
    assert!(Secret::new("secret\nvalue".into()).is_err());
}
#[test]
fn settings_lock_fails_without_blocking_ui() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        path: temp.path().join("ai.json"),
    };
    let _guard = crate::locking::Guard::acquire(&store.path.with_extension("lock")).unwrap();
    let start = std::time::Instant::now();
    assert!(store.save(&Settings::default()).is_err());
    assert!(start.elapsed().as_secs() < 1);
}

#[test]
fn legacy_profiles_default_to_direct_backend_and_agent_settings_are_validated() {
    let original = profile();
    let mut value = serde_json::to_value(&original).unwrap();
    value.as_object_mut().unwrap().remove("backend");
    value.as_object_mut().unwrap().remove("executable");
    value["timeout_seconds"] = serde_json::json!(120);
    let mut restored: Profile = serde_json::from_value(value).unwrap();
    assert_eq!(restored.timeout_seconds, 120);
    assert_eq!(restored.backend, BackendKind::ModelApi);
    assert_eq!(restored.executable, "opencode");
    assert_eq!(restored.model, original.model);
    restored.backend = BackendKind::Opencode;
    restored.model = "opencode/model-free".into();
    assert!(restored.validate().is_ok());
    restored.credential = Credential::Keychain;
    assert!(restored.validate().is_err());
    restored.credential = Credential::None;
    restored.executable = "relative/bin/opencode".into();
    assert!(restored.validate().is_err());
    restored.executable = "/Applications/Open Code/bin/opencode".into();
    assert!(restored.validate().is_ok());
    restored.model = "model-without-provider".into();
    assert!(restored.validate().is_err());
}

#[test]
fn legacy_review_setting_migrates_without_a_fake_review_mode() {
    let old: Access = serde_json::from_str("\"review-changes\"").unwrap();
    assert_eq!(old, Access::TrustedProject);
    assert_eq!("review-changes".parse::<Access>().unwrap(), old);
    assert_eq!(old.label(), "Allow writes");
    assert_eq!(Access::ALL.len(), 2);
    assert_eq!(serde_json::to_string(&old).unwrap(), "\"trusted-project\"");
}
