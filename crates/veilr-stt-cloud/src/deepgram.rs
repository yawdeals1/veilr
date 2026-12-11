//! Deepgram live streaming over WebSocket: one connection per channel, linear16 16 kHz,
//! interim results (STT-004, F-AU-05).
//!
//! Verified against the Deepgram live-streaming reference in November 2026:
//! `wss://api.deepgram.com/v1/listen` with `Authorization: Token <key>`; query
//! `model`, `encoding=linear16`, `sample_rate`, `channels`, `interim_results`,
//! `language`, `punctuate`, `smart_format`; audio as binary frames; control messages
//! `{"type":"KeepAlive"}`, `{"type":"Finalize"}` and `{"type":"CloseStream"}` as text
//! frames; transcripts in `{"type":"Results","start","duration","is_final",
//! "channel":{"alternatives":[{"transcript"}]}}`. The user's vocabulary is sent as one
//! `keyterm` query pair per term (up to 100), which only Nova-3 models accept (checked
//! December 2026); other models get no hints. The server closes a connection that
//! gets no audio or KeepAlive for 10 s (NET-0001), so we send KeepAlive every 4 s of
//! silence.
//!
//! Failures (handshake rejected, connection dropped) are reported once per failure
//! streak as [`SttEvent::Error`] with the "switch to local" action, and the engine
//! reconnects with 1, 2, 4, 8 ... 30 s backoff (STT-009). Audio that arrives while
//! disconnected is kept (up to 30 s) and sent after reconnecting.
//!
//! Deepgram's timestamps count seconds of audio *sent on this connection*. Audio can
//! have gaps (VAD only forwards speech, pause, reconnects), so a [`Timeline`] maps
//! stream time back to session time (STT-007).
//!
//! The connection does not go through `HTTPS_PROXY` (tungstenite has no proxy support);
//! REST engines do.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{HeaderValue, AUTHORIZATION, USER_AGENT};
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::Url;
use veilr_contract::{
    AudioFrame, Channel, ErrorCode, SttConfig, SttEngine, SttEngineId, SttEvent, SttInput,
    SttStream, UserError, STT_SAMPLE_RATE_HZ,
};
use zeroize::Zeroizing;

use crate::audio::{linear16, samples_to_ms, SAMPLES_PER_MS};
use crate::error::clean_message;
use crate::keys::{require_key, DEEPGRAM_KEY_ID};
use crate::{check_model, check_ws_url, language_code, Backoff, KeySource, SttError};

/// Live transcription endpoint.
pub const LISTEN_URL: &str = "wss://api.deepgram.com/v1/listen";
/// Model used when the settings name none.
pub const DEFAULT_MODEL: &str = "nova-3";
/// Models whose id starts with this accept `keyterm` hints.
pub const KEYTERM_MODEL_PREFIX: &str = "nova-3";
/// Most `keyterm` pairs one connection sends.
pub const MAX_KEYTERMS: usize = 100;
/// Display name in error messages.
pub const NAME: &str = "Deepgram";
/// Send a KeepAlive after this much time without audio (server closes after 10 s).
pub const KEEPALIVE_AFTER: Duration = Duration::from_secs(4);
/// WebSocket handshake timeout (LLM-007's connect timeout).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long we wait for the last results after `CloseStream`.
const CLOSE_GRACE: Duration = Duration::from_secs(5);
/// Most audio kept while disconnected.
const MAX_BACKLOG_MS: u64 = 30_000;
/// Queue sizes for the stream channels.
const CHANNEL_CAPACITY: usize = 256;

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// The Deepgram engine. Cheap to share behind `Arc`.
pub struct DeepgramEngine {
    inner: Arc<Inner>,
}

struct Inner {
    keys: Arc<dyn KeySource>,
    url: Url,
    tls: Option<Arc<rustls::ClientConfig>>,
}

impl std::fmt::Debug for DeepgramEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeepgramEngine")
            .field("url", &self.inner.url.as_str())
            .finish_non_exhaustive()
    }
}

/// rustls with the OS certificate store and the `ring` provider, like `veilr-llm`.
fn tls_config() -> Result<Arc<rustls::ClientConfig>, SttError> {
    use rustls_platform_verifier::BuilderVerifierExt;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|b| b.with_platform_verifier())
        .map_err(|e| SttError::Config(format!("TLS setup failed: {e}")))?
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

impl DeepgramEngine {
    /// The engine on Deepgram's production endpoint.
    pub fn new(keys: Arc<dyn KeySource>) -> Result<Self, SttError> {
        Self::with_url(keys, LISTEN_URL)
    }

