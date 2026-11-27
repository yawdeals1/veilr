//! Token counting for budgets (CTX-003, TRN-004).
//!
//! Every provider tokenises differently, and none of them exposes its tokenizer
//! offline. Veilr counts with OpenAI's `cl100k_base` encoding (via `tiktoken-rs`) as a
//! single, provider-neutral estimate. It is within a few percent of most modern
//! tokenizers on English text, which is all a budget needs; the default budgets (8k and
//! 32k) sit far below the context windows of the models people use.
//!
//! The encoding tables are loaded on first use (tens of milliseconds). Call
//! [`warm_up`] at startup so the first AI request doesn't pay for it (PER-003).

use tiktoken_rs::CoreBPE;

/// Rough token cost of one attached image. Providers charge images by size; a 1920 px
/// screenshot costs roughly 765 to 1,600 tokens depending on the provider and detail
/// level. Using the upper end keeps budgets safe.
pub const IMAGE_TOKENS: usize = 1_600;

/// Tokens a chat message costs on top of its text (role marker and separators).
pub const MESSAGE_OVERHEAD_TOKENS: usize = 4;

fn bpe() -> &'static CoreBPE {
    tiktoken_rs::cl100k_base_singleton()
}

/// Loads the encoding tables now instead of on the first request.
pub fn warm_up() {
    let _ = bpe();
}

/// Number of tokens in `text`.
pub fn count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    bpe().encode_ordinary(text).len()
}

/// Text with its token count, counted once. Personal context is long and changes
/// rarely, so it is counted when it is loaded, not on every request (PER-003).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountedText {
    text: std::sync::Arc<str>,
    tokens: usize,
}

impl CountedText {
    /// Counts `text`. Slow for long text; do it once, off the request path.
    pub fn new(text: impl Into<std::sync::Arc<str>>) -> Self {
        let text = text.into();
        let tokens = count(&text);
        Self { text, tokens }
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its token count.
    pub fn tokens(&self) -> usize {
        self.tokens
    }
}

/// Cuts `text` (which has `text_tokens` tokens) to about `max_tokens` without
/// tokenising it again: the cut is placed by the text's own characters-per-token ratio
/// with a 5% safety margin, on a word boundary. Returns the cut and its estimated
/// token count, which is at most `max_tokens`.
pub fn truncate_estimated(text: &str, text_tokens: usize, max_tokens: usize) -> (String, usize) {
    if max_tokens >= text_tokens {
        return (text.to_string(), text_tokens);
    }
    if max_tokens == 0 || text_tokens == 0 {
        return (String::new(), 0);
    }
    let chars = text.chars().count();
    let keep_chars = chars * max_tokens / text_tokens * 95 / 100;
    let end = text
        .char_indices()
        .nth(keep_chars)
        .map_or(text.len(), |(i, _)| i);
    let mut cut = &text[..end];
    if let Some(space) = cut.rfind(char::is_whitespace) {
        cut = &cut[..space];
    }
    let cut = cut.trim_end().to_string();
    // Same ratio as the whole text, rounded up.
    let est = (cut.chars().count() * text_tokens).div_ceil(chars.max(1)) + 1;
    (cut, est.min(max_tokens))
}

/// The longest prefix of `text` that fits in `max_tokens`, cut on a token boundary.
/// Returns `text` unchanged when it already fits.
pub fn truncate(text: &str, max_tokens: usize) -> String {
    if max_tokens == 0 {
        return String::new();
    }
    // No token is longer than this many characters in practice (cl100k averages about
    // 4), so a prefix this long holds at least `max_tokens` tokens. Encoding only the
    // prefix keeps trimming a long résumé cheap.
    const MAX_CHARS_PER_TOKEN: usize = 16;
    let prefix_end = text
        .char_indices()
        .nth(max_tokens.saturating_mul(MAX_CHARS_PER_TOKEN))
        .map_or(text.len(), |(i, _)| i);
    let tokens = bpe().encode_ordinary(&text[..prefix_end]);
    if tokens.len() <= max_tokens {
        if prefix_end == text.len() {
            return text.to_string();
        }
        // Unusually long tokens: fall back to the whole text.
        let all = bpe().encode_ordinary(text);
        if all.len() <= max_tokens {
            return text.to_string();
        }
        return decode_prefix(&all, max_tokens);
    }
    decode_prefix(&tokens, max_tokens)
}

fn decode_prefix(tokens: &[tiktoken_rs::Rank], max_tokens: usize) -> String {
    // A token can end inside a multi-byte character; back off until the prefix decodes.
    let mut end = max_tokens;
    while end > 0 {
        if let Ok(s) = bpe().decode(&tokens[..end]) {
            return s;
        }
        end -= 1;
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_plain_english() {
        assert_eq!(count(""), 0);
        let n = count("The quick brown fox jumps over the lazy dog.");
        assert!((8..=12).contains(&n), "{n}");
    }

    #[test]
    fn truncate_respects_the_limit() {
        let text = "one two three four five six seven eight nine ten";
        let cut = truncate(text, 3);
        assert!(count(&cut) <= 3);
        assert!(text.starts_with(&cut));
        assert_eq!(truncate(text, 1_000), text);
        assert_eq!(truncate(text, 0), "");
    }

    #[test]
    fn estimated_truncation_stays_within_the_limit() {
        let text = "Led teams, shipped products, wrote Rust and TypeScript. ".repeat(200);
        let counted = CountedText::new(text.as_str());
        for max in [1, 10, 100, 500, 1_000] {
            let (cut, est) = truncate_estimated(counted.text(), counted.tokens(), max);
            assert!(est <= max);
            assert!(count(&cut) <= max, "{max}: real {} tokens", count(&cut));
            assert!(text.starts_with(&cut));
            if max >= 100 {
                // Not much shorter than it needs to be.
                assert!(count(&cut) * 100 >= max * 85, "{max}: {}", count(&cut));
            }
        }
        let (all, n) = truncate_estimated("short", 1, 10);
        assert_eq!((all.as_str(), n), ("short", 1));
    }

    #[test]
    fn truncate_never_splits_a_character() {
        let text = "café 東京 naïve résumé 🎉🎉🎉";
        for n in 0..=count(text) {
            let cut = truncate(text, n);
            assert!(text.starts_with(&cut), "{n}: {cut:?}");
        }
    }
}
