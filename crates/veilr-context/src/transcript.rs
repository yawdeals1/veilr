//! The in-memory transcript of the active session (TRN-001, TRN-004, REL-005).
//!
//! [`TranscriptStore`] keeps the most recent final segments in time order and answers
//! windowed reads ("last N seconds", "last N segments", "full session") with an
//! optional token cap. Everything is also persisted to SQLite by [`LiveTranscript`], so
//! the in-memory copy is only a window: once it holds more than
//! [`TranscriptConfig::max_segments`] segments or [`TranscriptConfig::max_chars`]
//! characters, the oldest segments are dropped from memory (they stay in the database).
//! That keeps memory flat in long sessions (REL-005). Reads that reach back past the
//! dropped part report `truncated`; Recap and Notes then rely on rolling summaries
//! (CTX-004).
//!
//! [`LiveTranscript`] is the [`TranscriptSink`] the audio pipeline pushes into: each
//! final segment is checked for echo ([`crate::echo`]), added to the store and queued
//! for persistence, without blocking.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use veilr_contract::{Channel, Segment, SegmentId, SessionId, TranscriptEvent, TranscriptSink};
use veilr_store::DbWriter;

use crate::echo::{EchoConfig, EchoDetector};
use crate::tokens;

/// Formats one segment as a transcript line, `[mm:ss] Them: text` (CTX-005). Minutes
/// keep counting past 59 (`[75:02]`), so lines stay sortable within a session.
pub fn format_line(seg: &Segment) -> String {
    let secs = seg.t_start_ms / 1000;
    let who = match seg.channel {
        Channel::You => "You",
        Channel::Them => "Them",
    };
    format!(
        "[{:02}:{:02}] {who}: {}",
        secs / 60,
        secs % 60,
        seg.text.trim()
    )
}

/// Which part of the transcript to read (TRN-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptWindow {
    /// Segments that end within the last N seconds before the reference time.
    LastSecs(u32),
    /// The last N segments.
    LastSegments(usize),
    /// The whole session (as far as memory holds it).
    Full,
}

/// Limits for the in-memory window (REL-005).
#[derive(Debug, Clone)]
pub struct TranscriptConfig {
    /// Most segments kept in memory.
    pub max_segments: usize,
    /// Most characters of segment text kept in memory.
    pub max_chars: usize,
}

impl Default for TranscriptConfig {
    fn default() -> Self {
        // About 2 to 3 hours of two-sided conversation and a few MB at most; far more
        // than the largest token budget can use.
        Self {
            max_segments: 6_000,
            max_chars: 1_500_000,
        }
    }
}

/// The result of a windowed read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowRead {
    /// Segments in time order. Echo segments are left out (STT-011).
    pub segments: Vec<Segment>,
    /// Tokens of each segment's line, parallel to `segments`.
    pub line_tokens: Vec<usize>,
    /// Older segments in the window were left out: by the token cap, or because they
    /// are no longer in memory.
    pub truncated: bool,
    /// Tokens of the returned segments formatted with [`format_line`], one per line.
    pub tokens: usize,
}

#[derive(Debug, Clone)]
struct Entry {
    seg: Segment,
    /// Tokens of `format_line(seg)` plus its newline.
    tokens: usize,
}

#[derive(Debug, Default)]
struct Inner {
    session: Option<SessionId>,
    entries: VecDeque<Entry>,
    chars: usize,
    /// Segments of this session were dropped from memory.
    evicted: bool,
}

/// Time-ordered final segments of the active session (TRN-001).
#[derive(Debug, Default)]
pub struct TranscriptStore {
    cfg: TranscriptConfig,
    inner: Mutex<Inner>,
}

impl TranscriptStore {
    /// An empty store with default limits.
    pub fn new() -> Self {
        Self::with_config(TranscriptConfig::default())
    }

