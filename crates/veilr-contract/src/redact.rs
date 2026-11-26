//! Secret redaction for logs (SET-003, CON-07).
//!
//! [`redact`] masks API-key-like strings and the values of `Authorization`, `x-api-key`
//! and `api-key` headers. [`RedactingMakeWriter`] applies it to every line a
//! `tracing_subscriber::fmt` layer writes, so nothing reaches a log file unredacted.

use std::borrow::Cow;
use std::io::{self, Write};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use tracing_subscriber::fmt::MakeWriter;

/// Replacement text for anything secret.
pub const REDACTED: &str = "[REDACTED]";

struct Patterns {
    header: Regex,
    query: Regex,
    known_prefix: Regex,
    long_token: Regex,
}

#[allow(clippy::expect_used)] // Static patterns; covered by tests.
static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    Patterns {
    // Header-ish key/value pairs: `Authorization: Bearer x`, `"x-api-key":"x"`, `api-key=x`.
    header: Regex::new(
        r#"(?i)\b(authorization|proxy-authorization|x-api-key|api-key|x-goog-api-key)(["']?\s*[:=]\s*["']?)([^"'\r\n,;}]+)"#,
    )
    .expect("header pattern"),
    // Keys in query strings: `?key=...`, `&api_key=...`.
    query: Regex::new(r"(?i)([?&](?:key|api_key|apikey|access_token|token)=)[^&\s\x22']+")
        .expect("query pattern"),
    // Provider key shapes: OpenAI/Anthropic/OpenRouter `sk-...`, Groq `gsk_...`, Google `AIza...`.
    known_prefix: Regex::new(r"\b(?:sk-[A-Za-z0-9_\-]{8,}|gsk_[A-Za-z0-9]{8,}|AIza[0-9A-Za-z_\-]{20,})")
        .expect("prefix pattern"),
    // Long opaque tokens (hex or base64-ish); filtered further in `looks_like_token`.
    long_token: Regex::new(r"[A-Za-z0-9+/_\-]{32,}={0,2}").expect("token pattern"),
}
});

/// A long run is treated as a token if it is all hex (32+ chars), or mixes digits with
/// both letter cases (40+ chars). Plain words, paths and UUIDs (which have short dash
/// groups) don't match.
fn looks_like_token(s: &str) -> bool {
    let body = s.trim_end_matches('=');
    if body.len() >= 32 && body.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    if body.len() < 40 {
        return false;
    }
    let digit = body.chars().any(|c| c.is_ascii_digit());
    let lower = body.chars().any(|c| c.is_ascii_lowercase());
    let upper = body.chars().any(|c| c.is_ascii_uppercase());
    digit && lower && upper
}

/// Masks secrets in `input`. Returns `Cow::Borrowed` when nothing matched.
pub fn redact(input: &str) -> Cow<'_, str> {
    let p = &*PATTERNS;
    let mut out: Cow<'_, str> = Cow::Borrowed(input);

    if p.header.is_match(&out) {
        out = Cow::Owned(
            p.header
                .replace_all(&out, |c: &Captures| format!("{}{}{REDACTED}", &c[1], &c[2]))
                .into_owned(),
        );
    }
    if p.query.is_match(&out) {
        out = Cow::Owned(
            p.query
                .replace_all(&out, |c: &Captures| format!("{}{REDACTED}", &c[1]))
                .into_owned(),
        );
    }
    if p.known_prefix.is_match(&out) {
        out = Cow::Owned(p.known_prefix.replace_all(&out, REDACTED).into_owned());
    }
    if p.long_token
        .find_iter(&out)
        .any(|m| looks_like_token(m.as_str()))
    {
        out = Cow::Owned(
            p.long_token
                .replace_all(&out, |c: &Captures| {
                    if looks_like_token(&c[0]) {
                        REDACTED.to_string()
                    } else {
                        c[0].to_string()
                    }
                })
                .into_owned(),
        );
    }
    out
}

/// Wraps a `MakeWriter` so every write is passed through [`redact`] first.
///
/// ```no_run
/// use veilr_contract::redact::RedactingMakeWriter;
/// tracing_subscriber::fmt()
///     .with_writer(RedactingMakeWriter::new(std::io::stderr))
///     .init();
/// ```
#[derive(Debug, Clone)]
pub struct RedactingMakeWriter<M> {
    inner: M,
}

