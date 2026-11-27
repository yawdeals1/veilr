//! The single database writer (TRN-002, REL-001, SRS §8 "DB write failure").
//!
//! One OS thread owns the read-write [`Connection`]. Everything that writes goes through
//! it over an `mpsc` queue, so there is never lock contention between writers:
//!
//! - **Segments** ([`DbWriter::write_segment`]) are batched: the first segment opens a
//!   batch window ([`WriterConfig::batch_window`], 250 ms by default), and everything
//!   queued in that window is committed in one transaction. Segments are therefore on
//!   disk well within the 2 s TRN-002 allows, even with retries.
//! - **Jobs** ([`DbWriter::call`]) run arbitrary write code (settings, sessions, notes)
//!   and return its result. Pending segments are committed first, so writes land in the
//!   order they were queued.
//! - **Flush** ([`DbWriter::flush`]) commits everything queued so far and waits. The
//!   global panic hook calls it before exit (REL-004).
//!
//! When a segment batch fails, it is retried 3 times ([`WriterConfig::retry_delays`]).
//! If it still fails, the writer enters *degraded* mode: segments are kept in memory,
//! a persistent [`ErrorCode::Storage`] warning goes to the UI once, and the in-memory
//! transcript can be exported ([`DbWriter::unsaved_transcript_markdown`]). Every later
//! batch tries again (once) to write the backlog; on success, degraded mode ends.
//!
//! The writer is a plain thread rather than a Tokio task because SQLite calls block.

use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tokio::sync::oneshot;
use veilr_contract::{Channel, CoreEvent, ErrorCode, EventSink, Segment, UserError};

use crate::error::{Result, StoreError};
use crate::segments::insert_segments;

/// Tuning for the writer. The defaults meet TRN-002.
#[derive(Debug, Clone)]
pub struct WriterConfig {
    /// How long to collect segments before committing a batch.
    pub batch_window: Duration,
    /// Commit early once this many segments are pending.
    pub max_batch: usize,
    /// Wait before each retry of a failed batch. Its length is the number of retries.
    pub retry_delays: Vec<Duration>,
}

impl Default for WriterConfig {
    fn default() -> Self {
        Self {
            batch_window: Duration::from_millis(250),
            max_batch: 256,
            // 3 retries, 700 ms in total: a failing batch is given up on in about 1 s.
            retry_delays: vec![
                Duration::from_millis(100),
                Duration::from_millis(200),
                Duration::from_millis(400),
            ],
        }
    }
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

enum Ack {
    Blocking(mpsc::SyncSender<bool>),
    Async(oneshot::Sender<bool>),
}

impl Ack {
    fn send(self, all_saved: bool) {
        match self {
            Ack::Blocking(tx) => {
                let _ = tx.try_send(all_saved);
            }
            Ack::Async(tx) => {
                let _ = tx.send(all_saved);
            }
        }
    }
}

enum Op {
    Segment(Box<Segment>),
    Job(Job),
    Flush(Ack),
    Stop,
}

/// State shared between the writer thread and its handles.
struct Shared {
    /// Segments that could not be written (degraded mode).
    unsaved: Mutex<Vec<Segment>>,
    degraded: AtomicBool,
}

/// Handle to the writer thread. Cheap to clone; the thread stops when every handle is
/// dropped or [`DbWriter::shutdown`] is called.
#[derive(Clone)]
pub struct DbWriter {
    tx: mpsc::Sender<Op>,
    shared: Arc<Shared>,
    thread: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl std::fmt::Debug for DbWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbWriter")
            .field("degraded", &self.is_degraded())
            .finish_non_exhaustive()
    }
}

impl DbWriter {
    /// Opens and migrates the database at `path` and starts the writer on it.
    pub fn open(path: &Path, events: Arc<dyn EventSink>, cfg: WriterConfig) -> Result<Self> {
        let conn = crate::db::open(path)?;
        Self::spawn(conn, events, cfg)
    }