    /// An empty store with custom limits.
    pub fn with_config(cfg: TranscriptConfig) -> Self {
        Self {
            cfg,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock can't leave `Inner` half-updated in a way
        // that matters (worst case one segment is missing), so recover the guard.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Clears the store for a new session.
    pub fn reset(&self, session: Option<SessionId>) {
        let mut g = self.lock();
        *g = Inner {
            session,
            ..Inner::default()
        };
    }

    /// The session whose segments are held.
    pub fn session(&self) -> Option<SessionId> {
        self.lock().session
    }

    /// Adds a final segment in time order. A segment from a different session than the
    /// one held starts a new transcript. Re-adding an id already held replaces it.
    pub fn insert(&self, seg: Segment) {
        let tokens = tokens::count(&format_line(&seg)) + 1;
        let mut g = self.lock();
        if g.session != Some(seg.session_id) {
            *g = Inner {
                session: Some(seg.session_id),
                ..Inner::default()
            };
        }
        if let Some(i) = g.entries.iter().rposition(|e| e.seg.id == seg.id) {
            if let Some(old) = g.entries.remove(i) {
                g.chars -= old.seg.text.len();
            }
        }
        // Segments arrive roughly in order, so search from the back.
        let pos = g
            .entries
            .iter()
            .rposition(|e| e.seg.t_start_ms <= seg.t_start_ms)
            .map_or(0, |i| i + 1);
        g.chars += seg.text.len();
        g.entries.insert(pos, Entry { seg, tokens });
        while g.entries.len() > self.cfg.max_segments || g.chars > self.cfg.max_chars {
            match g.entries.pop_front() {
                Some(old) => {
                    g.chars -= old.seg.text.len();
                    g.evicted = true;
                }
                None => break,
            }
        }
    }

    /// Marks held segments as echoes. Returns how many were found.
    pub fn mark_echo(&self, ids: &[SegmentId]) -> usize {
        let mut g = self.lock();
        let mut n = 0;
        for e in g.entries.iter_mut() {
            if ids.contains(&e.seg.id) && !e.seg.is_echo {
                e.seg.is_echo = true;
                n += 1;
            }
        }
        n
    }

    /// Number of segments in memory (including echoes).
    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    /// No segments in memory.
    pub fn is_empty(&self) -> bool {
        self.lock().entries.is_empty()
    }

    /// Characters of segment text in memory.
    pub fn chars(&self) -> usize {
        self.lock().chars
    }

    /// Approximate heap use of the held segments, in bytes.
    pub fn approx_bytes(&self) -> usize {
        let g = self.lock();
        g.entries.capacity() * std::mem::size_of::<Entry>()
            + g.entries
                .iter()
                .map(|e| e.seg.text.capacity())
                .sum::<usize>()
    }

    /// End of the newest segment, in ms since the session started.
    pub fn latest_ms(&self) -> Option<u64> {
        self.lock().entries.iter().map(|e| e.seg.t_end_ms).max()
    }

    /// Every held segment, including echoes, in time order.
    pub fn snapshot(&self) -> Vec<Segment> {
        self.lock().entries.iter().map(|e| e.seg.clone()).collect()
    }

    /// Replaces the store's content with `segments` of `session` (resuming a session
    /// after a crash, SES-003). The memory limits apply as for inserts.
    pub fn load(&self, session: SessionId, segments: Vec<Segment>) {
        self.reset(Some(session));
        for s in segments.into_iter().filter(|s| s.session_id == session) {
            self.insert(s);
        }
    }

    /// Non-echo segments that start in `from_ms..to_ms`, in time order (for rolling
    /// summaries, CTX-004).
    pub fn range(&self, from_ms: u64, to_ms: u64) -> Vec<Segment> {
        self.lock()
            .entries
            .iter()
            .filter(|e| !e.seg.is_echo && e.seg.t_start_ms >= from_ms && e.seg.t_start_ms < to_ms)
            .map(|e| e.seg.clone())
            .collect()
    }

    /// Non-echo segments that start at or after `from_ms`, keeping at most `token_cap`
    /// tokens (the newest lines win). `truncated` is set when the cap cut lines, or when
    /// segments after `from_ms` are no longer in memory. Recap and Notes use this for
    /// the raw transcript after the last rolling summary (CTX-004).
    pub fn read_from(&self, from_ms: u64, token_cap: Option<usize>) -> WindowRead {
        let g = self.lock();
        let oldest = g.entries.front().map_or(0, |e| e.seg.t_start_ms);
        let mut truncated = g.evicted && from_ms < oldest;
        let mut used = 0;
        let mut out = Vec::new();
        let mut line_tokens = Vec::new();
        for e in g
            .entries
            .iter()
            .rev()
            .filter(|e| !e.seg.is_echo && e.seg.t_start_ms >= from_ms)
        {
            if let Some(cap) = token_cap {
                if used + e.tokens > cap {
                    truncated = true;
                    break;
                }
            }
            used += e.tokens;
            out.push(e.seg.clone());
            line_tokens.push(e.tokens);
        }
        out.reverse();
        line_tokens.reverse();
        WindowRead {
            segments: out,
            line_tokens,
            truncated,
            tokens: used,
        }
    }

    /// Reads a window, measured back from the newest segment, keeping at most
    /// `token_cap` tokens (the newest lines win).
    pub fn read(&self, window: TranscriptWindow, token_cap: Option<usize>) -> WindowRead {
        self.read_at(window, None, token_cap)
    }

    /// Like [`TranscriptStore::read`], with [`TranscriptWindow::LastSecs`] measured back
    /// from `now_ms` (ms since the session started) instead of the newest segment.
    pub fn read_at(
        &self,
        window: TranscriptWindow,
        now_ms: Option<u64>,
        token_cap: Option<usize>,
    ) -> WindowRead {
        let g = self.lock();
        let live = || g.entries.iter().filter(|e| !e.seg.is_echo);

        // Newest first, so the token cap keeps the most recent lines.
        let (candidates, mut truncated): (Vec<&Entry>, bool) = match window {
            TranscriptWindow::Full => (live().rev().collect(), g.evicted),
            TranscriptWindow::LastSegments(n) => {
                let all = live().count();
                (live().rev().take(n).collect(), n > all && g.evicted)
            }
            TranscriptWindow::LastSecs(secs) => {
                let reference = now_ms.or_else(|| g.entries.iter().map(|e| e.seg.t_end_ms).max());
                match reference {
                    None => (Vec::new(), false),
                    Some(r) => {
                        let from = r.saturating_sub(u64::from(secs) * 1000);
                        let picked: Vec<&Entry> =
                            live().rev().filter(|e| e.seg.t_end_ms >= from).collect();
                        // The window reaches back before the oldest segment held.
                        let oldest = g.entries.front().map_or(0, |e| e.seg.t_start_ms);
                        (picked, g.evicted && from < oldest)
                    }
                }
            }
        };

        let mut used = 0;
        let mut out = Vec::with_capacity(candidates.len());
        let mut line_tokens = Vec::with_capacity(candidates.len());
        for e in candidates {
            if let Some(cap) = token_cap {
                if used + e.tokens > cap {
                    truncated = true;
                    break;
                }
            }
            used += e.tokens;
            out.push(e.seg.clone());
            line_tokens.push(e.tokens);
        }
        out.reverse();
        line_tokens.reverse();
        WindowRead {
            segments: out,
            line_tokens,
            truncated,
            tokens: used,
        }
    }
}

/// One formatted transcript line with its token count, as the context builder uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptLine {
    /// The line, formatted with [`format_line`].
    pub text: String,
    /// Tokens of the line plus its newline.
    pub tokens: usize,
}

impl TranscriptLine {
    /// Formats a segment and counts its tokens.
    pub fn from_segment(seg: &Segment) -> Self {
        let text = format_line(seg);
        let tokens = tokens::count(&text) + 1;
        Self { text, tokens }
    }