impl<M> RedactingMakeWriter<M> {
    /// Wrap `inner`.
    pub fn new(inner: M) -> Self {
        Self { inner }
    }
}

impl<'a, M> MakeWriter<'a> for RedactingMakeWriter<M>
where
    M: MakeWriter<'a>,
{
    type Writer = RedactingWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter {
            inner: self.inner.make_writer(),
        }
    }

    fn make_writer_for(&'a self, meta: &tracing::Metadata<'_>) -> Self::Writer {
        RedactingWriter {
            inner: self.inner.make_writer_for(meta),
        }
    }
}

/// Writer returned by [`RedactingMakeWriter`]. `tracing_subscriber::fmt` formats each
/// event into one buffer and writes it in one call, so redaction sees whole lines.
#[derive(Debug)]
pub struct RedactingWriter<W> {
    inner: W,
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.inner.write_all(redact(&text).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// A `fmt` layer that writes redacted, uncoloured lines to `writer`. Track A uses this
/// with a rolling file appender (A5-03).
pub fn redacting_fmt_layer<S, M>(
    writer: M,
) -> tracing_subscriber::fmt::Layer<
    S,
    tracing_subscriber::fmt::format::DefaultFields,
    tracing_subscriber::fmt::format::Format,
    RedactingMakeWriter<M>,
>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    M: for<'w> MakeWriter<'w> + 'static,
{
    tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(RedactingMakeWriter::new(writer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table() {
        let cases: &[(&str, &str)] = &[
            // Nothing to hide.
            ("hello world", "hello world"),
            (
                "session 0193a1b2-7c3d-7e4f-8a9b-0c1d2e3f4a5b started",
                "session 0193a1b2-7c3d-7e4f-8a9b-0c1d2e3f4a5b started",
            ),
            (
                r"C:\Users\me\AppData\Roaming\com.veilr.app\veilr.db",
                r"C:\Users\me\AppData\Roaming\com.veilr.app\veilr.db",
            ),
            // Known prefixes.
            (
                "key sk-test-000aaaabbbbcccc in text",
                "key [REDACTED] in text",
            ),
            ("sk-ant-api03-AbCdEf0123456789xyz", "[REDACTED]"),
            ("sk-or-v1-0123456789abcdef", "[REDACTED]"),
            ("gsk_test0000000000000000", "[REDACTED]"),
            ("AIzaSyTest000000000000000000000000000", "[REDACTED]"),
            // Headers.
            ("Authorization: Bearer abc.def", "Authorization: [REDACTED]"),
            (
                "authorization=Basic Zm9vOmJhcg==",
                "authorization=[REDACTED]",
            ),
            (
                r#"{"x-api-key":"plainvalue","model":"m"}"#,
                r#"{"x-api-key":"[REDACTED]","model":"m"}"#,
            ),
            ("api-key: azure-test-key", "api-key: [REDACTED]"),
            ("x-goog-api-key: whatever", "x-goog-api-key: [REDACTED]"),
            // Query strings.
            (
                "GET /v1beta/models?alt=sse&key=abc123",
                "GET /v1beta/models?alt=sse&key=[REDACTED]",
            ),
            // Long opaque tokens.
            (
                "token 0123456789abcdef0123456789abcdef end",
                "token [REDACTED] end",
            ),
            (
                "t=dGVzdFRva2VuMTIzNDU2Nzg5MEFCQ0RFRkdISUpLTE1O",
                "t=[REDACTED]",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input), *want, "input: {input}");
        }
    }

    #[test]
    fn borrowed_when_clean() {
        assert!(matches!(redact("nothing secret"), Cow::Borrowed(_)));
    }

    #[test]
    fn writer_redacts() {
        let mut buf = Vec::new();
        {
            let mut w = RedactingWriter { inner: &mut buf };
            w.write_all(b"Authorization: Bearer sk-test-000aaaabbbb\n")
                .unwrap();
        }
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "Authorization: [REDACTED]\n"
        );
    }
}
