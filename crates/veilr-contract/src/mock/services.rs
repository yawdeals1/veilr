//! Settings, secrets, provider and personal-context mocks.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use async_trait::async_trait;
use tokio::sync::watch;

use crate::{
    DocId, ErrorCode, GoUsage, ModelInfo, PersonalDoc, PersonalDocKind, PersonalService,
    ProviderConfig, ProviderInfo, ProviderKind, ProviderService, ProviderTestResult,
    SecretsService, Settings, SettingsService, UsageWindow, UserError,
};

use super::now_rfc3339;

fn poisoned() -> UserError {
    UserError::new(ErrorCode::Storage, "Mock storage is unavailable.")
}

// ---------------------------------------------------------------------------------------------

/// In-memory [`SettingsService`] backed by a `watch` channel.
#[derive(Debug)]
pub struct MockSettingsService {
    tx: watch::Sender<Settings>,
}

impl Default for MockSettingsService {
    fn default() -> Self {
        Self::new(Settings::default())
    }
}

impl MockSettingsService {
    /// Start from `initial`.
    pub fn new(initial: Settings) -> Self {
        Self {
            tx: watch::Sender::new(initial),
        }
    }
}

#[async_trait]
impl SettingsService for MockSettingsService {
    async fn get(&self) -> Settings {
        self.tx.borrow().clone()
    }

    async fn set(&self, s: Settings) -> Result<Settings, UserError> {
        if !(0.4..=1.0).contains(&s.overlay.opacity) {
            return Err(UserError::new(
                ErrorCode::Internal,
                "Opacity must be between 40% and 100%.",
            ));
        }
        self.tx.send_replace(s.clone());
        Ok(s)
    }

    fn subscribe(&self) -> watch::Receiver<Settings> {
        self.tx.subscribe()
    }
}

// ---------------------------------------------------------------------------------------------

/// [`SecretsService`] that remembers only *which* providers have a key. The value is
/// dropped immediately, so the mock can never leak it.
#[derive(Debug, Default)]
pub struct MockSecretsService {
    present: Mutex<HashSet<String>>,
}

#[async_trait]
impl SecretsService for MockSecretsService {
    async fn set(&self, provider_id: &str, value: &str) -> Result<(), UserError> {
        if value.trim().is_empty() {
            return Err(UserError::new(
                ErrorCode::InvalidKey,
                "Paste a key before saving.",
            ));
        }
        self.present
            .lock()
            .map_err(|_| poisoned())?
            .insert(provider_id.to_string());
        Ok(())
    }

    async fn delete(&self, provider_id: &str) -> Result<(), UserError> {
        self.present
            .lock()
            .map_err(|_| poisoned())?
            .remove(provider_id);
        Ok(())
    }

    async fn has(&self, provider_id: &str) -> Result<bool, UserError> {
        Ok(self
            .present
            .lock()
            .map_err(|_| poisoned())?
            .contains(provider_id))
    }
}

// ---------------------------------------------------------------------------------------------

/// In-memory [`ProviderService`] with a canned model list and Go usage.
#[derive(Debug)]
pub struct MockProviderService {
    providers: Mutex<Vec<ProviderInfo>>,
}

impl Default for MockProviderService {
    fn default() -> Self {
        Self {
            providers: Mutex::new(vec![ProviderInfo {
                config: ProviderConfig {
                    id: "opencode_go".into(),
                    kind: ProviderKind::OpencodeGo,
                    name: "OpenCode Go".into(),
                    base_url: None,
                    requires_key: true,
                    allow_insecure_http: false,
                },
                has_key: false,
            }]),
        }
    }
}

#[async_trait]
impl ProviderService for MockProviderService {
    async fn list(&self) -> Result<Vec<ProviderInfo>, UserError> {
        Ok(self.providers.lock().map_err(|_| poisoned())?.clone())
    }

