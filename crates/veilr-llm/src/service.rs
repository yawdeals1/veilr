//! The real [`ProviderService`]: provider configs in settings, keys in Credential
//! Manager, "Test connection" and cached model lists (LLM-011, F-PR-03, F-PR-04).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    ErrorCode, GoUsage, ModelInfo, ProviderConfig, ProviderInfo, ProviderKind, ProviderService,
    ProviderTestResult, SecretsService, SettingsSection, SettingsService, Tier, UserAction,
    UserError,
};
use veilr_store::KeyringSecretsService;

use crate::openai_compat::preset;
use crate::{
    build_client, provider_for, stream_with_policy, validate_base_url, ApiKey, ChatDelta,
    ChatMessage, ChatRequest, HttpOptions, LlmError, LlmProvider, StreamPolicy,
};

/// How long a fetched model list is reused (OCG-003).
pub const MODEL_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Longest provider id accepted (it is also the Credential Manager account name).
const MAX_ID_LEN: usize = 128;

/// Output cap for the "Test connection" chat probe.
const PROBE_MAX_TOKENS: u32 = 16;

fn providers_section() -> UserAction {
    UserAction::OpenSettings {
        section: Some(SettingsSection::Providers),
    }
}

fn unknown_provider(id: &str) -> UserError {
    UserError::new(
        ErrorCode::NotConfigured,
        format!("No provider \"{id}\" is set up. Add it in Settings first."),
    )
    .with_action(providers_section())
}

/// Checks a provider config before it is saved: id, name and base URL (SEC-007).
pub fn validate_provider_config(cfg: &ProviderConfig) -> Result<(), UserError> {
    let bad =
        |m: &str| Err(UserError::new(ErrorCode::NotConfigured, m).with_action(providers_section()));
    let id = cfg.id.trim();
    if id.is_empty() || id.len() > MAX_ID_LEN || id.chars().any(char::is_control) || id != cfg.id {
        return bad("Give the provider a short id without spaces at the start or end.");
    }
    let base = cfg
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let needs_base = match cfg.kind {
        ProviderKind::Azure => true,
        ProviderKind::OpenaiCompat => id.strip_prefix("openai_compat:").and_then(preset).is_none(),
        _ => false,
    };
    match base {
        None if needs_base => bad("Enter the provider's base URL."),
        None => Ok(()),
        Some(url) => validate_base_url(url, cfg.allow_insecure_http)
            .map(|_| ())
            .map_err(|e| e.to_user_error(display_name(cfg))),
    }
}

fn display_name(cfg: &ProviderConfig) -> &str {
    if cfg.name.trim().is_empty() {
        &cfg.id
    } else {
        &cfg.name
    }
}

/// [`ProviderService`] over the settings store and Credential Manager. Also hands out
/// ready-to-use adapters to the Assistant (B4) through [`Self::provider`].
pub struct LlmProviderService {
    settings: Arc<dyn SettingsService>,
    secrets: Arc<KeyringSecretsService>,
    http: reqwest::Client,
    models: Mutex<HashMap<String, (Instant, Vec<ModelInfo>)>>,
}

impl std::fmt::Debug for LlmProviderService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmProviderService").finish_non_exhaustive()
    }
}

impl LlmProviderService {
    /// Builds the service with an HTTP client configured from settings (connect timeout)
    /// and the environment (`HTTPS_PROXY`).
    pub async fn new(
        settings: Arc<dyn SettingsService>,
        secrets: Arc<KeyringSecretsService>,
    ) -> Result<Self, UserError> {
        let timeouts = settings.get().await.timeouts;
        let http = build_client(&HttpOptions::from_env().with_timeouts(&timeouts))
            .map_err(|e| e.to_user_error("the network"))?;
        Ok(Self::with_client(settings, secrets, http))
    }

    /// Builds the service over an existing client (tests).
    pub fn with_client(
        settings: Arc<dyn SettingsService>,
        secrets: Arc<KeyringSecretsService>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            settings,
            secrets,
            http,
            models: Mutex::new(HashMap::new()),
        }
    }

    async fn config(&self, id: &str) -> Result<ProviderConfig, UserError> {
        self.settings
            .get()
            .await
            .providers
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| unknown_provider(id))
    }

    /// The adapter for a configured provider, with its key read from Credential Manager.
    pub async fn provider(&self, id: &str) -> Result<Arc<dyn LlmProvider>, UserError> {
        let cfg = self.config(id).await?;
        let key = self
            .secrets
            .read_key(id)
            .map_err(UserError::from)?
            .map(|k| ApiKey::new(k.as_str()));
        if cfg.requires_key && key.is_none() {
            return Err(UserError::new(
                ErrorCode::NotConfigured,
                format!("Add your {} API key in Settings.", display_name(&cfg)),
            )
            .with_action(providers_section()));
        }
        provider_for(&cfg, key, self.http.clone()).map_err(|e| e.to_user_error(display_name(&cfg)))
    }

    /// Stream policy for a tier from the current timeout settings.
    pub async fn policy(&self, tier: Tier) -> StreamPolicy {
        StreamPolicy::for_tier(&self.settings.get().await.timeouts, tier)
    }

    /// A model id to probe with when the provider can't list models: the Fast tier's
    /// model if it uses this provider, else the Smart tier's.
    async fn probe_model(&self, id: &str) -> Option<String> {
        let s = self.settings.get().await;
        let tiers = s.tiers;
        [tiers.fast, tiers.smart]
            .into_iter()
            .find(|t| t.provider.as_deref() == Some(id) && !t.model.is_empty())
            .map(|t| t.model)
    }

    /// Sends a tiny chat request and waits for the first delta.
    async fn probe_chat(&self, p: Arc<dyn LlmProvider>, model: String) -> Result<(), LlmError> {
        let req = ChatRequest {
            model,
            system: String::new(),
            messages: vec![ChatMessage::user("Reply with OK.")],
            max_output_tokens: PROBE_MAX_TOKENS,
            temperature: None,
            conversation_id: None,
        };
        let policy = self.policy(Tier::Fast).await;
        let mut s = stream_with_policy(p, req, policy, CancellationToken::new());
        match s.next().await {
            Some(Ok(ChatDelta::Text(_) | ChatDelta::Done | ChatDelta::Usage { .. })) => Ok(()),
            Some(Err(e)) => Err(e),
            None => Err(LlmError::Decode("the provider sent an empty answer".into())),
        }
    }
}