    /// The engine on another endpoint (`wss://`, or `ws://` to localhost for tests).
    pub fn with_url(keys: Arc<dyn KeySource>, url: &str) -> Result<Self, SttError> {
        let url = check_ws_url(url)?;
        let tls = if url.scheme() == "wss" {
            Some(tls_config()?)
        } else {
            None
        };
        Ok(Self {
            inner: Arc::new(Inner { keys, url, tls }),
        })
    }
}

impl Inner {
    fn listen_url(&self, cfg: &SttConfig) -> Result<Url, SttError> {
        let model = check_model(cfg.model.as_deref().unwrap_or(DEFAULT_MODEL))?;
        let mut url = self.url.clone();
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("model", model)
                .append_pair("encoding", "linear16")
                .append_pair("sample_rate", &STT_SAMPLE_RATE_HZ.to_string())
                .append_pair("channels", "1")
                .append_pair("interim_results", "true")
                .append_pair("punctuate", "true")
                .append_pair("smart_format", "true");
            match language_code(&cfg.language)? {
                Some(lang) => q.append_pair("language", &lang),
                // Deepgram's code-switching mode for "auto".
                None => q.append_pair("language", "multi"),
            };
            if model.starts_with(KEYTERM_MODEL_PREFIX) {
                for term in cfg.vocabulary.iter().take(MAX_KEYTERMS) {
                    q.append_pair("keyterm", term);
                }
            }
        }
        Ok(url)
    }

    async fn connect(&self, cfg: &SttConfig) -> Result<Ws, SttError> {
        let key = require_key(&self.keys, DEEPGRAM_KEY_ID).await?;
        let url = self.listen_url(cfg)?;
        let mut req = url
            .as_str()
            .into_client_request()
            .map_err(|e| SttError::Config(clean_message(&e.to_string())))?;
        let auth = Zeroizing::new(format!("Token {}", key.trim()));
        let mut hv = HeaderValue::from_str(&auth).map_err(|_| {
            SttError::Config("the stored Deepgram key contains invalid characters".into())
        })?;
        hv.set_sensitive(true);
        req.headers_mut().insert(AUTHORIZATION, hv);
        req.headers_mut()
            .insert(USER_AGENT, HeaderValue::from_static(veilr_llm::USER_AGENT));
        let connector = match &self.tls {
            Some(tls) => Connector::Rustls(Arc::clone(tls)),
            None => Connector::Plain,
        };
        let fut =
            tokio_tungstenite::connect_async_tls_with_config(req, None, true, Some(connector));
        match tokio::time::timeout(CONNECT_TIMEOUT, fut).await {
            Err(_) => Err(SttError::Timeout("connecting to Deepgram".into())),
            Ok(Err(e)) => Err(map_ws_error(e)),
            Ok(Ok((ws, _))) => Ok(ws),
        }
    }
}

/// Maps a handshake or transport error. A rejected handshake carries the HTTP status.
fn map_ws_error(e: tungstenite::Error) -> SttError {
    match e {
        tungstenite::Error::Http(resp) => {
            let body = resp
                .body()
                .as_deref()
                .map(String::from_utf8_lossy)
                .unwrap_or_default();
            SttError::http(resp.status().as_u16(), &body)
        }
        other => SttError::Network(clean_message(&other.to_string())),
    }
}

#[async_trait]
impl SttEngine for DeepgramEngine {
    fn id(&self) -> SttEngineId {
        SttEngineId::Deepgram
    }

