use super::*;
use zeroize::Zeroizing;
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CredentialStatus {
    NotRequired,
    Available,
    Missing,
}
impl CredentialStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotRequired => "Not required",
            Self::Available => "Available",
            Self::Missing => "Missing",
        }
    }
}
/// Deliberately neither Debug nor Serialize. Ownership zeroes the buffer on drop.
pub struct Secret(Zeroizing<String>);
impl Secret {
    pub fn new(value: String) -> Result<Self> {
        let value = Zeroizing::new(value);
        ensure!(
            !value.is_empty() && value.len() <= 16384 && !value.chars().any(char::is_control),
            "API key must be nonempty single-line text, at most 16 KiB"
        );
        Ok(Self(value))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}
pub trait Vault {
    fn get(&self, account: &str) -> Result<Option<Secret>>;
    fn set(&self, account: &str, secret: &Secret) -> Result<()>;
    fn delete(&self, account: &str) -> Result<()>;
}
pub struct NativeVault;
#[cfg(feature = "ai-keychain")]
impl NativeVault {
    fn entry(account: &str) -> Result<keyring::Entry> {
        keyring::Entry::new("f1tool.ai", account).map_err(|_| {
            anyhow::anyhow!(
                "OS credential store is unavailable; unlock it or use environment authentication"
            )
        })
    }
}
#[cfg(feature = "ai-keychain")]
impl Vault for NativeVault {
    fn get(&self, account: &str) -> Result<Option<Secret>> {
        match Self::entry(account)?.get_password() {
            Ok(s) => Ok(Some(Secret::new(s)?)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => bail!(
                "Cannot read the OS credential store; unlock it or use environment authentication"
            ),
        }
    }
    fn set(&self, account: &str, secret: &Secret) -> Result<()> {
        Self::entry(account)?.set_password(secret.expose()).map_err(|_| anyhow::anyhow!("Cannot save API key in the OS credential store; unlock it or use environment authentication"))
    }
    fn delete(&self, account: &str) -> Result<()> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => bail!("Cannot delete API key from the OS credential store"),
        }
    }
}

// Keep the configuration API usable when AI and native credential integration are omitted.
// Never report a disabled vault operation as successful or discard an existing credential.
#[cfg(not(feature = "ai-keychain"))]
impl Vault for NativeVault {
    fn get(&self, _account: &str) -> Result<Option<Secret>> {
        bail!(
            "Native AI credential storage is not included in this build; enable ai-keychain or use environment authentication"
        )
    }
    fn set(&self, _account: &str, _secret: &Secret) -> Result<()> {
        bail!(
            "Native AI credential storage is not included in this build; enable ai-keychain or use environment authentication"
        )
    }
    fn delete(&self, _account: &str) -> Result<()> {
        bail!(
            "Native AI credential storage is not included in this build; enable ai-keychain to remove a saved credential"
        )
    }
}

#[cfg(all(test, not(feature = "ai-keychain")))]
mod tests {
    use super::*;

    #[test]
    fn omitted_native_vault_never_claims_a_successful_credential_operation() {
        let secret = Secret::new("fixture-key".into()).unwrap();
        for result in [
            NativeVault.get("fixture").map(|_| ()),
            NativeVault.set("fixture", &secret),
            NativeVault.delete("fixture"),
        ] {
            let message = result.unwrap_err().to_string();
            assert!(message.contains("ai-keychain"));
            assert!(!message.contains("fixture-key"));
        }
    }
}
