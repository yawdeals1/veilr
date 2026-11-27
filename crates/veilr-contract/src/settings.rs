//! Non-secret settings (SRS §6.3, SET-001).
//!
//! Every struct is `#[serde(default)]`, so JSON with missing fields loads with shipped
//! defaults. API keys are never part of `Settings` (SET-002).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{OverlayLayout, ProviderConfig, SttEngineId, Tier};

/// Current settings schema version.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// The whole settings document.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Settings {
    /// Schema version, for migrations.
    pub schema_version: u32,
    /// Fast and Smart tiers (LLM-006).
    pub tiers: Tiers,
    /// OpenCode Go options.
    pub opencode_go: OpencodeGoSettings,
    /// Configured providers (keys live in Credential Manager).
    pub providers: Vec<ProviderConfig>,
    /// Transcription.
    pub stt: SttSettings,
    /// Audio devices.
    pub audio: AudioSettings,
    /// Overlay appearance and placement.
    pub overlay: OverlaySettings,
    /// Global hotkeys.
    pub hotkeys: Hotkeys,
    /// Personal context.
    pub personal: PersonalSettings,
    /// Coding help.
    pub coding: CodingSettings,
    /// Context windows and token budgets.
    pub context: ContextSettings,
    /// LLM timeouts (LLM-007).
    pub timeouts: TimeoutSettings,
    /// Privacy and retention.
    pub privacy: PrivacySettings,
    /// Launch Veilr when Windows starts (F-PR-06).
    pub launch_at_startup: bool,
    /// The onboarding wizard was completed or dismissed.
    pub onboarding_complete: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            tiers: Tiers::default(),
            opencode_go: OpencodeGoSettings::default(),
            providers: Vec::new(),
            stt: SttSettings::default(),
            audio: AudioSettings::default(),
            overlay: OverlaySettings::default(),
            hotkeys: Hotkeys::default(),
            personal: PersonalSettings::default(),
            coding: CodingSettings::default(),
            context: ContextSettings::default(),
            timeouts: TimeoutSettings::default(),
            privacy: PrivacySettings::default(),
            launch_at_startup: false,
            onboarding_complete: false,
        }
    }
}

impl Settings {
    /// The config for a tier.
    pub fn tier(&self, tier: Tier) -> &TierConfig {
        match tier {
            Tier::Fast => &self.tiers.fast,
            Tier::Smart => &self.tiers.smart,
        }
    }
}

/// Both model tiers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Tiers {
    /// Fast tier.
    pub fast: TierConfig,
    /// Smart tier.
    pub smart: TierConfig,
}

impl Default for Tiers {
    fn default() -> Self {
        Self {
            fast: TierConfig {
                max_output_tokens: 600,
                temperature: 0.4,
                ..TierConfig::default()
            },
            smart: TierConfig {
                max_output_tokens: 2000,
                temperature: 0.3,
                ..TierConfig::default()
            },
        }
    }
}

/// One tier: provider + model + generation options (LLM-006).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TierConfig {
    /// Provider id; `None` = not configured (HKY-004).
    pub provider: Option<String>,
    /// Model id; empty = not configured.
    pub model: String,
    /// Output token cap.
    pub max_output_tokens: u32,
    /// Sampling temperature.
    pub temperature: f32,
    /// The model accepts images (CTX-008).
    pub vision: bool,
}

impl Default for TierConfig {
    fn default() -> Self {
        Self {
            provider: None,
            model: String::new(),
            max_output_tokens: 1000,
            temperature: 0.4,
            vision: false,
        }
    }
}

impl TierConfig {
    /// Provider and model are both set.
    pub fn is_configured(&self) -> bool {
        self.provider.as_deref().is_some_and(|p| !p.is_empty()) && !self.model.is_empty()
    }
}

/// OpenCode Go options (OCG-008..010).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct OpencodeGoSettings {
    /// Retry once on the other tier's provider when Go hits a limit.
    pub fallback_on_limits: bool,
    /// The non-coding-mode notice was accepted (PRD-6).
    pub mode_notice_shown: bool,
    /// Go model ids the user marked vision-capable.
    pub vision_models: Vec<String>,
}

