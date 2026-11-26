//! B1-04: keys stay out of the database and logs (SET-002, CON-07).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use veilr_contract::mock::NullEventSink;
use veilr_contract::{ProviderConfig, ProviderKind, SecretsService, SettingsService};
use veilr_store::{KeyringSecretsService, SqliteSettingsService, Store};

fn store(dir: &std::path::Path) -> Store {
    Store::open(dir, Arc::new(NullEventSink)).unwrap()
}
/// A `MakeWriter` that keeps everything logged.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// SET-002 / CON-07: a key set through the service never reaches the database or logs.
#[test]
fn key_never_appears_in_db_or_logs() {
    const KEY: &str = "sk-test-000-never-in-the-db";
    let logs = Captured::default();
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();

    let dir = tempfile::tempdir().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let st = store(dir.path());
        let settings = SqliteSettingsService::load_blocking(st.writer().clone()).unwrap();
        let secrets = KeyringSecretsService::in_memory();
        rt.block_on(async {
            let mut s = settings.get().await;
            s.providers.push(ProviderConfig {
                id: "openai".into(),
                kind: ProviderKind::OpenAi,
                name: "OpenAI".into(),
                base_url: None,
                requires_key: true,
                allow_insecure_http: false,
            });
            settings.set(s).await.unwrap();
            secrets.set("openai", KEY).await.unwrap();
            assert!(secrets.has("openai").await.unwrap());
            // A failed set must not echo the key either.
            let _ = secrets.set("", KEY).await;
        });
        st.writer().shutdown(Duration::from_secs(5)).unwrap();
    });

    let logged = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        logged.contains("stored API key"),
        "expected an info line: {logged}"
    );
    assert!(!logged.contains(KEY), "key leaked into logs");

    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        let found = bytes.windows(KEY.len()).any(|w| w == KEY.as_bytes());
        assert!(!found, "key found in {}", path.display());
    }
}
