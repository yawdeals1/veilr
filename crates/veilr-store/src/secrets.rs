//! [`SecretsService`] over Windows Credential Manager (SET-002, CON-07).
//!
//! Keys are stored with `keyring` under service [`KEYRING_SERVICE`] and account
//! `<provider_id>`. They never touch SQLite, settings JSON, logs or error messages.
//!
//! Reading a key back is deliberately **not** part of the contract trait:
//! [`KeyringSecretsService::read_key`] exists only on this concrete type, which only
//! Track B services hold (the provider service in `veilr-llm`), so the UI (through the
//! contract trait) can only learn whether a key is set. Keys read inside Track B are wrapped in [`Zeroizing`] so they are wiped from
//! memory when dropped.
//!
//! The Windows-specific backend sits behind the private `KeyBackend` trait (POR-001);
//! other platforms get a backend that reports the store as unavailable.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use veilr_contract::{SecretsService, UserError};
use zeroize::Zeroizing;

use crate::error::{Result, StoreError};

/// Credential Manager service name used by the app.
pub const KEYRING_SERVICE: &str = "veilr";

/// Longest provider id accepted (it becomes the Credential Manager account name).
const MAX_PROVIDER_ID_LEN: usize = 128;
/// Credential Manager's generic credential blob limit (`CRED_MAX_CREDENTIAL_BLOB_SIZE`).
const MAX_KEY_BYTES: usize = 2560;

/// Where key material actually lives. Crate-private so nothing outside Track B's store
/// can read keys.
pub(crate) trait KeyBackend: Send + Sync {
    fn set(&self, account: &str, value: &str) -> Result<()>;
    fn get(&self, account: &str) -> Result<Option<Zeroizing<String>>>;
    fn delete(&self, account: &str) -> Result<()>;
}

#[cfg(target_os = "windows")]
mod windows {
    //! Windows Credential Manager via `keyring` (`windows-native`).

    use super::{KeyBackend, Result, StoreError, Zeroizing};

    /// Maps a keyring error to [`StoreError::Credentials`] without ever including
    /// credential bytes (`BadEncoding` carries the raw secret, so it is described only).
    fn map_err(e: keyring::Error) -> StoreError {
        let what = match &e {
            keyring::Error::BadEncoding(_) => "stored credential is not valid UTF-8".to_string(),
            keyring::Error::PlatformFailure(inner) => format!("platform failure: {inner}"),
            keyring::Error::NoStorageAccess(inner) => format!("no storage access: {inner}"),
            keyring::Error::TooLong(attr, max) => format!("{attr} is longer than {max}"),
            keyring::Error::Invalid(attr, why) => format!("invalid {attr}: {why}"),
            keyring::Error::Ambiguous(_) => "more than one matching credential".to_string(),
            keyring::Error::NoEntry => "no entry".to_string(),
            _ => "unknown keyring error".to_string(),
        };
        StoreError::Credentials(what)
    }

    pub(crate) struct CredentialManager {
        pub(crate) service: String,
    }

    impl CredentialManager {
        fn entry(&self, account: &str) -> Result<keyring::Entry> {
            keyring::Entry::new(&self.service, account).map_err(map_err)
        }
    }

    impl KeyBackend for CredentialManager {
        fn set(&self, account: &str, value: &str) -> Result<()> {
            self.entry(account)?.set_password(value).map_err(map_err)
        }

        fn get(&self, account: &str) -> Result<Option<Zeroizing<String>>> {
            match self.entry(account)?.get_password() {
                Ok(v) => Ok(Some(Zeroizing::new(v))),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(map_err(e)),
            }
        }

        fn delete(&self, account: &str) -> Result<()> {
            match self.entry(account)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(map_err(e)),
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod unsupported {
    //! Placeholder until macOS / Linux keychains are supported (POR-001).

    use super::{KeyBackend, Result, StoreError, Zeroizing};

    pub(crate) struct Unsupported;

    fn err() -> StoreError {
        StoreError::Credentials("no credential store on this platform yet".into())
    }

    impl KeyBackend for Unsupported {
        fn set(&self, _: &str, _: &str) -> Result<()> {
            Err(err())
        }
        fn get(&self, _: &str) -> Result<Option<Zeroizing<String>>> {
            Err(err())
        }
        fn delete(&self, _: &str) -> Result<()> {
            Err(err())
        }
    }
}

/// In-process backend for tests and dry runs. Values are zeroized on drop.
#[derive(Default)]
struct MemoryBackend {
    keys: Mutex<HashMap<String, Zeroizing<String>>>,
}

impl MemoryBackend {
    fn poisoned() -> StoreError {
        StoreError::Credentials("in-memory key store lock poisoned".into())
    }
}

impl KeyBackend for MemoryBackend {
    fn set(&self, account: &str, value: &str) -> Result<()> {
        self.keys
            .lock()
            .map_err(|_| Self::poisoned())?
            .insert(account.to_string(), Zeroizing::new(value.to_string()));
        Ok(())
    }

    fn get(&self, account: &str) -> Result<Option<Zeroizing<String>>> {
        Ok(self
            .keys
            .lock()
            .map_err(|_| Self::poisoned())?
            .get(account)
            .cloned())
    }

    fn delete(&self, account: &str) -> Result<()> {
        self.keys
            .lock()
            .map_err(|_| Self::poisoned())?
            .remove(account);
        Ok(())
    }
}

/// Checks a provider id before it becomes a Credential Manager account name.
fn check_provider_id(provider_id: &str) -> Result<()> {
    if provider_id.trim().is_empty()
        || provider_id.len() > MAX_PROVIDER_ID_LEN
        || provider_id.chars().any(char::is_control)
    {
        return Err(StoreError::InvalidSecret(
            "That provider id isn't valid. Re-add the provider in Settings.".into(),
        ));
    }
    Ok(())
}

/// The real [`SecretsService`].
pub struct KeyringSecretsService {
    backend: Box<dyn KeyBackend>,
}

impl std::fmt::Debug for KeyringSecretsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyringSecretsService")
            .finish_non_exhaustive()
    }
}

impl Default for KeyringSecretsService {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyringSecretsService {
    /// Uses Windows Credential Manager under service [`KEYRING_SERVICE`].
    pub fn new() -> Self {
        Self::with_service(KEYRING_SERVICE)
    }