impl Default for OpencodeGoSettings {
    fn default() -> Self {
        Self {
            fallback_on_limits: true,
            mode_notice_shown: false,
            vision_models: Vec::new(),
        }
    }
}

/// Transcription options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct SttSettings {
    /// Engine.
    pub engine: SttEngineId,
    /// Local whisper model id.
    pub local_model: String,
    /// Cloud model override.
    pub cloud_model: Option<String>,
    /// Language code (STT-010).
    pub language: String,
    /// Use VAD (VAD-003 fallback when off).
    pub vad_enabled: bool,
    /// Silence before an utterance is finalised, 300..=2000 ms (VAD-002).
    pub vad_silence_ms: u32,
    /// Whisper threads; `None` = physical cores minus one.
    pub threads: Option<u16>,
}

impl Default for SttSettings {
    fn default() -> Self {
        Self {
            engine: SttEngineId::WhisperLocal,
            local_model: "base.en-q5".into(),
            cloud_model: None,
            language: "en".into(),
            vad_enabled: true,
            vad_silence_ms: 700,
            threads: None,
        }
    }
}

/// Audio device options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct AudioSettings {
    /// Microphone id; `None` = Windows default communications device.
    pub mic_device_id: Option<String>,
    /// Render endpoint for loopback; `None` = Windows default output.
    pub output_device_id: Option<String>,
    /// Capture "You".
    pub mic_enabled: bool,
    /// Capture "Them".
    pub system_enabled: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            mic_device_id: None,
            output_device_id: None,
            mic_enabled: true,
            system_enabled: true,
        }
    }
}

/// Saved overlay placement on one monitor (OVL-008).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MonitorPlacement {
    /// Monitor name plus resolution, for example `\\.\DISPLAY1@2560x1440`.
    pub monitor_key: String,
    /// Left edge, physical px.
    pub x: i32,
    /// Top edge, physical px.
    pub y: i32,
    /// Width, logical px.
    pub width: u32,
    /// Height, logical px.
    pub height: u32,
    /// Layout on this monitor; `None` = the global `overlay.layout`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub layout: Option<OverlayLayout>,
    /// Opacity on this monitor in percent, 40..=100; `None` = the global `overlay.opacity`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub opacity_pct: Option<u8>,
}

/// Overlay theme (F-OV-08).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Theme {
    /// Dark.
    #[default]
    Dark,
    /// Light.
    Light,
    /// Follow Windows.
    System,
}

/// Overlay options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct OverlaySettings {
    /// 0.4..=1.0 (OVL-009).
    pub opacity: f32,
    /// Layout.
    pub layout: OverlayLayout,
    /// Font size, 12..=20 px (USA-003).
    pub font_size_px: u8,
    /// Theme.
    pub theme: Theme,
    /// Also exclude Settings and Library windows from capture (OVL-003).
    pub exclude_settings_from_capture: bool,
    /// Placement per monitor.
    pub placements: Vec<MonitorPlacement>,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            opacity: 0.92,
            layout: OverlayLayout::Expanded,
            font_size_px: 14,
            theme: Theme::Dark,
            exclude_settings_from_capture: true,
            placements: Vec::new(),
        }
    }
}

