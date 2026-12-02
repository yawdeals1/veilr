//! Timestamps as stored in the database (RFC 3339, UTC), and the conversions sessions
//! need: parsing, durations, the local offset and the default title (SES-006).

use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Short English month names, for titles and exports.
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Formats a time as RFC 3339 in UTC, for example `2026-11-26T19:44:00.123Z`.
pub fn to_rfc3339(t: OffsetDateTime) -> String {
    // Formatting a valid UTC timestamp with a well-known format only fails for years
    // outside 0..=9999; fall back to the epoch rather than panic.
    t.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

/// The current time as an RFC 3339 string, for example `2026-11-26T19:44:00.123Z`.
pub fn now_rfc3339() -> String {
    to_rfc3339(OffsetDateTime::now_utc())
}

/// Parses a stored RFC 3339 timestamp.
pub fn parse_rfc3339(s: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s, &Rfc3339).ok()
}

/// Milliseconds from `from` to `to` (both RFC 3339), or 0 if either doesn't parse or
/// `to` is earlier.
pub fn ms_between(from: &str, to: &str) -> u64 {
    match (parse_rfc3339(from), parse_rfc3339(to)) {
        (Some(a), Some(b)) => u64::try_from((b - a).whole_milliseconds()).unwrap_or(0),
        _ => 0,
    }
}

/// The machine's current UTC offset, or UTC when it can't be determined.
pub fn local_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// `dd Mon yyyy HH:mm` in the given offset, for example `27 Nov 2026 14:05`.
pub fn human_date_time(t: OffsetDateTime, offset: UtcOffset) -> String {
    let t = t.to_offset(offset);
    let month = MONTHS[usize::from(u8::from(t.month())) - 1];
    format!(
        "{:02} {month} {} {:02}:{:02}",
        t.day(),
        t.year(),
        t.hour(),
        t.minute()
    )
}

/// The default session title, `Session dd Mon yyyy HH:mm`, in local time (SES-006).
pub fn default_session_title(started: OffsetDateTime, offset: UtcOffset) -> String {
    format!("Session {}", human_date_time(started, offset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn looks_like_rfc3339() {
        let s = now_rfc3339();
        assert!(s.ends_with('Z'), "{s}");
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
        assert!(parse_rfc3339(&s).is_some());
    }

    #[test]
    fn default_title_follows_ses_006() {
        let t = datetime!(2026-11-27 09:05:31 UTC);
        assert_eq!(
            default_session_title(t, UtcOffset::UTC),
            "Session 27 Nov 2026 09:05"
        );
        let plus_two = UtcOffset::from_hms(2, 0, 0).unwrap();
        assert_eq!(
            default_session_title(datetime!(2026-12-31 23:30 UTC), plus_two),
            "Session 01 Jan 2027 01:30"
        );
    }

    #[test]
    fn durations_between_stored_times() {
        assert_eq!(
            ms_between("2026-11-27T10:00:00Z", "2026-11-27T10:01:02.500Z"),
            62_500
        );
        assert_eq!(
            ms_between("2026-11-27T10:00:00Z", "2026-11-27T09:00:00Z"),
            0
        );
        assert_eq!(ms_between("x", "2026-11-27T09:00:00Z"), 0);
    }
}