    /// Formats a list of segments, leaving out echoes (STT-011). Counts tokens for
    /// each; prefer [`WindowRead::lines`], which reuses the counts made on insert.
    pub fn from_segments(segments: &[Segment]) -> Vec<Self> {
        segments
            .iter()
            .filter(|s| !s.is_echo)
            .map(Self::from_segment)
            .collect()
    }
}

impl WindowRead {
    /// The segments as formatted lines, with the token counts made when they were
    /// inserted (so building context doesn't tokenise the transcript again, PER-003).
    pub fn lines(&self) -> Vec<TranscriptLine> {
        self.segments
            .iter()
            .zip(&self.line_tokens)
            .map(|(s, &tokens)| TranscriptLine {
                text: format_line(s),
                tokens,
            })
            .collect()
    }

    /// Whether any returned segment is "Them" speech (MOD-001).
    pub fn has_them(&self) -> bool {
        self.segments.iter().any(|s| s.channel == Channel::Them)
    }
}

/// Where [`LiveTranscript`] persists finals. Implemented for [`DbWriter`]; tests use
/// their own.
pub trait SegmentPersister: Send + Sync {
    /// Queues a final segment for persistence. Must not block.
    fn persist(&self, seg: Segment);
    /// Marks already-queued segments as echoes (STT-011). Must not block.
    fn mark_echo(&self, ids: Vec<SegmentId>);
}

impl SegmentPersister for DbWriter {
    fn persist(&self, seg: Segment) {
        if let Err(e) = self.write_segment(seg) {
            tracing::error!(error = %e, "could not queue a transcript segment");
        }
    }