/// Global hotkey accelerators, in Tauri global-shortcut syntax (PRD §7.2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Hotkeys {
    /// Show / hide panel.
    pub toggle_overlay: String,
    /// What should I say?
    pub say: String,
    /// Smart assist.
    pub assist: String,
    /// Ask anything.
    pub ask: String,
    /// Recap.
    pub recap: String,
    /// Coding help.
    pub code: String,
    /// Toggle fast / smart.
    pub toggle_tier: String,
    /// Pause / resume listening.
    pub toggle_listening: String,
    /// Toggle click-through.
    pub toggle_click_through: String,
    /// Cancel response (global; Esc also works when the panel is focused).
    pub cancel: String,
    /// Modifier for a 40 px move with the arrow keys (OVL-007).
    pub move_modifier: String,
    /// Modifier for a 10 px move with the arrow keys (OVL-007).
    pub nudge_modifier: String,
    /// Add a screenshot to the Coding help queue (SCR-005); `None` = no shortcut.
    #[ts(optional = nullable)]
    pub queue_shot: Option<String>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            toggle_overlay: "Ctrl+\\".into(),
            say: "Ctrl+Enter".into(),
            assist: "Ctrl+Shift+Enter".into(),
            ask: "Ctrl+Shift+Space".into(),
            recap: "Ctrl+Shift+R".into(),
            code: "Ctrl+Shift+C".into(),
            toggle_tier: "Ctrl+Shift+M".into(),
            toggle_listening: "Ctrl+Shift+L".into(),
            toggle_click_through: "Ctrl+Shift+T".into(),
            cancel: "Ctrl+Shift+X".into(),
            move_modifier: "Ctrl".into(),
            nudge_modifier: "Ctrl+Shift".into(),
            queue_shot: Some("Ctrl+Shift+Alt+C".into()),
        }
    }
}

/// Personal context options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PersonalSettings {
    /// Global toggle (PCX-007).
    pub enabled: bool,
}

impl Default for PersonalSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Coding help options (MOD-005).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct CodingSettings {
    /// Preferred language for answers.
    pub language: String,
    /// Tier for Code mode.
    pub tier: Tier,
}

impl Default for CodingSettings {
    fn default() -> Self {
        Self {
            language: "python".into(),
            tier: Tier::Smart,
        }
    }
}

/// Context windows and budgets (CTX-002, CTX-003).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ContextSettings {
    /// Say window, seconds.
    pub say_window_sec: u32,
    /// Assist window, seconds.
    pub assist_window_sec: u32,
    /// Ask window, seconds.
    pub ask_window_sec: u32,
    /// Fast tier input budget, tokens.
    pub fast_budget_tokens: u32,
    /// Smart tier input budget, tokens.
    pub smart_budget_tokens: u32,
}

impl Default for ContextSettings {
    fn default() -> Self {
        Self {
            say_window_sec: 90,
            assist_window_sec: 120,
            ask_window_sec: 120,
            fast_budget_tokens: 8000,
            smart_budget_tokens: 32000,
        }
    }
}

/// LLM timeouts (LLM-007).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TimeoutSettings {
    /// Connect timeout, seconds.
    pub connect_sec: u32,
    /// First token, Fast tier, seconds.
    pub first_token_fast_sec: u32,
    /// First token, Smart tier, seconds.
    pub first_token_smart_sec: u32,
    /// Idle between chunks, seconds.
    pub idle_sec: u32,
}

impl Default for TimeoutSettings {
    fn default() -> Self {
        Self {
            connect_sec: 10,
            first_token_fast_sec: 30,
            first_token_smart_sec: 60,
            idle_sec: 30,
        }
    }
}

/// Privacy options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PrivacySettings {
    /// Keep screenshots with the session (SCR-004).
    pub attach_screenshots_to_session: bool,
    /// Delete sessions older than this many days; `None` = keep forever (SES-008).
    pub retention_days: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_get_defaults() {
        let s: Settings =
            serde_json::from_str(r#"{ "schemaVersion": 1, "overlay": { "opacity": 0.5 } }"#)
                .unwrap();
        assert_eq!(s.overlay.opacity, 0.5);
        assert_eq!(s.overlay.font_size_px, 14);
        assert_eq!(s.hotkeys.say, "Ctrl+Enter");
        assert_eq!(s.stt.local_model, "base.en-q5");
        assert!(!s.tiers.fast.is_configured());
    }

    #[test]
    fn round_trip_is_camel_case() {
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(v["schemaVersion"], 1);
        assert_eq!(v["stt"]["engine"], "whisper_local");
        assert_eq!(v["hotkeys"]["toggleOverlay"], "Ctrl+\\");
        let back: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(back, Settings::default());
    }
}