    /// Starts the writer thread on an already-open, migrated connection.
    pub fn spawn(conn: Connection, events: Arc<dyn EventSink>, cfg: WriterConfig) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            unsaved: Mutex::new(Vec::new()),
            degraded: AtomicBool::new(false),
        });
        let worker = Worker {
            conn,
            rx,
            events,
            cfg,
            shared: shared.clone(),
            pending: Vec::new(),
        };
        let handle = std::thread::Builder::new()
            .name("veilr-db-writer".into())
            .spawn(move || worker.run())?;
        Ok(Self {
            tx,
            shared,
            thread: Arc::new(Mutex::new(Some(handle))),
        })
    }

    /// Queues a final segment for persistence. Never blocks (safe from the transcript
    /// pipeline).
    pub fn write_segment(&self, segment: Segment) -> Result<()> {
        self.tx
            .send(Op::Segment(Box::new(segment)))
            .map_err(|_| StoreError::WriterStopped)
    }

    fn queue_job<T, F>(&self, f: F) -> Result<oneshot::Receiver<Result<T>>>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let (reply, rx) = oneshot::channel();
        let job: Job = Box::new(move |conn| {
            let _ = reply.send(f(conn));
        });
        self.tx
            .send(Op::Job(job))
            .map_err(|_| StoreError::WriterStopped)?;
        Ok(rx)
    }

    /// Runs `f` on the writer's connection and returns its result. Pending segments are
    /// committed first. `f` is not retried; a panic inside it is caught and reported as
    /// [`StoreError::WriterStopped`] for this call only.
    pub async fn call<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        self.queue_job(f)?
            .await
            .map_err(|_| StoreError::WriterStopped)?
    }

    /// Blocking version of [`DbWriter::call`], for startup code and CLIs. Don't call it
    /// from inside an async task.
    pub fn call_blocking<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        self.queue_job(f)?
            .blocking_recv()
            .map_err(|_| StoreError::WriterStopped)?
    }

    /// Queues `f` to run on the writer's connection without waiting for it. Never
    /// blocks, so it is safe from the transcript pipeline. Errors from `f` are logged
    /// (without data) and otherwise dropped; use [`DbWriter::call`] when the caller needs
    /// the result.
    pub fn submit<F>(&self, f: F) -> Result<()>
    where
        F: FnOnce(&mut Connection) -> Result<()> + Send + 'static,
    {
        let job: Job = Box::new(move |conn| {
            if let Err(e) = f(conn) {
                tracing::warn!(error = %e, "a queued database job failed");
            }
        });
        self.tx
            .send(Op::Job(job))
            .map_err(|_| StoreError::WriterStopped)
    }

    /// Commits everything queued so far and waits up to `timeout`. Blocking and
    /// allocation-light, so the global panic hook can call it (REL-004).
    ///
    /// Returns `Ok` when everything is on disk, and an error if segments are being kept
    /// in memory (degraded mode), the writer is gone, or it timed out.
    pub fn flush(&self, timeout: Duration) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .send(Op::Flush(Ack::Blocking(tx)))
            .map_err(|_| StoreError::WriterStopped)?;
        match rx.recv_timeout(timeout) {
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::WriterStopped),
            Err(RecvTimeoutError::Timeout) => Err(StoreError::WriterTimeout),
            Err(RecvTimeoutError::Disconnected) => Err(StoreError::WriterStopped),
        }
    }

    /// Async version of [`DbWriter::flush`] (no timeout).
    pub async fn flush_async(&self) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Op::Flush(Ack::Async(tx)))
            .map_err(|_| StoreError::WriterStopped)?;
        match rx.await {
            Ok(true) => Ok(()),
            _ => Err(StoreError::WriterStopped),
        }
    }

    /// Whether writes are failing and segments are being kept in memory.
    pub fn is_degraded(&self) -> bool {
        self.shared.degraded.load(Ordering::Acquire)
    }

    /// Segments that are only in memory because writes failed, in queue order.
    pub fn unsaved_segments(&self) -> Vec<Segment> {
        self.shared
            .unsaved
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    /// The unsaved segments as a Markdown transcript, for the "export" offer in degraded
    /// mode. Empty when nothing is unsaved.
    pub fn unsaved_transcript_markdown(&self) -> String {
        transcript_markdown(&self.unsaved_segments())
    }

    /// Commits what is queued, stops the thread and waits up to `timeout` for it.
    /// Other handles fail with [`StoreError::WriterStopped`] afterwards.
    pub fn shutdown(&self, timeout: Duration) -> Result<()> {
        let flushed = self.flush(timeout);
        // Ask the thread to exit even though other handles may still hold senders.
        let _ = self.tx.send(Op::Stop);
        if let Ok(mut guard) = self.thread.lock() {
            if let Some(h) = guard.take() {
                let _ = h.join();
            }
        }
        flushed
    }
}

