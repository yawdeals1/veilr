//! The real [`ProviderService`]: provider configs in settings, keys in Credential
//! Manager, "Test connection" and cached model lists (LLM-011, F-PR-03, F-PR-04).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    CoreEvent, ErrorCode, EventSink, GoUsage, GoUsageEvent, ModelInfo, ProviderConfig,
    ProviderInfo, ProviderKind, ProviderService, ProviderTestResult, SecretsService,
    SettingsSection, SettingsService, Tier, UserAction, UserError,
};
use veilr_store::KeyringSecretsService;

use crate::openai_compat::preset;
use crate::opencode_go::{self, OpencodeGoProvider};
use crate::{
    build_client, provider_for, stream_with_fallback, stream_with_policy, validate_base_url,
    vision, ApiKey, ChatDelta, ChatMessage, ChatRequest, FallbackTarget, HttpOptions, LlmError,
    LlmProvider, StreamPolicy,
};

/// How long a fetched model list is reused (OCG-003).
pub const MODEL_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Shortest gap between usage reads while a session is active (OCG-006).
pub const USAGE_POLL_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Why the OpenCode Go allowance is being read (OCG-006).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsagePoll {
    /// Settings opened: always read.
    SettingsOpened,
    /// A session just ended: always read.
    SessionEnded,
    /// Periodic tick during a session: read only if the last read is at least
    /// [`USAGE_POLL_INTERVAL`] old.
    SessionActive,
}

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
    events: Option<Arc<dyn EventSink>>,
    last_usage: Mutex<Option<Instant>>,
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
            events: None,
            last_usage: Mutex::new(None),
        }
    }

    /// Sends `opencode_go://usage` events (with the 90% warning, OCG-007) to `sink`.
    pub fn with_event_sink(mut self, sink: Arc<dyn EventSink>) -> Self {
        self.events = Some(sink);
        self
    }

    /// The first configured OpenCode Go provider.
    async fn go_config(&self) -> Result<ProviderConfig, UserError> {
        self.settings
            .get()
            .await
            .providers
            .into_iter()
            .find(|p| p.kind == ProviderKind::OpencodeGo)
            .ok_or_else(|| {
                UserError::new(
                    ErrorCode::NotConfigured,
                    "OpenCode Go isn't set up. Add it in Settings first.",
                )
                .with_action(providers_section())
            })
    }

    /// Reads the OpenCode Go allowance and emits it with the warning flag (OCG-006,
    /// OCG-007). Returns `Ok(None)` without a request when `reason` is a session tick and
    /// the last read is newer than [`USAGE_POLL_INTERVAL`], or when no Go provider is
    /// configured and the read wasn't asked for by Settings.
    pub async fn poll_go_usage(&self, reason: UsagePoll) -> Result<Option<GoUsage>, UserError> {
        if reason == UsagePoll::SessionActive {
            let recent = self
                .last_usage
                .lock()
                .ok()
                .and_then(|t| *t)
                .is_some_and(|t| t.elapsed() < USAGE_POLL_INTERVAL);
            if recent {
                return Ok(None);
            }
        }
        let cfg = match self.go_config().await {
            Ok(c) => c,
            Err(_) if reason != UsagePoll::SettingsOpened => return Ok(None),
            Err(e) => return Err(e),
        };
        if let Ok(mut t) = self.last_usage.lock() {
            *t = Some(Instant::now());
        }
        let key = self
            .secrets
            .read_key(&cfg.id)
            .map_err(UserError::from)?
            .map(|k| ApiKey::new(k.as_str()))
            .ok_or_else(|| {
                UserError::new(
                    ErrorCode::NotConfigured,
                    "Add your OpenCode Go API key in Settings.",
                )
                .with_action(providers_section())
            })?;
        let name = display_name(&cfg).to_owned();
        let p = OpencodeGoProvider::new(&cfg, key, self.http.clone())
            .map_err(|e| e.to_user_error(&name))?;
        let usage = p.usage().await.map_err(|e| e.to_user_error(&name))?;
        if let Some(sink) = &self.events {
            sink.emit(CoreEvent::GoUsage(GoUsageEvent {
                warning: opencode_go::usage_warning(&usage),
                usage: usage.clone(),
            }));
        }
        Ok(Some(usage))
    }

    /// The provider to fall back to when `tier` runs on OpenCode Go and Go hits a limit:
    /// the other tier's provider, if "fall back on Go limits" is on, the other tier is
    /// configured and its provider is not also Go (OCG-008).
    pub async fn fallback_for(&self, tier: Tier) -> Option<FallbackTarget> {
        let s = self.settings.get().await;
        if !s.opencode_go.fallback_on_limits {
            return None;
        }
        let (this, other, other_tier) = match tier {
            Tier::Fast => (&s.tiers.fast, &s.tiers.smart, Tier::Smart),
            Tier::Smart => (&s.tiers.smart, &s.tiers.fast, Tier::Fast),
        };
        let kind_of = |id: Option<&str>| {
            s.providers
                .iter()
                .find(|p| Some(p.id.as_str()) == id)
                .map(|p| (p.kind, display_name(p).to_owned()))
        };
        let (this_kind, _) = kind_of(this.provider.as_deref())?;
        if this_kind != ProviderKind::OpencodeGo || !other.is_configured() {
            return None;
        }
        let (other_kind, name) = kind_of(other.provider.as_deref())?;
        if other_kind == ProviderKind::OpencodeGo {
            return None;
        }
        let provider = self.provider(other.provider.as_deref()?).await.ok()?;
        Some(FallbackTarget {
            provider,
            model: other.model.clone(),
            name,
            policy: StreamPolicy::for_tier(&s.timeouts, other_tier),
        })
    }

    /// Streams `req` on `tier`'s provider and model, with the tier's timeouts and the
    /// OpenCode Go limit fallback (OCG-008). `req.model` is replaced by the tier's model.
    /// A fallback shows up as [`ChatDelta::FellBack`] before the fallback's text.
    pub async fn stream_tier(
        &self,
        tier: Tier,
        mut req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ChatDelta, LlmError>>, UserError> {
        let s = self.settings.get().await;
        let tc = match tier {
            Tier::Fast => s.tiers.fast.clone(),
            Tier::Smart => s.tiers.smart.clone(),
        };
        let Some(pid) = tc.provider.clone().filter(|_| tc.is_configured()) else {
            return Err(UserError::new(
                ErrorCode::NotConfigured,
                "Choose a provider and model for this tier in Settings.",
            )
            .with_action(UserAction::OpenSettings {
                section: Some(SettingsSection::Models),
            }));
        };
        let cfg = self.config(&pid).await?;
        let provider = self.provider(&pid).await?;
        req.model = tc.model;
        let policy = StreamPolicy::for_tier(&s.timeouts, tier);
        let fallback = self.fallback_for(tier).await;
        Ok(stream_with_fallback(
            provider,
            display_name(&cfg).to_owned(),
            req,
            policy,
            fallback,
            cancel,
        ))
    }

    /// Marks an OpenCode Go model as vision-capable or not (OCG-009). Tiers using that
    /// model on a Go provider get the same `vision` flag.
    pub async fn set_go_vision(&self, model: &str, vision: bool) -> Result<(), UserError> {
        let mut s = self.settings.get().await;
        let list = &mut s.opencode_go.vision_models;
        list.retain(|m| m != model);
        if vision {
            list.push(model.to_owned());
        }
        let go_ids: Vec<String> = s
            .providers
            .iter()
            .filter(|p| p.kind == ProviderKind::OpencodeGo)
            .map(|p| p.id.clone())
            .collect();
        for t in [&mut s.tiers.fast, &mut s.tiers.smart] {
            if t.model == model && t.provider.as_ref().is_some_and(|p| go_ids.contains(p)) {
                t.vision = vision;
            }
        }
        self.settings.set(s).await?;
        Ok(())
    }

    /// The optional vision check (OCG-009): sends a tiny red test image to `model` and
    /// asks for its colour. Returns whether the model answered correctly. For OpenCode Go
    /// the result is stored as the model's vision flag (see [`Self::set_go_vision`]).
    /// A model that rejects the image counts as "no vision", not as an error; key,
    /// network and similar errors are returned.
    pub async fn vision_check(&self, provider_id: &str, model: &str) -> Result<bool, UserError> {
        let cfg = self.config(provider_id).await?;
        let name = display_name(&cfg).to_owned();
        let p = self.provider(provider_id).await?;
        let policy = self.policy(Tier::Smart).await;
        let mut s = stream_with_policy(
            p,
            vision::check_request(model),
            policy,
            CancellationToken::new(),
        );
        let mut answer = String::new();
        let mut failed = None;
        while let Some(item) = s.next().await {
            match item {
                Ok(ChatDelta::Text(t)) => answer.push_str(&t),
                Ok(ChatDelta::Done) => break,
                Ok(_) => {}
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        let ok = match failed {
            None => vision::answer_is_correct(&answer),
            // The model or gateway rejected the image.
            Some(LlmError::Http {
                status: 400 | 415 | 422,
                ..
            })
            | Some(LlmError::Refused(_)) => false,
            Some(e) => return Err(e.to_user_error(&name)),
        };
        if cfg.kind == ProviderKind::OpencodeGo {
            self.set_go_vision(model, ok).await?;
        }
        Ok(ok)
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
            Some(Ok(_)) => Ok(()),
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
        let cfg = self.config(provider_id).await?;
        let list = self.models_cached(&cfg, refresh).await?;
        if cfg.kind != ProviderKind::OpencodeGo {
            return Ok(list);
        }
        // Go doesn't report vision: apply the user's flags (OCG-009).
        let marked = self.settings.get().await.opencode_go.vision_models;
        Ok(list
            .into_iter()
            .map(|m| ModelInfo {
                vision: marked.contains(&m.id),
                ..m
            })
            .collect())
    }

    async fn go_usage(&self) -> Result<GoUsage, UserError> {
        self.poll_go_usage(UsagePoll::SettingsOpened)
            .await?
            .ok_or_else(|| UserError::internal("OpenCode Go usage couldn't be read. Try again."))
    }
}

impl LlmProviderService {
    /// The model list, from the 24-hour cache unless `refresh` (OCG-003).
    async fn models_cached(
        &self,
        cfg: &ProviderConfig,
        refresh: bool,
    ) -> Result<Vec<ModelInfo>, UserError> {
        let provider_id = cfg.id.as_str();
        if !refresh {
            if let Ok(m) = self.models.lock() {
                if let Some((at, list)) = m.get(provider_id) {
                    if at.elapsed() < MODEL_CACHE_TTL {
                        return Ok(list.clone());
                    }
                }
            }
        }
        let p = self.provider(provider_id).await?;
        // Empty when the provider can't list: the UI falls back to manual entry (F-PR-04).
        let list = p
            .list_models()
            .await
            .map_err(|e| e.to_user_error(display_name(cfg)))?;
        if let Ok(mut m) = self.models.lock() {
            m.insert(provider_id.to_owned(), (Instant::now(), list.clone()));
        }
        Ok(list)
    }
}
