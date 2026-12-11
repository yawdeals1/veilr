//! [`SettingsService`] over the `settings` table (SET-001).
//!
//! Settings live as one JSON document (SRS §6.3) in the single-row `settings` table,
//! with its schema version in both the `schema_version` column and the document's
//! `schemaVersion` field.
//!
//! On load:
//! 1. The JSON is upgraded step by step to [`SETTINGS_SCHEMA_VERSION`] (see
//!    [`migrate_document`]); an upgraded document is written back.
//! 2. It is merged onto the default document ([`with_defaults`]), so every missing
//!    field, at any depth, gets its shipped default.
//! 3. Out-of-range numbers (from a hand-edited file, say) are clamped into range.
//!
//! A document that can't be parsed at all is logged (without its contents) and
//! replaced with defaults in memory; the stored row is left alone until the next save.
//!
//! On [`SettingsService::set`] the document is validated strictly and rejected with a
//! plain-English message instead of being clamped.
//!
//! # Schema history
//!
//! - **v0** (pre-release builds): no `schemaVersion`; tiers stored flat as
//!   `fastProvider` / `fastModel` / `smartProvider` / `smartModel`; the STT engine as a
//!   top-level `sttEngine`; overlay opacity as a whole percentage (`92`).
//! - **v1**: the SRS §6.3 shape.

use std::collections::HashSet;

use async_trait::async_trait;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};
use tokio::sync::{watch, Mutex};
use veilr_contract::{ProviderKind, Settings, SettingsService, UserError, SETTINGS_SCHEMA_VERSION};

use crate::clock::now_rfc3339;
use crate::error::{Result, StoreError};
use crate::writer::DbWriter;

/// Upgrades a settings document to [`SETTINGS_SCHEMA_VERSION`] in place. Returns the
/// version it started at. Documents from a newer build are left as they are (unknown
/// fields are ignored when deserialising).
pub fn migrate_document(doc: &mut Value) -> u32 {
    let from = doc
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let Some(obj) = doc.as_object_mut() else {
        return from;
    };
    if from < 1 {
        v0_to_v1(obj);
    }
    if from < SETTINGS_SCHEMA_VERSION {
        obj.insert("schemaVersion".into(), Value::from(SETTINGS_SCHEMA_VERSION));
    }
    from
}

fn v0_to_v1(obj: &mut Map<String, Value>) {
    for tier in ["fast", "smart"] {
        let provider = obj.remove(&format!("{tier}Provider"));
        let model = obj.remove(&format!("{tier}Model"));
        if provider.is_none() && model.is_none() {
            continue;
        }
        let tiers = obj
            .entry("tiers")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(tiers) = tiers.as_object_mut() {
            let t = tiers
                .entry(tier)
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(t) = t.as_object_mut() {
                if let Some(p) = provider {
                    t.insert("provider".into(), p);
                }
                if let Some(m) = model {
                    t.insert("model".into(), m);
                }
            }
        }
    }
    if let Some(engine) = obj.remove("sttEngine") {
        let stt = obj
            .entry("stt")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(stt) = stt.as_object_mut() {
            stt.insert("engine".into(), engine);
        }
    }
    if let Some(overlay) = obj.get_mut("overlay").and_then(Value::as_object_mut) {
        if let Some(pct) = overlay.get("opacity").and_then(Value::as_f64) {
            if pct > 1.0 {
                overlay.insert("opacity".into(), Value::from(pct / 100.0));
            }
        }
    }
}