    async fn start(&self, channel: Channel, cfg: SttConfig) -> Result<SttStream, UserError> {
        // Reject bad settings now rather than on every reconnect.
        self.inner
            .listen_url(&cfg)
            .map_err(|e| e.to_user_error(NAME, None))?;
        let (audio_tx, audio_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (events_tx, events_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let session = Session {
            inner: Arc::clone(&self.inner),
            channel,
            cfg,
            audio_rx,
            events_tx,
            input_open: true,
            backlog: VecDeque::new(),
            backlog_ms: 0,
            backoff: Backoff::new(),
            reported: None,
        };
        tokio::spawn(session.run());
        Ok(SttStream {
            audio_tx,
            events_rx,
        })
    }
}

/// Maps seconds of audio sent on one connection to ms since the session started.
#[derive(Debug, Default)]
pub(crate) struct Timeline {
    /// `(stream sample offset, session ms)` at the start of each contiguous run.
    spans: VecDeque<(u64, u64)>,
    /// Samples sent so far.
    sent: u64,
}

impl Timeline {
    /// Records a frame of `n` samples that starts at session time `t_ms`.
    pub(crate) fn push(&mut self, t_ms: u64, n: usize) {
        let contiguous = self
            .spans
            .back()
            .is_some_and(|&(o, t)| t + (self.sent - o) / SAMPLES_PER_MS == t_ms);
        if !contiguous {
            self.spans.push_back((self.sent, t_ms));
        }
        self.sent += n as u64;
    }

    fn offset(stream_sec: f64) -> u64 {
        if stream_sec.is_finite() && stream_sec > 0.0 {
            (stream_sec * f64::from(STT_SAMPLE_RATE_HZ)).round() as u64
        } else {
            0
        }
    }

    /// Session ms for a stream time in seconds.
    pub(crate) fn session_ms(&self, stream_sec: f64) -> u64 {
        let s = Self::offset(stream_sec);
        let idx = self.spans.partition_point(|&(o, _)| o <= s);
        match idx.checked_sub(1).and_then(|i| self.spans.get(i)) {
            Some(&(o, t)) => t + (s - o) / SAMPLES_PER_MS,
            None => self.spans.front().map_or(0, |&(_, t)| t),
        }
    }

    /// Forgets spans that end before `stream_sec` (keeps the one containing it).
    pub(crate) fn prune(&mut self, stream_sec: f64) {
        let s = Self::offset(stream_sec);
        while self.spans.len() > 1 && self.spans.get(1).is_some_and(|&(o, _)| o <= s) {
            self.spans.pop_front();
        }
    }
}

/// How a connection ended.
enum Outcome {
    /// Input closed and the last results arrived, or nobody is listening any more.
    Finished,
    /// The connection failed; reconnect.
    Dropped(SttError),
}

struct Session {
    inner: Arc<Inner>,
    channel: Channel,
    cfg: SttConfig,
    audio_rx: mpsc::Receiver<SttInput>,
    events_tx: mpsc::Sender<SttEvent>,
    input_open: bool,
    backlog: VecDeque<AudioFrame>,
    backlog_ms: u64,
    backoff: Backoff,
    /// Category of the error already shown in the current failure streak.
    reported: Option<ErrorCode>,
}

impl Session {
    async fn run(mut self) {
        loop {
            if !self.input_open && self.backlog.is_empty() {
                return;
            }
            let err = match self.inner.connect(&self.cfg).await {
                Ok(ws) => match self.run_connection(ws).await {
                    Outcome::Finished => return,
                    Outcome::Dropped(e) => e,
                },
                Err(e) => e,
            };
            // Input already ended: one last try was made, don't loop forever.
            let give_up = !self.input_open;
            if !self.fail(err).await || give_up {
                return;
            }
        }
    }

    /// Keeps a frame for after the reconnect, dropping the oldest audio past 30 s.
    fn keep(&mut self, f: AudioFrame) {
        self.backlog_ms += samples_to_ms(f.samples.len());
        self.backlog.push_back(f);
        while self.backlog_ms > MAX_BACKLOG_MS {
            match self.backlog.pop_front() {
                Some(old) => {
                    self.backlog_ms = self
                        .backlog_ms
                        .saturating_sub(samples_to_ms(old.samples.len()))
                }
                None => break,
            }
        }
    }

    /// Reports `err` (once per streak and category) and waits out the backoff while
    /// still taking audio. Returns `false` when nobody is listening any more.
    async fn fail(&mut self, err: SttError) -> bool {
        let delay = self.backoff.next_delay();
        tracing::warn!(error = %err, retry_in_s = delay.as_secs(), "Deepgram stream failed");
        if self.reported != Some(err.code()) {
            self.reported = Some(err.code());
            let ev = SttEvent::Error(err.to_user_error(NAME, Some(delay)));
            if self.events_tx.send(ev).await.is_err() {
                return false;
            }
        }
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => return true,
                () = self.events_tx.closed() => return false,
                input = self.audio_rx.recv(), if self.input_open => match input {
                    Some(SttInput::Frame(f)) => self.keep(f),
                    Some(SttInput::UtteranceEnd { .. }) => {}
                    None => self.input_open = false,
                },
            }
        }
    }

