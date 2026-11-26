//! Timestamps as stored in the database (RFC 3339, UTC).

use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// The current time as an RFC 3339 string, for example `2026-11-26T19:44:00.123Z`.
pub fn now_rfc3339() -> String {
    // Formatting a valid UTC timestamp with a well-known format only fails for years
    // outside 0..=9999; fall back to the epoch rather than panic.
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn looks_like_rfc3339() {
        let s = super::now_rfc3339();
        assert!(s.ends_with('Z'), "{s}");
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
    }
}
