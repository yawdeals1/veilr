//! B1-03: SettingsService over SQLite (SET-001).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use rusqlite::params;
use veilr_contract::mock::NullEventSink;
use veilr_contract::{
    OverlayLayout, ProviderConfig, ProviderKind, Settings, SettingsService, SttEngineId,
    SETTINGS_SCHEMA_VERSION,
};
use veilr_store::{SqliteSettingsService, Store};
fn store(dir: &std::path::Path) -> Store {
    Store::open(dir, Arc::new(NullEventSink)).unwrap()
}

fn raw_settings_row(store: &Store) -> Option<(u32, String)> {
    store
        .reader()
        .unwrap()
        .query_row(
            "SELECT schema_version, json FROM settings WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
}

#[tokio::test]
async fn first_load_stores_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let st = store(dir.path());
    let svc = SqliteSettingsService::load(st.writer().clone())
        .await
        .unwrap();
    assert_eq!(svc.get().await, Settings::default());
    let (v, json) = raw_settings_row(&st).unwrap();
    assert_eq!(v, SETTINGS_SCHEMA_VERSION);
    assert_eq!(
        serde_json::from_str::<Settings>(&json).unwrap(),
        Settings::default()
    );
}

#[tokio::test]
async fn round_trip_survives_restart_and_notifies_subscribers() {
    let dir = tempfile::tempdir().unwrap();
    let mut changed = Settings::default();
    changed.overlay.opacity = 0.6;
    changed.overlay.layout = OverlayLayout::Compact;
    changed.stt.engine = SttEngineId::Deepgram;
    changed.providers.push(ProviderConfig {
        id: "openai_compat:ollama".into(),
        kind: ProviderKind::OpenaiCompat,
        name: "Ollama".into(),
        base_url: Some("http://127.0.0.1:11434/v1".into()),
        requires_key: false,
        allow_insecure_http: false,
    });
    changed.tiers.fast.provider = Some("openai_compat:ollama".into());
    changed.tiers.fast.model = "llama3".into();

    {
        let st = store(dir.path());
        let svc = SqliteSettingsService::load(st.writer().clone())
            .await
            .unwrap();
        let mut rx = svc.subscribe();
        let stored = svc.set(changed.clone()).await.unwrap();
        assert_eq!(stored, changed);
        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow(), changed);
        st.writer().shutdown(Duration::from_secs(5)).unwrap();
    }

    let st = store(dir.path());
    let svc = SqliteSettingsService::load(st.writer().clone())
        .await
        .unwrap();
    assert_eq!(svc.get().await, changed);
}

#[tokio::test]
async fn invalid_settings_are_rejected_and_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    let st = store(dir.path());
    let svc = SqliteSettingsService::load(st.writer().clone())
        .await
        .unwrap();
    let mut bad = Settings::default();
    bad.overlay.font_size_px = 40;
    let err = svc.set(bad).await.unwrap_err();
    assert!(err.message.contains("Font size"), "{}", err.message);
    assert_eq!(svc.get().await, Settings::default());
    let (_, json) = raw_settings_row(&st).unwrap();
    assert_eq!(
        serde_json::from_str::<Settings>(&json).unwrap(),
        Settings::default()
    );
}

fn put_raw(st: &Store, version: u32, json: &str) {
    let json = json.to_string();
    st.writer()
        .call_blocking(move |conn| {
            conn.execute(
                "INSERT INTO settings (id, schema_version, json, updated_at) VALUES (1, ?1, ?2, 'x') \
                 ON CONFLICT(id) DO UPDATE SET schema_version = excluded.schema_version, json = excluded.json",
                params![version, json],
            )?;
            Ok(())
        })
        .unwrap();
}

#[test]
fn missing_fields_get_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let st = store(dir.path());
    put_raw(
        &st,
        1,
        r#"{ "schemaVersion": 1, "overlay": { "opacity": 0.5 }, "launchAtStartup": true }"#,
    );
    let svc = SqliteSettingsService::load_blocking(st.writer().clone()).unwrap();
    let s = svc.subscribe().borrow().clone();
    assert_eq!(s.overlay.opacity, 0.5);
    assert!(s.launch_at_startup);
    let d = Settings::default();
    assert_eq!(s.overlay.font_size_px, d.overlay.font_size_px);
    assert_eq!(s.hotkeys, d.hotkeys);
    assert_eq!(s.stt, d.stt);
    assert_eq!(s.tiers, d.tiers);
}

#[test]
fn unreadable_settings_fall_back_to_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let st = store(dir.path());
    put_raw(&st, 1, "{ not json");
    let svc = SqliteSettingsService::load_blocking(st.writer().clone()).unwrap();
    assert_eq!(*svc.subscribe().borrow(), Settings::default());
    // The broken row is left for the next save rather than silently overwritten.
    assert_eq!(raw_settings_row(&st).unwrap().1, "{ not json");
}

#[test]
fn v0_fixture_migrates_to_v1_and_is_written_back() {
    let dir = tempfile::tempdir().unwrap();
    let st = store(dir.path());
    let fixture = include_str!("fixtures/settings_v0.json");
    put_raw(&st, 0, fixture);

    let svc = SqliteSettingsService::load_blocking(st.writer().clone()).unwrap();
    let s = svc.subscribe().borrow().clone();
    assert_eq!(s.schema_version, 1);
    assert_eq!(s.tiers.fast.provider.as_deref(), Some("groq"));
    assert_eq!(s.tiers.fast.model, "llama-3.1-8b-instant");
    assert_eq!(s.tiers.smart.provider.as_deref(), Some("opencode_go"));
    assert_eq!(s.tiers.smart.model, "go-smart-model");
    // Untouched tier options keep their defaults.
    assert_eq!(s.tiers.smart.max_output_tokens, 2000);
    assert_eq!(s.stt.engine, SttEngineId::Deepgram);
    assert!((s.overlay.opacity - 0.85).abs() < 1e-6);
    assert_eq!(s.overlay.layout, OverlayLayout::Compact);
    assert_eq!(s.providers.len(), 1);
    assert!(s.providers[0].requires_key, "serde default for requiresKey");
    assert!(s.onboarding_complete);

    let (v, json) = raw_settings_row(&st).unwrap();
    assert_eq!(v, 1);
    let doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(doc["schemaVersion"], 1);
    assert!(doc.get("fastProvider").is_none());
}