    async fn save(&self, config: ProviderConfig) -> Result<ProviderInfo, UserError> {
        let mut p = self.providers.lock().map_err(|_| poisoned())?;
        let info = ProviderInfo {
            has_key: p.iter().any(|i| i.config.id == config.id && i.has_key),
            config,
        };
        p.retain(|i| i.config.id != info.config.id);
        p.push(info.clone());
        Ok(info)
    }

    async fn test(&self, provider_id: &str) -> Result<ProviderTestResult, UserError> {
        let known = self
            .providers
            .lock()
            .map_err(|_| poisoned())?
            .iter()
            .any(|i| i.config.id == provider_id);
        Ok(if known {
            ProviderTestResult {
                ok: true,
                latency_ms: Some(180),
                error: None,
            }
        } else {
            ProviderTestResult {
                ok: false,
                latency_ms: None,
                error: Some(UserError::new(
                    ErrorCode::NotConfigured,
                    "That provider isn't set up yet. Add it in Settings first.",
                )),
            }
        })
    }

    async fn models(
        &self,
        _provider_id: &str,
        _refresh: bool,
    ) -> Result<Vec<ModelInfo>, UserError> {
        Ok(vec![
            ModelInfo {
                id: "mock-fast".into(),
                name: Some("Mock Fast".into()),
                vision: false,
                context_tokens: Some(32_000),
                free: false,
            },
            ModelInfo {
                id: "mock-smart".into(),
                name: Some("Mock Smart".into()),
                vision: true,
                context_tokens: Some(200_000),
                free: false,
            },
        ])
    }

    async fn go_usage(&self) -> Result<GoUsage, UserError> {
        let w = |used, limit| UsageWindow {
            used,
            limit,
            resets_at: None,
        };
        Ok(GoUsage {
            five_hour: w(12.0, 100.0),
            weekly: w(40.0, 500.0),
            monthly: w(120.0, 2000.0),
        })
    }
}

// ---------------------------------------------------------------------------------------------

/// In-memory [`PersonalService`]. `upload` records the file name only.
#[derive(Debug, Default)]
pub struct MockPersonalService {
    docs: Mutex<Vec<PersonalDoc>>,
}

#[async_trait]
impl PersonalService for MockPersonalService {
    async fn set_profile(&self, text: String) -> Result<Vec<PersonalDoc>, UserError> {
        if text.chars().count() > 4000 {
            return Err(UserError::new(
                ErrorCode::Internal,
                "Keep \"About me\" under 4,000 characters.",
            ));
        }
        let mut d = self.docs.lock().map_err(|_| poisoned())?;
        d.retain(|doc| doc.kind != PersonalDocKind::Profile);
        d.push(PersonalDoc {
            id: DocId::new(),
            kind: PersonalDocKind::Profile,
            name: "About me".into(),
            char_count: text.chars().count() as u32,
            created_at: now_rfc3339(),
        });
        Ok(d.clone())
    }

    async fn upload(
        &self,
        path: PathBuf,
        kind: PersonalDocKind,
    ) -> Result<Vec<PersonalDoc>, UserError> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        let mut d = self.docs.lock().map_err(|_| poisoned())?;
        if kind == PersonalDocKind::Resume {
            d.retain(|doc| doc.kind != PersonalDocKind::Resume);
        }
        d.push(PersonalDoc {
            id: DocId::new(),
            kind,
            name,
            char_count: 2400,
            created_at: now_rfc3339(),
        });
        Ok(d.clone())
    }

    async fn list(&self) -> Result<Vec<PersonalDoc>, UserError> {
        Ok(self.docs.lock().map_err(|_| poisoned())?.clone())
    }

    async fn delete(&self, id: DocId) -> Result<Vec<PersonalDoc>, UserError> {
        let mut d = self.docs.lock().map_err(|_| poisoned())?;
        d.retain(|doc| doc.id != id);
        Ok(d.clone())
    }
}