    fn mark_echo(&self, ids: Vec<SegmentId>) {
        // Queued behind the segments themselves, so the rows exist by the time it runs.
        let queued = self.submit(move |conn| veilr_store::segments::mark_echo(conn, &ids));
        if let Err(e) = queued {
            tracing::error!(error = %e, "could not queue an echo update");
        }
    }
}

/// The [`TranscriptSink`] for the active session: echo check, in-memory window and
/// persistence of every final segment (TRN-001, TRN-002, STT-011).
///
/// Partials are ignored here: they only drive the live caption, which the audio
/// pipeline emits to the UI itself (TRN-003).
pub struct LiveTranscript {
    store: Arc<TranscriptStore>,
    persister: Option<Arc<dyn SegmentPersister>>,
    echo: Mutex<EchoDetector>,
}

impl LiveTranscript {
    /// A sink that fills `store` and persists through `persister` (`None` keeps the
    /// transcript in memory only, for the dev CLI and tests).
    pub fn new(store: Arc<TranscriptStore>, persister: Option<Arc<dyn SegmentPersister>>) -> Self {
        Self::with_echo(store, persister, EchoConfig::default())
    }

    /// Like [`LiveTranscript::new`] with custom echo-detection settings.
    pub fn with_echo(
        store: Arc<TranscriptStore>,
        persister: Option<Arc<dyn SegmentPersister>>,
        echo: EchoConfig,
    ) -> Self {
        Self {
            store,
            persister,
            echo: Mutex::new(EchoDetector::new(echo)),
        }
    }

    /// The store this sink fills.
    pub fn store(&self) -> &Arc<TranscriptStore> {
        &self.store
    }