/// Formats segments as `**[mm:ss] You:** text` lines.
pub fn transcript_markdown(segments: &[Segment]) -> String {
    let mut out = String::new();
    if segments.is_empty() {
        return out;
    }
    out.push_str("# Unsaved Veilr transcript\n\n");
    for s in segments {
        let secs = s.t_start_ms / 1000;
        let who = match s.channel {
            Channel::You => "You",
            Channel::Them => "Them",
        };
        out.push_str(&format!(
            "**[{:02}:{:02}] {who}:** {}\n\n",
            secs / 60,
            secs % 60,
            s.text
        ));
    }
    out
}

struct Worker {
    conn: Connection,
    rx: mpsc::Receiver<Op>,
    events: Arc<dyn EventSink>,
    cfg: WriterConfig,
    shared: Arc<Shared>,
    pending: Vec<Segment>,
}

impl Worker {
    fn run(mut self) {
        let mut deadline: Option<Instant> = None;
        loop {
            let next = match deadline {
                None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(d) => self
                    .rx
                    .recv_timeout(d.saturating_duration_since(Instant::now())),
            };
            match next {
                Ok(Op::Segment(s)) => {
                    self.pending.push(*s);
                    if deadline.is_none() {
                        deadline = Some(Instant::now() + self.cfg.batch_window);
                    }
                    if self.pending.len() >= self.cfg.max_batch {
                        self.commit();
                        deadline = None;
                    }
                }
                Ok(Op::Job(job)) => {
                    self.commit();
                    deadline = None;
                    let conn = &mut self.conn;
                    if std::panic::catch_unwind(AssertUnwindSafe(|| job(conn))).is_err() {
                        tracing::error!("a database job panicked; the writer keeps running");
                    }
                }
                Ok(Op::Stop) => {
                    self.commit();
                    return;
                }
                Ok(Op::Flush(ack)) => {
                    self.commit();
                    deadline = None;
                    ack.send(!self.shared.degraded.load(Ordering::Acquire));
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.commit();
                    deadline = None;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.commit();
                    return;
                }
            }
        }
    }

    /// Writes the backlog plus pending segments in one transaction, with retries.
    fn commit(&mut self) {
        let degraded = self.shared.degraded.load(Ordering::Acquire);
        if self.pending.is_empty() && !degraded {
            return;
        }
        let mut batch = if degraded {
            self.shared
                .unsaved
                .lock()
                .map(|v| v.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        batch.append(&mut self.pending);
        if batch.is_empty() {
            return;
        }

        // In degraded mode, try once per batch so jobs and flushes aren't stalled.
        let retries: &[Duration] = if degraded {
            &[]
        } else {
            &self.cfg.retry_delays
        };
        let mut result = write_batch(&mut self.conn, &batch);
        for delay in retries {
            if result.is_ok() {
                break;
            }
            std::thread::sleep(*delay);
            result = write_batch(&mut self.conn, &batch);
        }

        match result {
            Ok(()) => {
                if degraded {
                    if let Ok(mut u) = self.shared.unsaved.lock() {
                        u.clear();
                    }
                    self.shared.degraded.store(false, Ordering::Release);
                    tracing::info!(
                        segments = batch.len(),
                        "database writes recovered; unsaved transcript is now on disk"
                    );
                }
            }
            Err(e) => {
                // Log the SQLite error only: it names tables and constraints, never text.
                tracing::error!(error = %e, segments = batch.len(), "transcript write failed");
                if let Ok(mut u) = self.shared.unsaved.lock() {
                    *u = batch;
                }
                if !degraded {
                    self.shared.degraded.store(true, Ordering::Release);
                    self.events.emit(CoreEvent::UserError(degraded_warning()));
                }
            }
        }
    }
}

/// The persistent warning shown when transcript writes keep failing (SRS §8).
pub fn degraded_warning() -> UserError {
    UserError::new(
        ErrorCode::Storage,
        "Veilr can't save your transcript to disk right now, so it's being kept in memory. \
         Check you have free disk space, and export the transcript before closing Veilr.",
    )
}

fn write_batch(conn: &mut Connection, batch: &[Segment]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    insert_segments(&tx, batch)?;
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use veilr_contract::{SegmentId, SessionId, SttEngineId};

    #[test]
    fn markdown_formats_time_and_speaker() {
        let s = Segment {
            id: SegmentId::new(),
            session_id: SessionId::new(),
            channel: Channel::Them,
            t_start_ms: 125_400,
            t_end_ms: 127_000,
            text: "Hello".into(),
            engine: SttEngineId::Deepgram,
            is_echo: false,
        };
        let md = transcript_markdown(&[s]);
        assert!(md.contains("**[02:05] Them:** Hello"), "{md}");
        assert_eq!(transcript_markdown(&[]), "");
    }
}