    async fn run_connection(&mut self, ws: Ws) -> Outcome {
        let (mut sink, mut stream) = ws.split();
        let mut tl = Timeline::default();
        let mut deadline: Option<Instant> = None;
        let mut last_sent = Instant::now();

        // Replay audio from while we were disconnected.
        while let Some(f) = self.backlog.pop_front() {
            self.backlog_ms = self
                .backlog_ms
                .saturating_sub(samples_to_ms(f.samples.len()));
            if let Err(e) = sink.send(Message::binary(linear16(&f.samples))).await {
                self.backlog.push_front(f);
                return Outcome::Dropped(map_ws_error(e));
            }
            tl.push(f.t_ms, f.samples.len());
        }
        self.backlog_ms = 0;
        if !self.input_open {
            if let Err(e) = sink.send(control("CloseStream")).await {
                return Outcome::Dropped(map_ws_error(e));
            }
            deadline = Some(Instant::now() + CLOSE_GRACE);
        }

        let mut keepalive = tokio::time::interval(KEEPALIVE_AFTER);
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        keepalive.tick().await; // the first tick is immediate

        loop {
            let close_at = deadline.unwrap_or_else(Instant::now);
            tokio::select! {
                input = self.audio_rx.recv(), if self.input_open => {
                    let sent = match input {
                        Some(SttInput::Frame(f)) => {
                            if f.samples.is_empty() {
                                continue;
                            }
                            match sink.send(Message::binary(linear16(&f.samples))).await {
                                Ok(()) => {
                                    tl.push(f.t_ms, f.samples.len());
                                    Ok(())
                                }
                                Err(e) => {
                                    self.keep(f);
                                    Err(e)
                                }
                            }
                        }
                        // VAD says the utterance ended: ask Deepgram to flush now.
                        Some(SttInput::UtteranceEnd { .. }) => sink.send(control("Finalize")).await,
                        None => {
                            self.input_open = false;
                            deadline = Some(Instant::now() + CLOSE_GRACE);
                            sink.send(control("CloseStream")).await
                        }
                    };
                    match sent {
                        Ok(()) => last_sent = Instant::now(),
                        Err(e) => return Outcome::Dropped(map_ws_error(e)),
                    }
                }
                msg = stream.next() => {
                    let closing = deadline.is_some();
                    match msg {
                        Some(Ok(Message::Text(t))) => {
                            if !self.handle_text(t.as_str(), &mut tl).await {
                                return Outcome::Finished;
                            }
                        }
                        Some(Ok(Message::Close(frame))) => {
                            if closing {
                                return Outcome::Finished;
                            }
                            let why = frame
                                .map(|f| clean_message(f.reason.as_str()))
                                .filter(|r| !r.is_empty())
                                .unwrap_or_else(|| "no reason given".into());
                            return Outcome::Dropped(SttError::Network(format!(
                                "Deepgram closed the connection ({why})"
                            )));
                        }
                        Some(Ok(_)) => {}
                        Some(Err(e)) if !closing => return Outcome::Dropped(map_ws_error(e)),
                        Some(Err(_)) | None if closing => return Outcome::Finished,
                        Some(Err(_)) | None => {
                            return Outcome::Dropped(SttError::Network(
                                "the Deepgram connection dropped".into(),
                            ))
                        }
                    }
                }
                _ = keepalive.tick(), if deadline.is_none() => {
                    if last_sent.elapsed() >= KEEPALIVE_AFTER {
                        if let Err(e) = sink.send(control("KeepAlive")).await {
                            return Outcome::Dropped(map_ws_error(e));
                        }
                        last_sent = Instant::now();
                    }
                }
                () = tokio::time::sleep_until(close_at), if deadline.is_some() => {
                    tracing::debug!("Deepgram did not close in time after CloseStream");
                    return Outcome::Finished;
                }
                () = self.events_tx.closed() => return Outcome::Finished,
            }
        }
    }

    /// Handles one server message. Returns `false` when nobody is listening any more.
    async fn handle_text(&mut self, text: &str, tl: &mut Timeline) -> bool {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
            tracing::debug!("ignoring a Deepgram message that isn't JSON");
            return true;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("Results") => {}
            Some("Error") => {
                let desc = ["description", "message"]
                    .iter()
                    .find_map(|k| v.get(*k).and_then(|d| d.as_str()))
                    .unwrap_or_default();
                tracing::warn!(message = %clean_message(desc), "Deepgram reported an error");
                return true;
            }
            _ => return true,
        }
        // A working stream: the failure streak is over.
        self.backoff.reset();
        self.reported = None;