    fn on_final(&self, mut seg: Segment) {
        let earlier_echoes = {
            let mut echo = self.echo.lock().unwrap_or_else(|e| e.into_inner());
            if echo.session() != Some(seg.session_id) {
                echo.reset(Some(seg.session_id));
            }
            let verdict = echo.observe(&seg);
            seg.is_echo |= verdict.is_echo;
            verdict.earlier_echoes
        };
        self.store.insert(seg.clone());
        if let Some(p) = &self.persister {
            p.persist(seg);
        }
        if !earlier_echoes.is_empty() {
            self.store.mark_echo(&earlier_echoes);
            if let Some(p) = &self.persister {
                p.mark_echo(earlier_echoes);
            }
        }
    }
}

impl TranscriptSink for LiveTranscript {
    fn push(&self, ev: TranscriptEvent) {
        match ev {
            TranscriptEvent::Final(seg) => self.on_final(seg),
            TranscriptEvent::Partial { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veilr_contract::SttEngineId;

    fn seg(session: SessionId, channel: Channel, start_s: u64, text: &str) -> Segment {
        Segment {
            id: SegmentId::new(),
            session_id: session,
            channel,
            t_start_ms: start_s * 1000,
            t_end_ms: start_s * 1000 + 1500,
            text: text.into(),
            engine: SttEngineId::WhisperLocal,
            is_echo: false,
        }
    }

    fn texts(r: &WindowRead) -> Vec<&str> {
        r.segments.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn formats_lines_per_ctx_005() {
        let s = SessionId::new();
        assert_eq!(
            format_line(&seg(s, Channel::Them, 65, "  How are you? ")),
            "[01:05] Them: How are you?"
        );
        assert_eq!(
            format_line(&seg(s, Channel::You, 4_502, "Fine.")),
            "[75:02] You: Fine."
        );
    }

    #[test]
    fn keeps_time_order_when_finals_arrive_out_of_order() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        store.insert(seg(s, Channel::Them, 10, "b"));
        store.insert(seg(s, Channel::You, 5, "a"));
        store.insert(seg(s, Channel::Them, 20, "c"));
        let all = store.read(TranscriptWindow::Full, None);
        assert_eq!(texts(&all), ["a", "b", "c"]);
        assert!(!all.truncated);
    }

    #[test]
    fn reinserting_an_id_replaces_it() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        let mut a = seg(s, Channel::Them, 1, "first");
        store.insert(a.clone());
        a.text = "second".into();
        store.insert(a);
        assert_eq!(texts(&store.read(TranscriptWindow::Full, None)), ["second"]);
        assert_eq!(store.chars(), "second".len());
    }

    #[test]
    fn last_secs_is_measured_from_the_newest_segment_or_now() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        for (t, txt) in [(0, "a"), (60, "b"), (100, "c"), (150, "d")] {
            store.insert(seg(s, Channel::Them, t, txt));
        }
        // Newest ends at 151.5 s; 90 s back is 61.5 s: "b" ends at 61.5 s, included.
        assert_eq!(
            texts(&store.read(TranscriptWindow::LastSecs(90), None)),
            ["b", "c", "d"]
        );
        // Measured from 300 s, nothing ends after 210 s.
        assert!(store
            .read_at(TranscriptWindow::LastSecs(90), Some(300_000), None)
            .segments
            .is_empty());
        assert_eq!(
            texts(&store.read_at(TranscriptWindow::LastSecs(90), Some(190_000), None)),
            ["c", "d"]
        );
        assert_eq!(
            texts(&store.read_at(TranscriptWindow::LastSecs(90), Some(200_000), None)),
            ["d"]
        );
    }

    #[test]
    fn last_segments_and_full() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        for t in 0..10 {
            store.insert(seg(s, Channel::Them, t * 3, &format!("s{t}")));
        }
        assert_eq!(
            texts(&store.read(TranscriptWindow::LastSegments(3), None)),
            ["s7", "s8", "s9"]
        );
        assert_eq!(
            store
                .read(TranscriptWindow::LastSegments(50), None)
                .segments
                .len(),
            10
        );
        assert_eq!(store.read(TranscriptWindow::Full, None).segments.len(), 10);
    }

    #[test]
    fn token_cap_keeps_the_newest_lines() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        for t in 0..20 {
            store.insert(seg(
                s,
                Channel::Them,
                t * 3,
                "a fairly ordinary sentence of speech",
            ));
        }
        let all = store.read(TranscriptWindow::Full, None);
        let per_line = all.tokens / 20;
        let capped = store.read(TranscriptWindow::Full, Some(per_line * 5));
        assert_eq!(capped.segments.len(), 5);
        assert!(capped.truncated);
        assert!(capped.tokens <= per_line * 5);
        assert_eq!(capped.segments.last(), all.segments.last());
    }

