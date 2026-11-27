//! Picking reference-document chunks for a request (PCX-005).
//!
//! Every request that uses personal context asks the database for the
//! [`MAX_CHUNKS`] reference chunks that best match what is being talked about, ranked by
//! SQLite FTS5's BM25 (`veilr_store::fts::search_chunks`). Embedding-based ranking is
//! out of scope for v1.
//!
//! The query is a bag of keywords: the words of the user's question first, then the
//! words of the transcript window, newest line first, without stop words, short words
//! and repeats, capped at [`MAX_QUERY_TERMS`]. Any keyword may match (`OR`); BM25 then
//! rewards chunks that match more of them, and rarer ones, more often.

use std::collections::HashSet;

/// Most reference chunks added to one request (PCX-005).
pub const MAX_CHUNKS: usize = 3;

/// Most keywords in one query. Enough for a question plus a minute or two of speech,
/// few enough that the query stays fast and focused on what is recent.
pub const MAX_QUERY_TERMS: usize = 40;

/// Common English words that say nothing about the topic.
const STOP_WORDS: &[&str] = &[
    "about",
    "above",
    "after",
    "again",
    "against",
    "all",
    "also",
    "and",
    "any",
    "are",
    "aren't",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "can",
    "can't",
    "cannot",
    "could",
    "couldn't",
    "did",
    "didn't",
    "does",
    "doesn't",
    "doing",
    "don't",
    "down",
    "during",
    "each",
    "few",
    "for",
    "from",
    "further",
    "get",
    "got",
    "had",
    "hadn't",
    "has",
    "hasn't",
    "have",
    "haven't",
    "having",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "i'm",
    "i've",
    "into",
    "isn't",
    "it's",
    "its",
    "itself",
    "just",
    "know",
    "let",
    "let's",
    "like",
    "maybe",
    "more",
    "most",
    "much",
    "must",
    "myself",
    "need",
    "nice",
    "nor",
    "not",
    "now",
    "off",
    "okay",
    "once",
    "one",
    "only",
    "other",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "really",
    "right",
    "said",
    "same",
    "say",
    "see",
    "she",
    "should",
    "shouldn't",
    "so",
    "some",
    "sure",
    "such",
    "than",
    "thank",
    "thanks",
    "that",
    "that's",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "there's",
    "these",
    "they",
    "they're",
    "thing",
    "things",
    "think",
    "this",
    "those",
    "through",
    "too",
    "under",
    "until",
    "up",
    "very",
    "was",
    "wasn't",
    "way",
    "we're",
    "we've",
    "well",
    "were",
    "weren't",
    "what",
    "what's",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "why",
    "will",
    "with",
    "won't",
    "would",
    "wouldn't",
    "yeah",
    "yes",
    "you",
    "you're",
    "you've",
    "your",
    "yours",
    "yourself",
    "yourselves",
];

fn is_stop_word(w: &str) -> bool {
    STOP_WORDS.contains(&w)
}

/// Keeps a word if it can say something about the topic: three or more characters, or
/// two with a digit in them ("q3", "v2").
fn is_keyword(w: &str) -> bool {
    let n = w.chars().count();
    let has_digit = w.chars().any(|c| c.is_ascii_digit());
    (n >= 3 || (n == 2 && has_digit)) && !is_stop_word(w)
}

/// Splits text into lowercase words. Apostrophes inside a word are kept so "don't"
/// can be recognised as a stop word; other punctuation splits.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '’').to_lowercase())
        .filter(|w| !w.is_empty())
}

/// Keywords for a BM25 query: from `question` first, then from `transcript` taken
/// newest first (pass the lines oldest first, as the transcript store returns them).
pub fn query_terms(question: Option<&str>, transcript: &[&str]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let sources = question.into_iter().chain(transcript.iter().rev().copied());
    for text in sources {
        for w in words(text) {
            // A possessive or contraction leftover ("billing's") matches on its stem.
            let w = w
                .strip_suffix("'s")
                .or_else(|| w.strip_suffix("’s"))
                .map(str::to_string)
                .unwrap_or(w);
            if w.contains(['\'', '’']) || !is_keyword(&w) || !seen.insert(w.clone()) {
                continue;
            }
            out.push(w);
            if out.len() == MAX_QUERY_TERMS {
                return out;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_first_then_newest_transcript_without_noise() {
        let terms = query_terms(
            Some("How do we handle VAT on invoices?"),
            &[
                "Morning! Can you give us an update on billing?",
                "What's blocking the euro invoices? Ask Priya's team.",
            ],
        );
        assert_eq!(
            terms,
            [
                "handle", "vat", "invoices", "blocking", "euro", "ask", "priya", "team", "morning",
                "give", "update", "billing"
            ]
        );
    }

    #[test]
    fn keeps_short_codes_with_digits_and_caps_the_count() {
        assert_eq!(query_terms(Some("Q3 v2 ok it"), &[]), ["q3", "v2"]);
        let long: String = (0..100).map(|i| format!("topic{i} ")).collect();
        let terms = query_terms(None, &[long.as_str()]);
        assert_eq!(terms.len(), MAX_QUERY_TERMS);
        assert_eq!(terms[0], "topic0");
        assert!(query_terms(None, &[]).is_empty());
    }
}
