use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf};
#[derive(Clone)]
pub struct Store {
    pub path: PathBuf,
}
impl Store {
    pub fn for_workspace(store: &crate::store::Store) -> Self {
        Self {
            path: store.index.with_file_name("ai-settings.json"),
        }
    }
    pub fn load(&self) -> Result<Settings> {
        match fs::symlink_metadata(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(e.into()),
            Ok(m) => ensure!(
                m.file_type().is_file() && m.len() <= 512 * 1024,
                "AI settings must be a regular file smaller than 512 KiB"
            ),
        }
        let bytes = fs::read(&self.path)?;
        // Do not include serde errors: malformed files might contain pasted credentials.
        let mut settings: Settings = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!("AI settings are invalid; the original file has been preserved")
        })?;
        settings.validate()?;
        settings.fingerprint = Some(hash(&bytes));
        Ok(settings)
    }
    pub fn save(&self, settings: &Settings) -> Result<Settings> {
        settings.validate()?;
        let parent = self.path.parent().context("Invalid settings path")?;
        fs::create_dir_all(parent)?;
        let _guard = crate::locking::Guard::try_acquire(&self.path.with_extension("lock"))?;
        let current = self.load()?;
        ensure!(
            current.fingerprint == settings.fingerprint,
            "AI settings changed in another F1 process; reload before saving"
        );
        self.publish(settings)
    }
    fn prepare(&self, settings: &Settings) -> Result<(tempfile::NamedTempFile, Vec<u8>)> {
        let parent = self.path.parent().context("Invalid settings path")?;
        let bytes = serde_json::to_vec_pretty(settings)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        Ok((file, bytes))
    }
    fn commit(
        &self,
        settings: &Settings,
        file: tempfile::NamedTempFile,
        bytes: &[u8],
    ) -> Result<Settings> {
        file.persist(&self.path).map_err(|e| e.error)?;
        let mut saved = settings.clone();
        saved.fingerprint = Some(hash(bytes));
        Ok(saved)
    }
    fn publish(&self, settings: &Settings) -> Result<Settings> {
        let (file, bytes) = self.prepare(settings)?;
        self.commit(settings, file, &bytes)
    }
    fn account(&self, profile: &Profile) -> String {
        format!(
            "{}:{}",
            hash(self.path.as_os_str().as_encoded_bytes()),
            profile.id
        )
    }
    pub fn credential_status(&self, profile: &Profile) -> Result<CredentialStatus> {
        self.credential_status_with(profile, &NativeVault)
    }
    pub fn credential_status_with(
        &self,
        profile: &Profile,
        vault: &dyn Vault,
    ) -> Result<CredentialStatus> {
        let secret = self.resolve_with(profile, vault)?;
        Ok(match profile.credential {
            Credential::None => CredentialStatus::NotRequired,
            _ if secret.is_some() => CredentialStatus::Available,
            _ => CredentialStatus::Missing,
        })
    }
    pub fn resolve_with(&self, profile: &Profile, vault: &dyn Vault) -> Result<Option<Secret>> {
        profile.validate()?;
        match &profile.credential {
            Credential::None => Ok(None),
            Credential::Environment { variable } => match std::env::var(variable) {
                Ok(s) if !s.is_empty() => Ok(Some(Secret::new(s)?)),
                Ok(_) | Err(std::env::VarError::NotPresent) => Ok(None),
                Err(_) => bail!("Credential environment variable must be valid UTF-8"),
            },
            Credential::Keychain => vault.get(&self.account(profile)),
        }
    }
    pub fn set_key(&self, profile: &Profile, secret: &Secret) -> Result<()> {
        self.set_key_with(profile, secret, &NativeVault)
    }
    pub fn set_key_with(
        &self,
        profile: &Profile,
        secret: &Secret,
        vault: &dyn Vault,
    ) -> Result<()> {
        let _guard = crate::locking::Guard::try_acquire(&self.path.with_extension("lock"))?;
        let saved = self.load()?;
        let existing = saved.profile(&profile.id)?;
        ensure!(
            existing.credential == Credential::Keychain,
            "Save this profile with Keychain authentication before setting its key"
        );
        ensure!(
            existing == profile,
            "AI profile changed; reload before saving its key"
        );
        vault.set(&self.account(existing), secret)
    }
    pub fn clear_key(&self, profile: &Profile) -> Result<()> {
        let _guard = crate::locking::Guard::try_acquire(&self.path.with_extension("lock"))?;
        self.load()?.profile(&profile.id)?;
        NativeVault.delete(&self.account(profile))
    }
    pub fn remove_profile(&self, settings: &Settings, name: &str) -> Result<Settings> {
        self.remove_profile_with(settings, name, &NativeVault)
    }
    pub fn remove_profile_with(
        &self,
        settings: &Settings,
        name: &str,
        vault: &dyn Vault,
    ) -> Result<Settings> {
        let _guard = crate::locking::Guard::try_acquire(&self.path.with_extension("lock"))?;
        let mut next = self.load()?;
        ensure!(
            next.fingerprint == settings.fingerprint,
            "AI settings changed in another F1 process; reload before removing a profile"
        );
        let profile = next.remove(name)?;
        let (file, bytes) = self.prepare(&next)?;
        if profile.credential == Credential::Keychain {
            vault.delete(&self.account(&profile))?;
        }
        // Stage and sync the replacement before touching the credential store.
        self.commit(&next, file, &bytes)
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
