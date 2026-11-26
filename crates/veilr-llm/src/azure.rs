//! Azure AI Foundry (Azure OpenAI) adapter (LLM-001, SRS §5.4).
//!
//! Azure serves the OpenAI Chat Completions wire format, so this module only resolves
//! configuration and reuses [`OpenAiCompatProvider`]: the key goes in the `api-key`
//! header and URLs are deployment-based. Two endpoint styles are accepted:
//!
//! - **Resource endpoint** (`https://<resource>.openai.azure.com` or
//!   `https://<resource>.services.ai.azure.com`): requests go to
//!   `/openai/deployments/{deployment}/chat/completions?api-version=` [`API_VERSION`].
//!   The model id in the tier is the deployment name. Azure has no key-authenticated
//!   deployment list, so model ids are entered by hand (F-PR-04).
//! - **v1 endpoint** (base URL ending in `/openai/v1`): requests go to
//!   `/openai/v1/chat/completions` with the deployment name as `model`, no `api-version`,
//!   and the model list comes from `/openai/v1/models`.
//!
//! Checked against Microsoft Learn (Foundry OpenAI reference and API version lifecycle)
//! in November 2026: `api-key` header for keys; v1 path needs no `api-version`.

use veilr_contract::ProviderConfig;

use crate::openai_compat::{AuthStyle, MaxTokensField, OpenAiCompatConfig, Routing};
use crate::provider::validate_base_url;
use crate::{ApiKey, LlmError, OpenAiCompatProvider, ProviderId};

/// Data-plane `api-version` for deployment URLs (the dated GA inference version).
pub const API_VERSION: &str = "2024-10-21";
/// Header carrying the key.
pub const KEY_HEADER: &str = "api-key";
/// Path suffix that selects the v1 API.
pub const V1_SUFFIX: &str = "/openai/v1";

/// Resolves an Azure [`ProviderConfig`]. `base_url` (the resource endpoint) is required
/// and must be `https` unless the user confirmed otherwise (SEC-007).
pub fn azure_config(cfg: &ProviderConfig, key: ApiKey) -> Result<OpenAiCompatConfig, LlmError> {
    if key.expose().is_empty() {
        return Err(LlmError::Config("no API key is stored".into()));
    }
    let raw = cfg
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LlmError::Config(
                "enter your Azure endpoint, for example https://my-resource.openai.azure.com"
                    .into(),
            )
        })?;
    let mut url = validate_base_url(raw, cfg.allow_insecure_http)?;
    url.set_query(None);
    let path = url.path().trim_end_matches('/').to_owned();
    let routing = if path.ends_with(V1_SUFFIX) {
        Routing::Standard
    } else {
        // Accept an endpoint pasted with a trailing `/openai`.
        let root = path.strip_suffix("/openai").unwrap_or(&path).to_owned();
        url.set_path(&root);
        Routing::AzureDeployment {
            api_version: API_VERSION,
        }
    };
    Ok(OpenAiCompatConfig {
        id: ProviderId::new(cfg.id.clone()),
        name: cfg.name.clone(),
        base_url: url,
        api_key: Some(key),
        max_tokens_field: MaxTokensField::MaxCompletionTokens,
        stream_usage: true,
        extra_headers: Vec::new(),
        auth: AuthStyle::Header(KEY_HEADER),
        routing,
    })
}

/// Builds the Azure adapter.
pub fn azure_provider(
    cfg: &ProviderConfig,
    key: ApiKey,
    http: reqwest::Client,
) -> Result<OpenAiCompatProvider, LlmError> {
    Ok(OpenAiCompatProvider::new(azure_config(cfg, key)?, http))
}

#[cfg(test)]
mod tests {
    use super::*;
    use veilr_contract::ProviderKind;

    fn cfg(base: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            id: "azure".into(),
            kind: ProviderKind::Azure,
            name: "Azure".into(),
            base_url: base.map(str::to_owned),
            requires_key: true,
            allow_insecure_http: false,
        }
    }

    fn key() -> ApiKey {
        ApiKey::new("az-test-000")
    }

    #[test]
    fn resource_endpoint_uses_deployment_routing() {
        for base in [
            "https://res.openai.azure.com",
            "https://res.openai.azure.com/",
            "https://res.openai.azure.com/openai",
        ] {
            let c = azure_config(&cfg(Some(base)), key()).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(
                c.base_url.as_str(),
                "https://res.openai.azure.com/",
                "{base}"
            );
            assert_eq!(
                c.routing,
                Routing::AzureDeployment {
                    api_version: API_VERSION
                }
            );
            assert_eq!(c.auth, AuthStyle::Header("api-key"));
        }
    }

    #[test]
    fn v1_endpoint_uses_standard_routing() {
        let c = azure_config(
            &cfg(Some("https://res.services.ai.azure.com/openai/v1/")),
            key(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.routing, Routing::Standard);
        assert!(c.base_url.as_str().ends_with("/openai/v1/"));
    }

    #[test]
    fn endpoint_and_key_are_required() {
        assert!(matches!(
            azure_config(&cfg(None), key()),
            Err(LlmError::Config(_))
        ));
        assert!(matches!(
            azure_config(&cfg(Some("https://res.openai.azure.com")), ApiKey::new("")),
            Err(LlmError::Config(_))
        ));
        assert!(matches!(
            azure_config(&cfg(Some("http://res.openai.azure.com")), key()),
            Err(LlmError::InsecureUrl(_))
        ));
    }
}
