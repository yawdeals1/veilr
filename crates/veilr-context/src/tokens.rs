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

/// The longest prefix of `text` that fits in `max_tokens`, cut on a token boundary.
/// Returns `text` unchanged when it already fits.
pub fn truncate(text: &str, max_tokens: usize) -> String {
    if max_tokens == 0 {
        return String::new();
    }
    let tokens = bpe().encode_ordinary(text);
    if tokens.len() <= max_tokens {
        return text.to_string();
    }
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
    fn truncate_never_splits_a_character() {
        let text = "café 東京 naïve résumé 🎉🎉🎉";
        for n in 0..=count(text) {
            let cut = truncate(text, n);
            assert!(text.starts_with(&cut), "{n}: {cut:?}");
        }
    }
}