#[async_trait]
impl ProviderService for LlmProviderService {
    async fn list(&self) -> Result<Vec<ProviderInfo>, UserError> {
        let mut out = Vec::new();
        for config in self.settings.get().await.providers {
            let has_key = self.secrets.has(&config.id).await?;
            out.push(ProviderInfo { config, has_key });
        }
        Ok(out)
    }

    async fn save(&self, mut config: ProviderConfig) -> Result<ProviderInfo, UserError> {
        validate_provider_config(&config)?;
        // Settings require a stored base URL for OpenAI-compatible providers; a preset
        // saved without one gets the preset's URL, so the endpoint is visible in Settings.
        if config.kind == ProviderKind::OpenaiCompat
            && config
                .base_url
                .as_deref()
                .is_none_or(|u| u.trim().is_empty())
        {
            config.base_url = config
                .id
                .strip_prefix("openai_compat:")
                .and_then(preset)
                .map(|p| p.base_url.to_owned());
        }
        let mut s = self.settings.get().await;
        match s.providers.iter_mut().find(|p| p.id == config.id) {
            Some(existing) => *existing = config.clone(),
            None => s.providers.push(config.clone()),
        }
        self.settings.set(s).await?;
        if let Ok(mut m) = self.models.lock() {
            m.remove(&config.id);
        }
        let has_key = self.secrets.has(&config.id).await?;
        Ok(ProviderInfo { config, has_key })
    }

    async fn test(&self, provider_id: &str) -> Result<ProviderTestResult, UserError> {
        let fail = |error: UserError, latency_ms: Option<u64>| ProviderTestResult {
            ok: false,
            latency_ms,
            error: Some(error),
        };
        let cfg = match self.config(provider_id).await {
            Ok(c) => c,
            Err(e) => return Ok(fail(e, None)),
        };
        let name = display_name(&cfg).to_owned();
        let p = match self.provider(provider_id).await {
            Ok(p) => p,
            Err(e) => return Ok(fail(e, None)),
        };
        let start = Instant::now();
        let result = if p.lists_models() {
            let limit = self.policy(Tier::Fast).await.first_token;
            match tokio::time::timeout(limit, p.test()).await {
                Ok(r) => r,
                Err(_) => Err(LlmError::Timeout(format!(
                    "no answer within {} s",
                    limit.as_secs()
                ))),
            }
        } else {
            match self.probe_model(provider_id).await {
                Some(model) => self.probe_chat(p, model).await,
                None => {
                    return Ok(fail(
                        UserError::new(
                            ErrorCode::NotConfigured,
                            format!(
                                "{name} can't list its models. Enter a model (for Azure, the \
                                 deployment name) for a tier in Models, then test again."
                            ),
                        )
                        .with_action(UserAction::OpenSettings {
                            section: Some(SettingsSection::Models),
                        }),
                        None,
                    ))
                }
            }
        };
        let latency_ms = Some(u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX));
        Ok(match result {
            Ok(()) => ProviderTestResult {
                ok: true,
                latency_ms,
                error: None,
            },
            Err(e) => fail(e.to_user_error(&name), latency_ms),
        })
    }

    async fn models(&self, provider_id: &str, refresh: bool) -> Result<Vec<ModelInfo>, UserError> {
        if !refresh {
            if let Ok(m) = self.models.lock() {
                if let Some((at, list)) = m.get(provider_id) {
                    if at.elapsed() < MODEL_CACHE_TTL {
                        return Ok(list.clone());
                    }
                }
            }
        }
        let cfg = self.config(provider_id).await?;
        let p = self.provider(provider_id).await?;
        // Empty when the provider can't list: the UI falls back to manual entry (F-PR-04).
        let list = p
            .list_models()
            .await
            .map_err(|e| e.to_user_error(display_name(&cfg)))?;
        if let Ok(mut m) = self.models.lock() {
            m.insert(provider_id.to_owned(), (Instant::now(), list.clone()));
        }
        Ok(list)
    }

    async fn go_usage(&self) -> Result<GoUsage, UserError> {
        // OpenCode Go is milestone B3 (OCG-006).
        Err(UserError::new(
            ErrorCode::NotConfigured,
            "OpenCode Go usage isn't available in this build yet.",
        ))
    }
}
