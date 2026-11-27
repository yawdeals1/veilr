//! Shared HTTP client: rustls with the OS certificate store, Veilr user agent and
//! `HTTPS_PROXY` support (SRS §5.4).
//!
//! TLS: `reqwest`'s rustls backend verifies certificates with `rustls-platform-verifier`,
//! which on Windows asks the OS certificate store (CryptoAPI). That is what SRS §5.4 asks
//! `rustls-native-certs` for: corporate proxies with a custom root CA installed in Windows
//! just work. The crypto provider is `ring`, so no cmake/nasm is needed to build.

use std::time::Duration;

use crate::LlmError;

/// User agent sent on every request (OCG-004 requires a Veilr one for OpenCode Go; we use
/// it everywhere so no request carries a generic library agent).
pub const USER_AGENT: &str = concat!(
    "Veilr/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/yawdeals1/veilr)"
);

/// Connect timeout (LLM-007).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Options for [`build_client`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpOptions {
    /// Explicit proxy URL for all requests. `None` = read the environment (see
    /// [`proxy_from_env`]).
    pub proxy: Option<String>,
    /// Hosts that bypass the proxy, comma separated (`NO_PROXY` syntax).
    pub no_proxy: Option<String>,
    /// Connect timeout; `None` = [`CONNECT_TIMEOUT`] (LLM-007).
    pub connect_timeout: Option<Duration>,
}

impl HttpOptions {
    /// Options taken from `HTTPS_PROXY` / `https_proxy` / `ALL_PROXY` and `NO_PROXY`.
    pub fn from_env() -> Self {
        proxy_from_env(|k| std::env::var(k).ok())
    }

    /// Takes the connect timeout from the user's settings (LLM-007).
    pub fn with_timeouts(mut self, t: &veilr_contract::TimeoutSettings) -> Self {
        self.connect_timeout = Some(Duration::from_secs(u64::from(t.connect_sec.max(1))));
        self
    }
}

/// Reads proxy settings through `get`, so tests don't touch the process environment.
/// `HTTPS_PROXY` wins over `ALL_PROXY`; both upper- and lower-case names are honoured.
pub fn proxy_from_env(get: impl Fn(&str) -> Option<String>) -> HttpOptions {
    let first = |names: &[&str]| {
        names
            .iter()
            .filter_map(|n| get(n))
            .map(|v| v.trim().to_owned())
            .find(|v| !v.is_empty())
    };
    HttpOptions {
        proxy: first(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]),
        no_proxy: first(&["NO_PROXY", "no_proxy"]),
        connect_timeout: None,
    }
}

/// Installs the process-wide rustls crypto provider once. Safe to call repeatedly; if
/// another crate already installed one, that one is kept.
fn ensure_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Err means someone else won the race and installed a provider: fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

/// Builds the HTTP client every adapter uses.
///
/// There is deliberately no overall request timeout: streams can run for minutes. First-
/// token and idle timeouts are enforced on the stream (LLM-007, B2-07).
pub fn build_client(opts: &HttpOptions) -> Result<reqwest::Client, LlmError> {
    ensure_crypto_provider();
    let mut b = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(opts.connect_timeout.unwrap_or(CONNECT_TIMEOUT))
        .tls_backend_rustls();
    if let Some(proxy) = &opts.proxy {
        let p = reqwest::Proxy::all(proxy)
            .map_err(|_| LlmError::Config("the HTTPS_PROXY value is not a valid URL".into()))?
            .no_proxy(
                opts.no_proxy
                    .as_deref()
                    .and_then(reqwest::NoProxy::from_string),
            );
        b = b.proxy(p);
    }
    b.build().map_err(|e| LlmError::from_reqwest(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn env_proxy_precedence() {
        let env: HashMap<&str, &str> = [
            ("ALL_PROXY", "http://all:1"),
            ("https_proxy", "http://lower:2"),
            ("NO_PROXY", "localhost,127.0.0.1"),
        ]
        .into();
        let o = proxy_from_env(|k| env.get(k).map(|s| s.to_string()));
        assert_eq!(o.proxy.as_deref(), Some("http://lower:2"));
        assert_eq!(o.no_proxy.as_deref(), Some("localhost,127.0.0.1"));

        let none = proxy_from_env(|_| None);
        assert_eq!(none, HttpOptions::default());
        let t = veilr_contract::TimeoutSettings {
            connect_sec: 4,
            ..Default::default()
        };
        assert_eq!(
            HttpOptions::default().with_timeouts(&t).connect_timeout,
            Some(Duration::from_secs(4))
        );
    }

    #[test]
    fn user_agent_is_veilr() {
        assert!(USER_AGENT.starts_with("Veilr/"));
    }

    #[test]
    fn invalid_proxy_is_a_config_error() {
        let r = build_client(&HttpOptions {
            proxy: Some("::not a url::".into()),
            ..HttpOptions::default()
        });
        assert!(matches!(r, Err(LlmError::Config(_))));
    }
}