    /// Uses Credential Manager under another service name, so dev tools and tests never
    /// overwrite the app's keys.
    pub fn with_service(service: &str) -> Self {
        #[cfg(target_os = "windows")]
        let backend: Box<dyn KeyBackend> = Box::new(windows::CredentialManager {
            service: service.to_string(),
        });
        #[cfg(not(target_os = "windows"))]
        let backend: Box<dyn KeyBackend> = {
            let _ = service;
            Box::new(unsupported::Unsupported)
        };
        Self { backend }
    }

    /// Keeps keys in process memory only (tests, dry runs).
    pub fn in_memory() -> Self {
        Self {
            backend: Box::new(MemoryBackend::default()),
        }
    }

    /// Reads a provider's key (SET-002). Not on the [`SecretsService`] contract trait, so
    /// the key never reaches the UI; only Track B services that hold this concrete type
    /// (the LLM provider service) call it, to put the key in a request header. Wiped from
    /// memory when the returned value drops.
    pub fn read_key(&self, provider_id: &str) -> Result<Option<Zeroizing<String>>> {
        check_provider_id(provider_id)?;
        self.backend.get(provider_id)
    }

    fn set_sync(&self, provider_id: &str, value: &str) -> Result<()> {
        check_provider_id(provider_id)?;
        // Pasted keys often carry a trailing newline or spaces.
        let value = value.trim();
        if value.is_empty() {
            return Err(StoreError::InvalidSecret(
                "Paste a key before saving.".into(),
            ));
        }
        if value.len() > MAX_KEY_BYTES {
            return Err(StoreError::InvalidSecret(
                "That key is too long to be a real API key. Check you copied only the key.".into(),
            ));
        }
        self.backend.set(provider_id, value)?;
        tracing::info!(provider = provider_id, "stored API key");
        Ok(())
    }
}

#[async_trait]
impl SecretsService for KeyringSecretsService {
    async fn set(&self, provider_id: &str, value: &str) -> Result<(), UserError> {
        Ok(self.set_sync(provider_id, value)?)
    }

    async fn delete(&self, provider_id: &str) -> Result<(), UserError> {
        check_provider_id(provider_id)?;
        self.backend.delete(provider_id)?;
        tracing::info!(provider = provider_id, "deleted API key");
        Ok(())
    }

    async fn has(&self, provider_id: &str) -> Result<bool, UserError> {
        check_provider_id(provider_id)?;
        Ok(self.backend.get(provider_id)?.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veilr_contract::ErrorCode;

    const FAKE_KEY: &str = "sk-test-000";

    #[tokio::test]
    async fn memory_round_trip_and_trim() {
        let s = KeyringSecretsService::in_memory();
        assert!(!s.has("openai").await.unwrap());
        s.set("openai", &format!("  {FAKE_KEY}\r\n")).await.unwrap();
        assert!(s.has("openai").await.unwrap());
        assert_eq!(
            s.read_key("openai").unwrap().as_deref().map(String::as_str),
            Some(FAKE_KEY)
        );
        s.delete("openai").await.unwrap();
        s.delete("openai").await.unwrap(); // idempotent
        assert!(!s.has("openai").await.unwrap());
    }

    #[tokio::test]
    async fn rejects_empty_key_and_bad_ids_without_echoing_input() {
        let s = KeyringSecretsService::in_memory();
        let e = s.set("openai", "   ").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidKey);
        let e = s.set("bad\nid", FAKE_KEY).await.unwrap_err();
        assert!(!e.message.contains(FAKE_KEY));
        let long = "x".repeat(MAX_KEY_BYTES + 1);
        let e = s.set("openai", &long).await.unwrap_err();
        assert!(!e.message.contains(&long));
    }

    /// Talks to the real Windows Credential Manager under a throwaway service name.
    /// Run with `cargo test -p veilr-store -- --ignored credential_manager`.
    #[cfg(target_os = "windows")]
    #[tokio::test]
    #[ignore = "writes to Windows Credential Manager"]
    async fn credential_manager_round_trip() {
        let service = format!("veilr-test-{}", uuid::Uuid::new_v4());
        let s = KeyringSecretsService::with_service(&service);
        let id = "openai_compat:test";
        s.delete(id).await.unwrap();
        assert!(!s.has(id).await.unwrap());
        s.set(id, FAKE_KEY).await.unwrap();
        assert!(s.has(id).await.unwrap());
        assert_eq!(
            s.read_key(id).unwrap().as_deref().map(String::as_str),
            Some(FAKE_KEY)
        );
        s.delete(id).await.unwrap();
        assert!(!s.has(id).await.unwrap());
    }
}
