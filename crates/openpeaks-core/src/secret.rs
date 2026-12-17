//! Secret values and where they live.
//!
//! `SecretString` zeroizes on drop and never prints its value. `SecretStore`
//! is the only persistence the core has: the TrainingPeaks cookie and one
//! provider OAuth record per provider, each under its own account name.
//! Production uses the macOS Keychain (`KeychainSecretStore`); mock runs and
//! tests use `InMemorySecretStore`, created empty, so a live credential can
//! never be read or sent to a mock origin. There is no plaintext fallback.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use zeroize::Zeroizing;

use crate::error::CoreError;

/// Keychain service shared by every OpenPeaks Coach item.
pub const KEYCHAIN_SERVICE: &str = "ai.openpeaks.coach";

/// A secret string: zeroized on drop, redacted in `Debug`/`Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// The raw value. Callers must only place it in a header/body/store, never a log.
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(redacted)")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(redacted)")
    }
}

/// Account names for one run mode. Release, debug-live and mock never share items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretAccounts {
    pub trainingpeaks_cookie: String,
    pub anthropic_oauth: String,
    pub codex_oauth: String,
}

impl SecretAccounts {
    pub fn release() -> Self {
        Self {
            trainingpeaks_cookie: "trainingpeaks-production-cookie".into(),
            anthropic_oauth: "anthropic-oauth".into(),
            codex_oauth: "openai-codex-oauth".into(),
        }
    }

    pub fn debug_live() -> Self {
        Self {
            trainingpeaks_cookie: "trainingpeaks-debug-cookie".into(),
            anthropic_oauth: "anthropic-debug-oauth".into(),
            codex_oauth: "openai-codex-debug-oauth".into(),
        }
    }
}

/// Synchronous secret persistence keyed by account name.
pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CoreError>;
    fn set(&self, account: &str, value: &SecretString) -> Result<(), CoreError>;
    /// Deleting an absent item succeeds.
    fn delete(&self, account: &str) -> Result<(), CoreError>;
}

/// macOS Keychain items under service `ai.openpeaks.coach`.
#[derive(Debug, Clone)]
pub struct KeychainSecretStore {
    service: String,
}

impl KeychainSecretStore {
    pub fn new() -> Self {
        Self {
            service: KEYCHAIN_SERVICE.to_owned(),
        }
    }

    fn entry(&self, account: &str) -> Result<keyring::Entry, CoreError> {
        keyring::Entry::new(&self.service, account).map_err(keychain_error)
    }
}

impl Default for KeychainSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

fn keychain_error(err: keyring::Error) -> CoreError {
    // keyring errors never contain the secret; keep only the class.
    let class = match err {
        keyring::Error::NoDefaultStore => "no keychain available",
        keyring::Error::NoStorageAccess(_) => "keychain access denied",
        keyring::Error::PlatformFailure(_) => "keychain platform failure",
        keyring::Error::BadEncoding(_) => "stored value is not UTF-8",
        keyring::Error::Ambiguous(_) => "ambiguous keychain item",
        _ => "keychain failure",
    };
    CoreError::Secret(class.to_owned())
}

impl SecretStore for KeychainSecretStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CoreError> {
        match self.entry(account)?.get_password() {
            Ok(value) => Ok(Some(SecretString::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(keychain_error(err)),
        }
    }

    fn set(&self, account: &str, value: &SecretString) -> Result<(), CoreError> {
        self.entry(account)?
            .set_password(value.expose())
            .map_err(keychain_error)
    }

    fn delete(&self, account: &str) -> Result<(), CoreError> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(keychain_error(err)),
        }
    }
}

/// Process-local store, empty at creation. Used for mock runs and tests.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    items: Mutex<HashMap<String, SecretString>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CoreError> {
        Ok(self.items.lock().expect("secret map").get(account).cloned())
    }

    fn set(&self, account: &str, value: &SecretString) -> Result<(), CoreError> {
        self.items
            .lock()
            .expect("secret map")
            .insert(account.to_owned(), value.clone());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), CoreError> {
        self.items.lock().expect("secret map").remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_never_prints_its_value() {
        let secret = SecretString::new("tok-123456");
        assert!(!format!("{secret:?}").contains("tok-123456"));
        assert!(!format!("{secret}").contains("tok-123456"));
        assert_eq!(secret.expose(), "tok-123456");
    }

    #[test]
    fn in_memory_store_roundtrip_and_delete() {
        let store = InMemorySecretStore::new();
        assert_eq!(store.get("a").unwrap(), None);
        store.set("a", &SecretString::new("v")).unwrap();
        assert_eq!(store.get("a").unwrap().unwrap().expose(), "v");
        store.delete("a").unwrap();
        store.delete("a").unwrap();
        assert_eq!(store.get("a").unwrap(), None);
    }

    /// Live Keychain check: `cargo test -p openpeaks-core keychain_roundtrip_and_delete -- --ignored`.
    /// Uses unique throwaway accounts and deletes them; never touches production items.
    #[test]
    #[ignore]
    fn keychain_roundtrip_and_delete() {
        let store = KeychainSecretStore::new();
        let suffix = uuid::Uuid::new_v4();
        for kind in ["cookie", "oauth"] {
            let account = format!("openpeaks-test-{kind}-{suffix}");
            let value = SecretString::new(format!("value-{suffix}"));
            let result = (|| {
                assert_eq!(store.get(&account)?, None);
                store.set(&account, &value)?;
                assert_eq!(store.get(&account)?.as_ref(), Some(&value));
                store.delete(&account)?;
                assert_eq!(store.get(&account)?, None);
                Ok::<_, CoreError>(())
            })();
            let _ = store.delete(&account);
            result.unwrap();
        }
    }
}
