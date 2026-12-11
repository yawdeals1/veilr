//! Word corrections: the user's "heard as -> correct" rules (`Settings.stt.corrections`).
//!
//! Transcription gets some names and jargon wrong ("veiler" for "Veilr"), and the
//! notes model copies what it reads. [`Corrections`] fixes the transcript before the
//! notes are written, and the notes after, so [`Corrections::glossary`] terms come out
//! spelled the user's way. Matching is whole-word and ignores case; spaces inside a
//! phrase match any run of whitespace. The replacement is the `correct` text as typed.
//!
//! [`Corrections::apply_markdown`] leaves fenced code blocks and inline code alone.

use std::borrow::Cow;
use std::collections::HashMap;

use regex::{Captures, Regex};
use veilr_contract::WordCorrection;

/// Compiled correction rules. Cheap to build; build one per notes run.
#[derive(Debug, Clone, Default)]
pub struct Corrections {
    /// One alternation of every "heard as" pattern, longest first; `None` with no rules.
    pattern: Option<Regex>,
    /// Normalised "heard as" (lowercase, single spaces) -> correct spelling.
    replacements: HashMap<String, String>,
    /// Correct spellings, in list order, without duplicates.
    glossary: Vec<String>,
}

/// Lowercase with every whitespace run turned into one space.
fn normalise(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// A regex for one phrase: words joined by `\s+`, with a word boundary at each end
/// that touches a word character (so `C#` still matches).
fn phrase_pattern(phrase: &str) -> String {
    let body = phrase
        .split_whitespace()
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join(r"\s+");
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let start = if is_word(phrase.chars().next()) {
        r"\b"
    } else {
        ""
    };
    let end = if is_word(phrase.chars().last()) {
        r"\b"
    } else {
        ""
    };
    format!("{start}{body}{end}")
}

impl Corrections {
    /// Compiles `list`. Blank entries are skipped, and so is a "heard as" identical
    /// to its correct spelling (a case-only fix like "github" -> "GitHub" is kept).
    /// When two entries claim the same "heard as", the first wins.
    pub fn new(list: &[WordCorrection]) -> Self {
        let mut replacements = HashMap::new();
        let mut glossary: Vec<String> = Vec::new();
        for c in list {
            let correct = c.correct.trim();
            if correct.is_empty() {
                continue;
            }
            if !glossary.iter().any(|g| g.eq_ignore_ascii_case(correct)) {
                glossary.push(correct.to_owned());
            }
            for heard in &c.heard_as {
                let key = normalise(heard);
                let same = heard.split_whitespace().eq(correct.split_whitespace());
                if key.is_empty() || same {
                    continue;
                }
                replacements
                    .entry(key)
                    .or_insert_with(|| correct.to_owned());
            }
        }
        let mut keys: Vec<&String> = replacements.keys().collect();
        // Longest first, so "veil r" wins over "veil"; then alphabetical, for stability.
        keys.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        let pattern = if keys.is_empty() {
            None
        } else {
            let alternation = keys
                .iter()
                .map(|k| phrase_pattern(k))
                .collect::<Vec<_>>()
                .join("|");
            // Escaped input always compiles; a failure would only mean a size limit.
            match Regex::new(&format!("(?iu)(?:{alternation})")) {
                Ok(r) => Some(r),
                Err(e) => {
                    tracing::warn!(error = %e, "word corrections could not be compiled");
                    None
                }
            }
        };
        Self {
            pattern,
            replacements,
            glossary,
        }
    }

    /// The correct spellings, for the notes prompt.
    pub fn glossary(&self) -> &[String] {
        &self.glossary
    }

    /// Whether there are no rules and no glossary.
    pub fn is_empty(&self) -> bool {
        self.glossary.is_empty()
    }

    /// `text` with every "heard as" replaced by its correct spelling.
    pub fn apply<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let Some(re) = &self.pattern else {
            return Cow::Borrowed(text);
        };
        re.replace_all(text, |c: &Captures<'_>| {
            let m = &c[0];
            self.replacements
                .get(&normalise(m))
                .cloned()
                .unwrap_or_else(|| m.to_owned())
        })
    }

    /// Like [`Corrections::apply`], but leaves fenced code blocks (```` ``` ```` or
    /// `~~~`) and inline code spans unchanged.
    pub fn apply_markdown(&self, markdown: &str) -> String {
        if self.pattern.is_none() {
            return markdown.to_owned();
        }
        let mut out = String::with_capacity(markdown.len());
        let mut fence: Option<&str> = None;
        for line in markdown.split_inclusive('\n') {
            let trimmed = line.trim_start();
            let marker = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m));
            match (fence, marker) {
                (None, Some(m)) => {
                    fence = Some(m);
                    out.push_str(line);
                }
                (Some(open), Some(m)) if open == m => {
                    fence = None;
                    out.push_str(line);
                }
                (Some(_), _) => out.push_str(line),
                (None, None) => out.push_str(&self.apply_outside_code_spans(line)),
            }
        }
        out
    }

    /// Applies the rules to the parts of `line` outside backtick code spans.
    fn apply_outside_code_spans(&self, line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        let mut rest = line;
        while let Some(open) = rest.find('`') {
            out.push_str(&self.apply(&rest[..open]));
            let ticks = rest[open..].chars().take_while(|c| *c == '`').count();
            let delim = &rest[open..open + ticks];
            let after = &rest[open + ticks..];
            match after.find(delim) {
                Some(close) => {
                    let end = open + ticks + close + ticks;
                    out.push_str(&rest[open..end]);
                    rest = &rest[end..];
                }
                None => {
                    // An unclosed backtick is plain text.
                    out.push_str(delim);
                    rest = after;
                }
            }
        }
        out.push_str(&self.apply(rest));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(list: &[(&str, &[&str])]) -> Corrections {
        Corrections::new(
            &list
                .iter()
                .map(|(c, h)| WordCorrection {
                    correct: (*c).into(),
                    heard_as: h.iter().map(|s| (*s).into()).collect(),
                })
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn replaces_whole_words_ignoring_case() {
        let c = rules(&[("Veilr", &["veiler", "vailer"])]);
        assert_eq!(
            c.apply("Veiler is great; I use vailer daily. Veilers? no."),
            "Veilr is great; I use Veilr daily. Veilers? no."
        );
    }

    #[test]
    fn phrases_match_any_spacing_and_longest_wins() {
        let c = rules(&[
            ("Veilr", &["veil r", "veil"]),
            ("Kubernetes", &["cooper netties"]),
        ]);
        assert_eq!(
            c.apply("Run veil  r on Cooper\nNetties, then veil."),
            "Run Veilr on Kubernetes, then Veilr."
        );
    }

    #[test]
    fn symbols_at_the_edges_still_match() {
        let c = rules(&[("C#", &["c sharp"]), ("F#", &["f-sharp"])]);
        assert_eq!(c.apply("I like c sharp and F-Sharp."), "I like C# and F#.");
    }

    #[test]
    fn nothing_to_do_borrows() {
        let c = rules(&[("Veilr", &["veiler"])]);
        assert!(matches!(c.apply("nothing here"), Cow::Borrowed(_)));
        assert!(matches!(
            Corrections::default().apply("x"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn blanks_and_self_rules_are_skipped() {
        let c = rules(&[("", &["x"]), ("Veilr", &["", " ", "Veilr"]), ("veilr", &[])]);
        assert_eq!(c.glossary(), ["Veilr"]);
        assert_eq!(c.apply("veilr x"), "veilr x");
        assert!(c.pattern.is_none());
        assert!(Corrections::new(&[]).is_empty());
    }

    #[test]
    fn case_only_fixes_work() {
        let c = rules(&[("GitHub", &["github"])]);
        assert_eq!(
            c.apply("Push to github or GITHUB or GitHub."),
            "Push to GitHub or GitHub or GitHub."
        );
    }

    #[test]
    fn first_rule_wins_on_a_clash() {
        let c = rules(&[("Veilr", &["veiler"]), ("Valor", &["veiler"])]);
        assert_eq!(c.apply("veiler"), "Veilr");
        assert_eq!(c.glossary(), ["Veilr", "Valor"]);
    }

    #[test]
    fn regex_characters_are_literal() {
        let c = rules(&[("Node.js", &["node js", "node.*"])]);
        assert_eq!(
            c.apply("node js and nodeXjs and node.*"),
            "Node.js and nodeXjs and Node.js"
        );
    }

    #[test]
    fn markdown_code_is_left_alone() {
        let c = rules(&[("Veilr", &["veiler"])]);
        let md = "## Key points\n- veiler ships `veiler --help` and ``a ` veiler``\n\n```sh\nveiler run\n```\n- veiler again, unclosed ` veiler\n";
        assert_eq!(
            c.apply_markdown(md),
            "## Key points\n- Veilr ships `veiler --help` and ``a ` veiler``\n\n```sh\nveiler run\n```\n- Veilr again, unclosed ` Veilr\n"
        );
    }
}