    #[test]
    fn echoes_are_left_out_of_reads() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        let a = seg(s, Channel::Them, 1, "hello there");
        let mut b = seg(s, Channel::You, 1, "hello there");
        b.is_echo = true;
        let c = seg(s, Channel::You, 5, "hi");
        store.insert(a);
        store.insert(b);
        store.insert(c.clone());
        assert_eq!(
            texts(&store.read(TranscriptWindow::Full, None)),
            ["hello there", "hi"]
        );
        assert_eq!(store.mark_echo(&[c.id]), 1);
        assert_eq!(
            texts(&store.read(TranscriptWindow::Full, None)),
            ["hello there"]
        );
        assert_eq!(store.len(), 3);
    }

    #[test]
    fn a_new_session_starts_a_new_transcript() {
        let store = TranscriptStore::new();
        store.insert(seg(SessionId::new(), Channel::Them, 1, "old"));
        let s2 = SessionId::new();
        store.insert(seg(s2, Channel::Them, 1, "new"));
        assert_eq!(store.session(), Some(s2));
        assert_eq!(texts(&store.read(TranscriptWindow::Full, None)), ["new"]);
    }

    #[test]
    fn eviction_caps_memory_and_reports_truncation() {
        let s = SessionId::new();
        let store = TranscriptStore::with_config(TranscriptConfig {
            max_segments: 5,
            max_chars: 1_000,
        });
        for t in 0..8 {
            store.insert(seg(s, Channel::Them, t * 10, &format!("s{t}")));
        }
        assert_eq!(store.len(), 5);
        let full = store.read(TranscriptWindow::Full, None);
        assert_eq!(texts(&full), ["s3", "s4", "s5", "s6", "s7"]);
        assert!(full.truncated, "older segments are only in the database");
        // A short window inside what is held is complete.
        assert!(!store.read(TranscriptWindow::LastSecs(15), None).truncated);
        // One reaching back past the held part is not.
        assert!(store.read(TranscriptWindow::LastSecs(60), None).truncated);
        assert!(
            !store
                .read(TranscriptWindow::LastSegments(2), None)
                .truncated
        );
        assert!(
            store
                .read(TranscriptWindow::LastSegments(6), None)
                .truncated
        );
    }

    #[test]
    fn range_read_from_and_load() {
        let s = SessionId::new();
        let store = TranscriptStore::new();
        for t in 0..10 {
            store.insert(seg(s, Channel::Them, t * 10, &format!("s{t}")));
        }
        let texts_of = |v: Vec<Segment>| v.into_iter().map(|s| s.text).collect::<Vec<_>>();
        assert_eq!(texts_of(store.range(20_000, 50_000)), ["s2", "s3", "s4"]);
        let r = store.read_from(70_000, None);
        assert_eq!(texts(&r), ["s7", "s8", "s9"]);
        assert!(!r.truncated);
        let one = r.line_tokens[2];
        let capped = store.read_from(70_000, Some(one));
        assert_eq!(texts(&capped), ["s9"]);
        assert!(capped.truncated);

        let other = SessionId::new();
        store.load(
            other,
            vec![
                seg(other, Channel::You, 5, "back"),
                seg(s, Channel::You, 6, "x"),
            ],
        );
        assert_eq!(store.session(), Some(other));
        assert_eq!(texts(&store.read(TranscriptWindow::Full, None)), ["back"]);
    }

    #[test]
    fn char_cap_also_evicts() {
        let s = SessionId::new();
        let store = TranscriptStore::with_config(TranscriptConfig {
            max_segments: 1_000,
            max_chars: 25,
        });
        for t in 0..5 {
            store.insert(seg(s, Channel::Them, t, "0123456789"));
        }
        assert_eq!(store.len(), 2);
        assert!(store.chars() <= 25);
    }
}
