//! Echo detection (STT-011).
//!
//! Without headphones, the microphone picks up what the other side says through the
//! speakers, so the same words show up twice: once on "Them" (system audio) and once on
//! "You" (mic). A "You" final is marked as a probable echo when it closely matches
//! "Them" speech from within [`EchoConfig::window_ms`] of it: normalised text
//! similarity at or above [`EchoConfig::threshold`]. Echo segments are kept in the
//! transcript and database but left out of AI context.
//!
//! The two channels are transcribed separately, so either final can arrive first.
//! [`EchoDetector::observe`] handles both orders: a "You" final is checked against the
//! "Them" finals already seen, and a "Them" final reports the earlier "You" finals it
//! turns into echoes.
//!
//! Similarity is `1 - levenshtein / longer_length` over normalised characters
//! (lower case, letters and digits only, single spaces). The two channels may split
//! speech into different segments, so a "You" final is also compared with all nearby
//! "Them" text joined together.

use std::collections::VecDeque;

use veilr_contract::{Channel, Segment, SegmentId, SessionId};

/// Echo-detection settings (STT-011).
#[derive(Debug, Clone)]
pub struct EchoConfig {
    /// Largest gap between the two segments' time spans, in ms.
    pub window_ms: u64,
    /// Smallest normalised similarity that counts as an echo, 0..=1.
    pub threshold: f64,
    /// "You" finals shorter than this (normalised characters) are never marked. Short
    /// replies like "yes" or "okay" often overlap the other side's words for real, and
    /// losing them from context would hurt more than keeping a short echo.
    pub min_chars: usize,
}

impl Default for EchoConfig {
    fn default() -> Self {
        Self {
            window_ms: 2_000,
            threshold: 0.85,
            min_chars: 6,
        }
    }
}

/// What [`EchoDetector::observe`] decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EchoVerdict {
    /// The observed segment ("You") is a probable echo.
    pub is_echo: bool,
    /// Earlier "You" finals that the observed "Them" segment shows to be echoes.
    pub earlier_echoes: Vec<SegmentId>,
}

#[derive(Debug, Clone)]
struct Seen {
    id: SegmentId,
    start: u64,
    end: u64,
    norm: String,
    /// Characters in `norm`.
    chars: usize,
    is_echo: bool,
}

/// Longest text compared, in characters. Longer finals are cut, which keeps the
/// quadratic edit distance cheap; a match over the first 1,000 characters is plenty.
const MAX_COMPARE_CHARS: usize = 1_000;
/// Finals kept per channel for matching.
const MAX_SEEN: usize = 64;
/// Finals that ended this long before the newest one are forgotten.
const FORGET_AFTER_MS: u64 = 60_000;

/// Remembers recent finals of both channels and flags "You" echoes.
#[derive(Debug, Default)]
pub struct EchoDetector {
    cfg: EchoConfig,
    session: Option<SessionId>,
    you: VecDeque<Seen>,
    them: VecDeque<Seen>,
}

impl EchoDetector {
    /// A detector with the given settings.
    pub fn new(cfg: EchoConfig) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    /// The session being tracked.
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// Forgets everything, for a new session.
    pub fn reset(&mut self, session: Option<SessionId>) {
        self.session = session;
        self.you.clear();
        self.them.clear();
    }

    /// Checks a new final against the other channel and remembers it.
    pub fn observe(&mut self, seg: &Segment) -> EchoVerdict {
        let norm = normalise(&seg.text);
        let seen = Seen {
            id: seg.id,
            start: seg.t_start_ms,
            end: seg.t_end_ms.max(seg.t_start_ms),
            chars: norm.chars().count(),
            norm,
            is_echo: seg.is_echo,
        };
        let mut verdict = EchoVerdict::default();
        match seg.channel {
            Channel::You => {
                if !seen.is_echo && self.matches_them(&seen) {
                    verdict.is_echo = true;
                }
                let mut seen = seen;
                seen.is_echo |= verdict.is_echo;
                push(&mut self.you, seen);
            }
            Channel::Them => {
                // Only "You" finals near this one can have changed verdict.
                let candidates: Vec<usize> = (0..self.you.len())
                    .filter(|&i| {
                        let you = &self.you[i];
                        !you.is_echo && gap_ms(you, &seen) <= self.cfg.window_ms
                    })
                    .collect();
                push(&mut self.them, seen);
                for i in candidates {
                    if self.matches_them(&self.you[i]) {
                        self.you[i].is_echo = true;
                        verdict.earlier_echoes.push(self.you[i].id);
                    }
                }
            }
        }
        self.forget_old();
        verdict
    }