/// Deep-merges `doc` onto `base`: objects merge key by key, anything else in `doc`
/// (including arrays) replaces the value in `base`.
fn merge_into(base: &mut Value, doc: Value) {
    match (base, doc) {
        (Value::Object(b), Value::Object(d)) => {
            for (k, v) in d {
                match b.get_mut(&k) {
                    Some(slot) => merge_into(slot, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (slot, v) => *slot = v,
    }
}

/// Fills every missing field of a (migrated) document from [`Settings::default`].
///
/// `#[serde(default)]` alone isn't enough: a partial `tiers.smart` object would get
/// `TierConfig::default()` (1000 output tokens) rather than the Smart tier's shipped
/// default (2000), because serde takes defaults from the innermost struct.
pub fn with_defaults(doc: Value) -> Value {
    let mut base = serde_json::to_value(Settings::default()).unwrap_or(Value::Null);
    if base.is_object() && doc.is_object() {
        merge_into(&mut base, doc);
        base
    } else {
        doc
    }
}

/// Clamps numeric fields into their allowed ranges (used on load only).
pub fn clamp_ranges(s: &mut Settings) {
    s.overlay.opacity = if s.overlay.opacity.is_finite() {
        s.overlay.opacity.clamp(0.4, 1.0)
    } else {
        0.92
    };
    s.overlay.font_size_px = s.overlay.font_size_px.clamp(12, 20);
    s.stt.vad_silence_ms = s.stt.vad_silence_ms.clamp(300, 2000);
    for t in [&mut s.tiers.fast, &mut s.tiers.smart] {
        t.temperature = if t.temperature.is_finite() {
            t.temperature.clamp(0.0, 2.0)
        } else {
            0.4
        };
        t.max_output_tokens = t.max_output_tokens.max(1);
    }
}

fn invalid(msg: impl Into<String>) -> StoreError {
    StoreError::InvalidSettings(msg.into())
}

/// Word corrections: within the size limits, and every entry has a correct spelling.
fn validate_corrections(list: &[veilr_contract::WordCorrection]) -> Result<()> {
    use veilr_contract::{MAX_CORRECTIONS, MAX_CORRECTION_CHARS, MAX_HEARD_AS};
    if list.len() > MAX_CORRECTIONS {
        return Err(invalid(format!(
            "You can keep up to {MAX_CORRECTIONS} word corrections. Remove some first."
        )));
    }
    for c in list {
        let correct = c.correct.trim();
        if correct.is_empty() {
            return Err(invalid(
                "Each word correction needs the correct spelling. Fill it in or remove the row.",
            ));
        }
        let too_long = |t: &str| t.trim().chars().count() > MAX_CORRECTION_CHARS;
        if too_long(correct) || c.heard_as.iter().any(|h| too_long(h)) {
            return Err(invalid(format!(
                "Word corrections can be up to {MAX_CORRECTION_CHARS} characters. Shorten \
                 \"{}\".",
                correct.chars().take(40).collect::<String>()
            )));
        }
        if c.heard_as.len() > MAX_HEARD_AS {
            return Err(invalid(format!(
                "\"{correct}\" has more than {MAX_HEARD_AS} misspellings. Remove some first."
            )));
        }
    }
    Ok(())
}

/// Strict validation for [`SettingsService::set`]. Messages are user-facing.
pub fn validate(s: &Settings) -> Result<()> {
    if !(0.4..=1.0).contains(&s.overlay.opacity) {
        return Err(invalid("Opacity must be between 40% and 100%."));
    }
    if !(12..=20).contains(&s.overlay.font_size_px) {
        return Err(invalid("Font size must be between 12 and 20 px."));
    }
    if !(300..=2000).contains(&s.stt.vad_silence_ms) {
        return Err(invalid(
            "The pause before a sentence ends must be between 300 and 2000 ms.",
        ));
    }
    if s.stt.threads == Some(0) {
        return Err(invalid("Transcription needs at least 1 thread."));
    }
    validate_corrections(&s.stt.corrections)?;
    for (name, t) in [("Fast", &s.tiers.fast), ("Smart", &s.tiers.smart)] {
        if !(0.0..=2.0).contains(&t.temperature) {
            return Err(invalid(format!(
                "{name} tier temperature must be between 0 and 2."
            )));
        }
        if t.max_output_tokens == 0 {
            return Err(invalid(format!(
                "{name} tier needs a maximum answer length above 0 tokens."
            )));
        }
    }
    let c = &s.context;
    if [c.say_window_sec, c.assist_window_sec, c.ask_window_sec].contains(&0) {
        return Err(invalid("Context windows must be at least 1 second."));
    }
    if c.fast_budget_tokens == 0 || c.smart_budget_tokens == 0 {
        return Err(invalid("Token budgets must be above 0."));
    }
    let t = &s.timeouts;
    if [
        t.connect_sec,
        t.first_token_fast_sec,
        t.first_token_smart_sec,
        t.idle_sec,
    ]
    .contains(&0)
    {
        return Err(invalid("Timeouts must be at least 1 second."));
    }
    if s.privacy.retention_days == Some(0) {
        return Err(invalid(
            "Keep sessions for at least 1 day, or choose \"Keep forever\".",
        ));
    }

    let mut ids = HashSet::new();
    for p in &s.providers {
        if p.id.trim().is_empty() {
            return Err(invalid("Every provider needs an id."));
        }
        if !ids.insert(p.id.as_str()) {
            return Err(invalid(format!(
                "There are two providers with the id \"{}\". Remove one of them.",
                p.id
            )));
        }
        let needs_url = matches!(p.kind, ProviderKind::OpenaiCompat | ProviderKind::Azure);
        if needs_url && p.base_url.as_deref().is_none_or(|u| u.trim().is_empty()) {
            return Err(invalid(format!(
                "Add a base URL for \"{}\" before saving.",
                if p.name.is_empty() { &p.id } else { &p.name }
            )));
        }
    }

    let hk = &s.hotkeys;
    let actions = [
        &hk.toggle_overlay,
        &hk.say,
        &hk.assist,
        &hk.ask,
        &hk.recap,
        &hk.code,
        &hk.toggle_tier,
        &hk.toggle_listening,
        &hk.toggle_click_through,
        &hk.cancel,
    ];
    let mut seen = HashSet::new();
    for a in actions {
        let key = a.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue; // unbound
        }
        if !seen.insert(key) {
            return Err(invalid(format!(
                "The hotkey {a} is used for two actions. Pick a different one for one of them."
            )));
        }
    }
    Ok(())
}

/// Reads settings from the database, migrating and filling defaults. Inserts defaults
/// if the row doesn't exist yet.
pub fn load_or_init(conn: &mut Connection) -> Result<Settings> {
    let row: Option<String> = conn
        .query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0))
        .optional()?;
    let Some(json) = row else {
        let s = Settings::default();
        write(conn, &s)?;
        return Ok(s);
    };

    let mut doc: Value = match serde_json::from_str(&json) {
        Ok(v) => v,
        Err(e) => {
            // Log position only; the document may contain personal paths.
            tracing::warn!(
                line = e.line(),
                column = e.column(),
                "settings JSON is unreadable; using defaults"
            );
            return Ok(Settings::default());
        }
    };
    let from = migrate_document(&mut doc);
    let mut s: Settings = match serde_json::from_value(with_defaults(doc)) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "settings JSON has the wrong shape; using defaults");
            return Ok(Settings::default());
        }
    };
    clamp_ranges(&mut s);
    if from < SETTINGS_SCHEMA_VERSION {
        s.schema_version = SETTINGS_SCHEMA_VERSION;
        write(conn, &s)?;
        tracing::info!(from, to = SETTINGS_SCHEMA_VERSION, "migrated settings");
    }
    Ok(s)
}

