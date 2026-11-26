//! Shared service handles. At the join (J-01) the mocks here are swapped for Track B's
//! real services; that swap is the whole join.

use std::sync::Arc;

use veilr_contract::mock::{
    MockAssistant, MockPersonalService, MockProviderService, MockScreenSource, MockSecretsService,
    MockSessionService, MockSettingsService,
};
use veilr_contract::{
    Assistant, PersonalService, ProviderService, ScreenSource, SecretsService, SessionService,
    SettingsService,
};

/// Every service the shell talks to, behind contract traits.
#[derive(Clone)]
pub struct AppState {
    /// AI requests.
    pub assistant: Arc<dyn Assistant>,
    /// Sessions, library, recovery.
    pub sessions: Arc<dyn SessionService>,
    /// Settings.
    pub settings: Arc<dyn SettingsService>,
    /// API keys.
    pub secrets: Arc<dyn SecretsService>,
    /// Providers and models.
    pub providers: Arc<dyn ProviderService>,
    /// Personal context.
    pub personal: Arc<dyn PersonalService>,
    /// Screenshots (Track A's real implementation arrives in A4-06).
    pub screen: Arc<dyn ScreenSource>,
}

impl AppState {
    /// All services mocked.
    pub fn mock() -> Self {
        Self {
            assistant: Arc::new(MockAssistant::default()),
            sessions: Arc::new(MockSessionService::new()),
            settings: Arc::new(MockSettingsService::default()),
            secrets: Arc::new(MockSecretsService::default()),
            providers: Arc::new(MockProviderService::default()),
            personal: Arc::new(MockPersonalService::default()),
            screen: Arc::new(MockScreenSource),
        }
    }
}
