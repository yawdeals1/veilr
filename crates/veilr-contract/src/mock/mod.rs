//! Mock implementations of every service trait (feature `mock`).
//!
//! Mocks follow the timing and error shapes of the real services (plan.md §9) so the join
//! has no surprises: `MockAssistant` emits `Started`, deltas, `Usage`, `Done` in that order
//! and can be told to fail with any [`crate::ErrorCode`].
//!
//! Everything that spawns work uses `tokio::spawn`, so it must be called inside a Tokio
//! runtime (Tauri provides one).

mod assistant;
mod screen;
mod services;
mod session;
mod sinks;
mod stt;

pub use assistant::MockAssistant;
pub use screen::MockScreenSource;
pub use services::{
    MockPersonalService, MockProviderService, MockSecretsService, MockSettingsService,
};
pub use session::MockSessionService;
pub use sinks::{
    CollectingResponseSink, NullEventSink, RecordingEventSink, RecordingTranscriptSink,
};
pub use stt::MockSttEngine;

/// Current time as RFC 3339 (UTC, second precision), without pulling in a date crate.
pub(crate) fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    rfc3339_from_unix(secs)
}

/// Formats Unix seconds as `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn rfc3339_from_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    #[test]
    fn rfc3339() {
        assert_eq!(super::rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            super::rfc3339_from_unix(1_795_651_200),
            "2026-11-26T00:00:00Z"
        );
    }
}