/// Stores `s` as the settings row.
pub fn write(conn: &Connection, s: &Settings) -> Result<()> {
    let json = serde_json::to_string(s)?;
    conn.execute(
        "INSERT INTO settings (id, schema_version, json, updated_at) VALUES (1, ?1, ?2, ?3) \
         ON CONFLICT(id) DO UPDATE SET schema_version = excluded.schema_version, \
         json = excluded.json, updated_at = excluded.updated_at",
        params![s.schema_version, json, now_rfc3339()],
    )?;
    Ok(())
}

/// The real [`SettingsService`]: SQLite through the [`DbWriter`], with a `watch`
/// channel for subscribers (hotkeys, overlay and audio react to changes).
#[derive(Debug)]
pub struct SqliteSettingsService {
    writer: DbWriter,
    tx: watch::Sender<Settings>,
    /// Serialises `set` so the watch channel always ends on what's in the database.
    set_lock: Mutex<()>,
}

impl SqliteSettingsService {
    /// Loads settings (migrating and filling defaults) and starts the service.
    pub async fn load(writer: DbWriter) -> Result<Self> {
        let s = writer.call(load_or_init).await?;
        Ok(Self::with_initial(writer, s))
    }

    /// Blocking version of [`SqliteSettingsService::load`], for startup code and CLIs.
    pub fn load_blocking(writer: DbWriter) -> Result<Self> {
        let s = writer.call_blocking(load_or_init)?;
        Ok(Self::with_initial(writer, s))
    }

    fn with_initial(writer: DbWriter, s: Settings) -> Self {
        Self {
            writer,
            tx: watch::Sender::new(s),
            set_lock: Mutex::new(()),
        }
    }
}

#[async_trait]
impl SettingsService for SqliteSettingsService {
    async fn get(&self) -> Settings {
        self.tx.borrow().clone()
    }

    async fn set(&self, mut s: Settings) -> Result<Settings, UserError> {
        validate(&s)?;
        s.schema_version = SETTINGS_SCHEMA_VERSION;
        let _guard = self.set_lock.lock().await;
        let stored = s.clone();
        self.writer.call(move |conn| write(conn, &stored)).await?;
        self.tx.send_replace(s.clone());
        Ok(s)
    }