        let start = v.get("start").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let duration = v.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let is_final = v.get("is_final").and_then(|x| x.as_bool()).unwrap_or(false);
        let transcript = v
            .pointer("/channel/alternatives/0/transcript")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .trim()
            .to_owned();
        let t_start_ms = tl.session_ms(start);
        let ev = if transcript.is_empty() {
            None
        } else if is_final {
            Some(SttEvent::Final {
                channel: self.channel,
                text: transcript,
                t_start_ms,
                t_end_ms: tl.session_ms(start + duration).max(t_start_ms + 1),
            })
        } else {
            Some(SttEvent::Partial {
                channel: self.channel,
                text: transcript,
                t_start_ms,
            })
        };
        if is_final {
            tl.prune(start + duration);
        }
        match ev {
            Some(ev) => self.events_tx.send(ev).await.is_ok(),
            None => true,
        }
    }
}

/// A `{"type": "<kind>"}` control message.
fn control(kind: &str) -> Message {
    Message::text(serde_json::json!({ "type": kind }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_maps_through_gaps() {
        let mut tl = Timeline::default();
        // 1 s of audio from session 10 s, contiguous in 100 ms frames.
        for i in 0..10 {
            tl.push(10_000 + i * 100, 1600);
        }
        // A gap: the next audio starts at session 20 s.
        tl.push(20_000, 16_000);
        assert_eq!(tl.spans.len(), 2);
        assert_eq!(tl.session_ms(0.0), 10_000);
        assert_eq!(tl.session_ms(0.5), 10_500);
        assert_eq!(tl.session_ms(1.0), 20_000);
        assert_eq!(tl.session_ms(1.25), 20_250);
        assert_eq!(tl.session_ms(f64::NAN), 10_000);
        tl.prune(1.5);
        assert_eq!(tl.spans.len(), 1);
        assert_eq!(tl.session_ms(1.5), 20_500);
        assert_eq!(Timeline::default().session_ms(3.0), 0);
    }

    #[test]
    fn listen_url_has_streaming_params() {
        let e = DeepgramEngine::with_url(
            Arc::new(crate::MemoryKeys::new()),
            "ws://127.0.0.1:9/v1/listen",
        )
        .unwrap();
        let cfg = SttConfig {
            language: "en-US".into(),
            ..Default::default()
        };
        let u = e.inner.listen_url(&cfg).unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["model"], DEFAULT_MODEL);
        assert_eq!(q["encoding"], "linear16");
        assert_eq!(q["sample_rate"], "16000");
        assert_eq!(q["channels"], "1");
        assert_eq!(q["interim_results"], "true");
        assert_eq!(q["language"], "en-US");
        let auto = SttConfig {
            language: "auto".into(),
            model: Some("nova-2".into()),
            ..Default::default()
        };
        let u = e.inner.listen_url(&auto).unwrap();
        assert!(u.as_str().contains("language=multi"), "{u}");
        assert!(u.as_str().contains("model=nova-2"), "{u}");
        let bad = SttConfig {
            model: Some("nova&x=1".into()),
            ..Default::default()
        };
        assert!(e.inner.listen_url(&bad).is_err());
    }

    #[test]
    fn vocabulary_becomes_keyterms_on_nova_3_only() {
        let e = DeepgramEngine::with_url(
            Arc::new(crate::MemoryKeys::new()),
            "ws://127.0.0.1:9/v1/listen",
        )
        .unwrap();
        let cfg = SttConfig {
            language: "en".into(),
            vocabulary: vec!["Veilr".into(), "Acme Cloud".into()],
            ..Default::default()
        };
        let terms = |c: &SttConfig| -> Vec<String> {
            e.inner
                .listen_url(c)
                .unwrap()
                .query_pairs()
                .filter(|(k, _)| k == "keyterm")
                .map(|(_, v)| v.into_owned())
                .collect()
        };
        assert_eq!(terms(&cfg), vec!["Veilr", "Acme Cloud"]);
        let nova2 = SttConfig {
            model: Some("nova-2".into()),
            ..cfg.clone()
        };
        assert!(terms(&nova2).is_empty());
    }

    #[test]
    fn plain_ws_only_for_localhost() {
        let keys: Arc<dyn KeySource> = Arc::new(crate::MemoryKeys::new());
        assert!(DeepgramEngine::with_url(Arc::clone(&keys), "ws://example.com/").is_err());
        assert!(DeepgramEngine::with_url(Arc::clone(&keys), "https://example.com/").is_err());
        assert!(DeepgramEngine::with_url(keys, "ws://localhost:1/").is_ok());
    }
}