    fn matches_them(&self, you: &Seen) -> bool {
        if you.chars < self.cfg.min_chars {
            return false;
        }
        let close_enough = |norm: &str, chars: usize| {
            similarity_upper_bound(you.chars, chars) >= self.cfg.threshold
                && similarity(&you.norm, norm) >= self.cfg.threshold
        };
        let near: Vec<&Seen> = self
            .them
            .iter()
            .filter(|t| gap_ms(you, t) <= self.cfg.window_ms)
            .collect();
        if near.iter().any(|t| close_enough(&t.norm, t.chars)) {
            return true;
        }
        if near.len() > 1 {
            let joined = near
                .iter()
                .map(|t| t.norm.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let chars = joined.chars().count();
            return close_enough(&joined, chars);
        }
        false
    }

    fn forget_old(&mut self) {
        let newest = self
            .you
            .iter()
            .chain(self.them.iter())
            .map(|s| s.end)
            .max()
            .unwrap_or(0);
        let cutoff = newest.saturating_sub(FORGET_AFTER_MS);
        self.you.retain(|s| s.end >= cutoff);
        self.them.retain(|s| s.end >= cutoff);
    }
}

fn push(q: &mut VecDeque<Seen>, s: Seen) {
    q.push_back(s);
    while q.len() > MAX_SEEN {
        q.pop_front();
    }
}

/// Gap between two time spans; 0 when they overlap.
fn gap_ms(a: &Seen, b: &Seen) -> u64 {
    b.start
        .saturating_sub(a.end)
        .max(a.start.saturating_sub(b.end))
}

/// Lower case, letters and digits only, words separated by single spaces.
pub fn normalise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.extend(c.to_lowercase());
        } else if c != '\'' && c != '’' {
            // Apostrophes join ("don't" == "dont"); everything else separates words.
            pending_space = true;
        }
    }
    out
}

/// `1 - levenshtein(a, b) / max(len)` over characters, 0..=1. Two empty strings are
/// identical (1.0).
pub fn similarity(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().take(MAX_COMPARE_CHARS).collect();
    let b: Vec<char> = b.chars().take(MAX_COMPARE_CHARS).collect();
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    if a.len().min(b.len()) == 0 {
        return 0.0;
    }
    let dist = levenshtein(&a, &b);
    1.0 - dist as f64 / longest as f64
}