    fn subscribe(&self) -> watch::Receiver<Settings> {
        self.tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v0_document_migrates() {
        let mut doc = json!({
            "fastProvider": "groq",
            "fastModel": "llama-fast",
            "smartModel": "big",
            "sttEngine": "deepgram",
            "overlay": { "opacity": 80 }
        });
        assert_eq!(migrate_document(&mut doc), 0);
        assert_eq!(doc["schemaVersion"], 1);
        assert_eq!(doc["tiers"]["fast"]["provider"], "groq");
        assert_eq!(doc["tiers"]["fast"]["model"], "llama-fast");
        assert_eq!(doc["tiers"]["smart"]["model"], "big");
        assert!(doc["tiers"]["smart"].get("provider").is_none());
        assert_eq!(doc["stt"]["engine"], "deepgram");
        assert_eq!(doc["overlay"]["opacity"], 0.8);
        assert!(doc.get("fastProvider").is_none());
    }

    #[test]
    fn v1_document_is_untouched() {
        let mut doc = serde_json::to_value(Settings::default()).unwrap();
        let before = doc.clone();
        assert_eq!(migrate_document(&mut doc), 1);
        assert_eq!(doc, before);
    }

    #[test]
    fn partial_tier_keeps_tier_specific_defaults() {
        let doc = json!({ "schemaVersion": 1, "tiers": { "smart": { "model": "m" } } });
        let s: Settings = serde_json::from_value(with_defaults(doc)).unwrap();
        assert_eq!(s.tiers.smart.model, "m");
        assert_eq!(s.tiers.smart.max_output_tokens, 2000);
        assert_eq!(s.tiers.smart.temperature, 0.3);
        assert_eq!(s.tiers.fast, Settings::default().tiers.fast);
    }

    #[test]
    fn defaults_are_valid() {
        validate(&Settings::default()).unwrap();
    }

    #[test]
    fn validation_rejects_bad_values() {
        let mut s = Settings::default();
        s.overlay.opacity = 0.1;
        assert!(validate(&s).is_err());

        let mut s = Settings::default();
        s.hotkeys.recap = "ctrl+enter".into(); // clashes with `say`
        let err = validate(&s).unwrap_err().to_string();
        assert!(err.contains("two actions"), "{err}");

        let mut s = Settings::default();
        s.providers.push(veilr_contract::ProviderConfig {
            id: "openai_compat:ollama".into(),
            kind: ProviderKind::OpenaiCompat,
            name: "Ollama".into(),
            base_url: None,
            requires_key: false,
            allow_insecure_http: false,
        });
        let err = validate(&s).unwrap_err().to_string();
        assert!(err.contains("base URL for \"Ollama\""), "{err}");
    }

    #[test]
    fn validation_checks_word_corrections() {
        use veilr_contract::{WordCorrection, MAX_CORRECTIONS, MAX_CORRECTION_CHARS};
        let w = |c: &str, h: &[&str]| WordCorrection {
            correct: c.into(),
            heard_as: h.iter().map(|s| (*s).into()).collect(),
        };
        let mut s = Settings::default();
        s.stt.corrections = vec![w("Veilr", &["veiler"])];
        validate(&s).unwrap();

        s.stt.corrections = vec![w(" ", &["veiler"])];
        let err = validate(&s).unwrap_err().to_string();
        assert!(err.contains("correct spelling"), "{err}");

        s.stt.corrections = vec![w("Veilr", &["x".repeat(MAX_CORRECTION_CHARS + 1).as_str()])];
        let err = validate(&s).unwrap_err().to_string();
        assert!(err.contains("Shorten \"Veilr\""), "{err}");

        s.stt.corrections = (0..=MAX_CORRECTIONS)
            .map(|i| w(&format!("w{i}"), &[]))
            .collect();
        assert!(validate(&s).is_err());
    }

    #[test]
    fn clamp_fixes_hand_edited_values() {
        let mut s = Settings::default();
        s.overlay.opacity = 3.0;
        s.overlay.font_size_px = 99;
        s.stt.vad_silence_ms = 5;
        clamp_ranges(&mut s);
        assert_eq!(s.overlay.opacity, 1.0);
        assert_eq!(s.overlay.font_size_px, 20);
        assert_eq!(s.stt.vad_silence_ms, 300);
    }
}
