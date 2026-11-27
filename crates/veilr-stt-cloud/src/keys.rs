//! Where cloud engines get their API keys.
//!
//! Keys are read at the moment a request or connection needs one, so a key the user
//! fixes in Settings is picked up by the next retry. Keys are held in [`Zeroizing`]
//! strings and never logged (CON-07, SET-002).

use std::collections::HashMap;
use std::sync::Arc;

use veilr_store::KeyringSecretsService;
use zeroize::Zeroizing;

use crate::SttError;

/// Credential Manager account for the Deepgram key.
pub const DEEPGRAM_KEY_ID: &str = "deepgram";
/// Credential Manager account for the OpenAI key (shared with the OpenAI LLM provider).
pub const OPENAI_KEY_ID: &str = "openai";
/// Credential Manager account for the Groq key (shared with the Groq LLM provider).
pub const GROQ_KEY_ID: &str = "openai_compat:groq";
/// Credential Manager account for the Gemini key (shared with the Gemini LLM provider).
pub const GEMINI_KEY_ID: &str = "gemini";

/// Reads API keys by Credential Manager account name.
pub trait KeySource: Send + Sync {
    /// The key stored under `account`, if any. May block briefly (Credential Manager).
    fn key(&self, account: &str) -> Result<Option<Zeroizing<String>>, SttError>;
}

impl KeySource for KeyringSecretsService {
    fn key(&self, account: &str) -> Result<Option<Zeroizing<String>>, SttError> {
        self.read_key(account).map_err(|_| {
            SttError::Config("couldn't read the key from Windows Credential Manager".into())
        })
    }
}

/// Keys held in memory (tests, dry runs).
#[derive(Default)]
pub struct MemoryKeys(HashMap<String, Zeroizing<String>>);

impl MemoryKeys {
    /// An empty key set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a key for `account`.
    pub fn with(mut self, account: &str, key: &str) -> Self {
        self.0
            .insert(account.to_owned(), Zeroizing::new(key.to_owned()));
        self
    }
}

impl KeySource for MemoryKeys {
    fn key(&self, account: &str) -> Result<Option<Zeroizing<String>>, SttError> {
        Ok(self.0.get(account).cloned())
    }
}

/// Reads `account` off the async runtime, failing with [`SttError::NoKey`] when unset.
pub(crate) async fn require_key(
    keys: &Arc<dyn KeySource>,
    account: &'static str,
) -> Result<Zeroizing<String>, SttError> {
    let keys = Arc::clone(keys);
    let got = tokio::task::spawn_blocking(move || keys.key(account))
        .await
        .map_err(|_| SttError::Config("the key lookup task failed".into()))??;
    match got {
        Some(k) if !k.trim().is_empty() => Ok(k),
        _ => Err(SttError::NoKey),
    }
}