/// Upper bound of [`similarity`] from the character counts alone: the edit distance is
/// at least the length difference. Used to skip the quadratic work for pairs that
/// can't reach the threshold.
pub fn similarity_upper_bound(a_len: usize, b_len: usize) -> f64 {
    let longest = a_len.max(b_len);
    if longest == 0 {
        1.0
    } else {
        a_len.min(b_len) as f64 / longest as f64
    }
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use veilr_contract::SttEngineId;

    fn seg(channel: Channel, start_ms: u64, end_ms: u64, text: &str) -> Segment {
        Segment {
            id: SegmentId::new(),
            session_id: SessionId::new(),
            channel,
            t_start_ms: start_ms,
            t_end_ms: end_ms,
            text: text.into(),
            engine: SttEngineId::WhisperLocal,
            is_echo: false,
        }
    }

    const LINE: &str = "Can you walk me through the quarterly numbers?";

    #[test]
    fn normalises_case_punctuation_and_spacing() {
        assert_eq!(normalise("  Hello,   World!! "), "hello world");
        assert_eq!(normalise("Don't — stop"), "dont stop");
        assert_eq!(normalise("Q3: 12.5%"), "q3 12 5");
        assert_eq!(normalise("¿Qué TAL?"), "qué tal");
    }

    #[test]
    fn similarity_is_one_for_equal_and_drops_with_edits() {
        assert_eq!(similarity("abc", "abc"), 1.0);
        assert_eq!(similarity("", ""), 1.0);
        assert_eq!(similarity("abc", ""), 0.0);
        let s = similarity("kitten", "sitting");
        assert!((s - (1.0 - 3.0 / 7.0)).abs() < 1e-9, "{s}");
        assert!(similarity_upper_bound(3, 10) < 0.85);
    }

    #[test]
    fn you_after_them_with_the_same_words_is_an_echo() {
        let mut d = EchoDetector::default();
        assert_eq!(
            d.observe(&seg(Channel::Them, 1_000, 4_000, LINE)),
            EchoVerdict::default()
        );
        // Slightly different transcription of the echo, a little later.
        let v = d.observe(&seg(
            Channel::You,
            1_300,
            4_400,
            "can you walk me through the quarterly number",
        ));
        assert!(v.is_echo);
    }

    #[test]
    fn you_before_them_is_flagged_when_them_arrives() {
        let mut d = EchoDetector::default();
        let you = seg(Channel::You, 1_200, 4_200, LINE);
        assert!(!d.observe(&you).is_echo);
        let v = d.observe(&seg(Channel::Them, 1_000, 4_000, LINE));
        assert!(!v.is_echo);
        assert_eq!(v.earlier_echoes, vec![you.id]);
        // Not reported twice.
        let again = d.observe(&seg(Channel::Them, 4_100, 6_000, LINE));
        assert!(again.earlier_echoes.is_empty());
    }

    #[test]
    fn near_miss_below_the_threshold_is_not_an_echo() {
        let mut d = EchoDetector::default();
        d.observe(&seg(Channel::Them, 1_000, 4_000, LINE));
        // The user answers with overlapping words: similar, but well under 0.85.
        let v = d.observe(&seg(
            Channel::You,
            4_500,
            7_000,
            "Sure, I can walk you through the quarterly plan.",
        ));
        assert!(!v.is_echo);
    }

    #[test]
    fn same_words_outside_the_two_second_window_are_not_an_echo() {
        let mut d = EchoDetector::default();
        d.observe(&seg(Channel::Them, 1_000, 4_000, LINE));
        // Starts 2.1 s after "Them" ended: the user repeating the question back.
        assert!(!d.observe(&seg(Channel::You, 6_100, 9_000, LINE)).is_echo);
        // Exactly 2 s after: still in the window.
        assert!(d.observe(&seg(Channel::You, 6_000, 9_000, LINE)).is_echo);
    }

    #[test]
    fn split_segments_are_matched_joined() {
        let mut d = EchoDetector::default();
        d.observe(&seg(Channel::Them, 1_000, 2_500, "Can you walk me"));
        d.observe(&seg(
            Channel::Them,
            2_600,
            4_000,
            "through the quarterly numbers?",
        ));
        assert!(d.observe(&seg(Channel::You, 1_100, 4_100, LINE)).is_echo);
    }

    #[test]
    fn short_replies_are_never_marked() {
        let mut d = EchoDetector::default();
        d.observe(&seg(Channel::Them, 1_000, 1_500, "Yes."));
        assert!(!d.observe(&seg(Channel::You, 1_000, 1_500, "yes")).is_echo);
    }

    #[test]
    fn them_finals_are_never_marked() {
        let mut d = EchoDetector::default();
        d.observe(&seg(
            Channel::You,
            1_000,
            4_000,
            "I said something first today",
        ));
        let v = d.observe(&seg(
            Channel::Them,
            9_000,
            12_000,
            "I said something first today",
        ));
        assert!(!v.is_echo);
        assert!(v.earlier_echoes.is_empty(), "too far apart");
    }
}
