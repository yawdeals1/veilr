//! Whisper model manager: list, download with resume and progress, verify, delete
//! (STT-002, STT-003, SEC-006, LIC-003, F-AU-10).
//!
//! Layout in the models directory:
//!
//! - `<file>.part`: a download in progress. Kept on failure or cancel so the next
//!   attempt resumes with an HTTP `Range` request.
//! - `<file>`: a complete download. It is only created by renaming a `.part` whose
//!   SHA-256 matched the manifest, and every load re-checks the hash (SEC-006); the
//!   result is cached in memory per (size, modified time).
//!
//! Progress goes out as `model://download` through the contract's `EventSink`, at most
//! every [`PROGRESS_INTERVAL`] while bytes arrive, plus one event per state change.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use veilr_contract::{
    CoreEvent, DownloadProgress, DownloadStatus, ErrorCode, EventSink, SettingsSection,
    SttModelInfo, UserAction, UserError,
};

use crate::manifest::{builtin_manifest, ModelEntry};

/// Minimum time between two `Downloading` progress events.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// Waits before automatic retries of a failed download (STT-003: resume on failure).
const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// No bytes for this long counts as a network failure (and is retried).
const READ_TIMEOUT: Duration = Duration::from_secs(30);

const USER_AGENT: &str = concat!("Veilr/", env!("CARGO_PKG_VERSION"));

/// Why a model operation failed. Converted to a [`UserError`] at the service boundary.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// The id isn't in the manifest.
    #[error("unknown model {0}")]
    Unknown(String),
    /// The model isn't on disk.
    #[error("model {0} is not downloaded")]
    NotDownloaded(String),
    /// The model is already being downloaded.
    #[error("model {0} is already downloading")]
    InProgress(String),
    /// The file on disk or the download doesn't match the manifest's SHA-256.
    #[error("checksum mismatch for model {0}")]
    Checksum(String),
    /// Connection, TLS or timeout problem. Retried.
    #[error("network error: {0}")]
    Network(String),
    /// The server answered with an error status.
    #[error("server returned HTTP {0}")]
    Http(u16),
    /// Disk problem.
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    /// The user cancelled.
    #[error("download cancelled")]
    Cancelled,
}

impl ModelError {
    fn retryable(&self) -> bool {
        match self {
            ModelError::Network(_) => true,
            ModelError::Http(s) => *s >= 500 || *s == 408 || *s == 429,
            _ => false,
        }
    }

    /// Plain-English error for the UI (USA-002).
    pub fn to_user_error(&self, model_id: &str) -> UserError {
        let redownload = UserAction::RedownloadModel {
            model_id: model_id.to_owned(),
        };
        match self {
            ModelError::Unknown(_) => UserError::new(
                ErrorCode::NotConfigured,
                format!("Veilr doesn't know the transcription model \"{model_id}\". Pick a model in Settings → Transcription."),
            )
            .with_action(UserAction::OpenSettings {
                section: Some(SettingsSection::Transcription),
            }),
            ModelError::NotDownloaded(_) => UserError::new(
                ErrorCode::NotConfigured,
                format!("The transcription model {model_id} isn't downloaded yet. Download it to use local transcription."),
            )
            .with_action(redownload),
            ModelError::InProgress(_) => UserError::new(
                ErrorCode::Internal,
                format!("The model {model_id} is already downloading."),
            ),
            ModelError::Checksum(_) => UserError::new(
                ErrorCode::Storage,
                format!("The transcription model {model_id} is damaged or incomplete. Download it again."),
            )
            .with_action(redownload),
            ModelError::Network(_) | ModelError::Http(_) => UserError::new(
                ErrorCode::Network,
                format!("Downloading the model {model_id} failed. Check your internet connection, then try again; the download resumes where it stopped."),
            )
            .with_action(redownload),
            ModelError::Io(_) => UserError::new(
                ErrorCode::Storage,
                format!("Veilr couldn't save the model {model_id}. Check there is enough free disk space, then try again."),
            )
            .with_action(redownload),
            ModelError::Cancelled => UserError::new(
                ErrorCode::Internal,
                format!("The download of {model_id} was cancelled."),
            ),
        }
    }
}

/// Lists, downloads, verifies and deletes whisper models in one directory.
pub struct ModelManager {
    dir: PathBuf,
    manifest: Vec<ModelEntry>,
    events: Arc<dyn EventSink>,
    client: OnceLock<reqwest::Client>,
    downloads: Mutex<HashMap<String, CancellationToken>>,
    /// Files whose hash matched, keyed by path, with the size and mtime they had then.
    verified: Mutex<HashMap<PathBuf, (u64, Option<SystemTime>)>>,
    retry_delays: Vec<Duration>,
}

impl ModelManager {
    /// A manager for the built-in manifest, storing models in `dir`.
    pub fn new(dir: impl Into<PathBuf>, events: Arc<dyn EventSink>) -> Self {
        Self::with_manifest(dir, builtin_manifest(), events)
    }

    /// A manager with a custom manifest (tests point it at a local server).
    pub fn with_manifest(
        dir: impl Into<PathBuf>,
        manifest: Vec<ModelEntry>,
        events: Arc<dyn EventSink>,
    ) -> Self {
        Self {
            dir: dir.into(),
            manifest,
            events,
            client: OnceLock::new(),
            downloads: Mutex::new(HashMap::new()),
            verified: Mutex::new(HashMap::new()),
            retry_delays: RETRY_DELAYS.to_vec(),
        }
    }

    /// Overrides the automatic retry waits (tests use zero).
    pub fn set_retry_delays(&mut self, delays: Vec<Duration>) {
        self.retry_delays = delays;
    }

    /// The models directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The manifest entry for `id`.
    pub fn entry(&self, id: &str) -> Option<&ModelEntry> {
        self.manifest.iter().find(|e| e.id == id)
    }

    fn entry_or_err(&self, id: &str) -> Result<&ModelEntry, ModelError> {
        self.entry(id).ok_or_else(|| ModelError::Unknown(id.into()))
    }

    fn final_path(&self, e: &ModelEntry) -> PathBuf {
        self.dir.join(&e.file_name)
    }

    fn part_path(&self, e: &ModelEntry) -> PathBuf {
        self.dir.join(format!("{}.part", e.file_name))
    }

    /// Every model in the manifest and whether it is downloaded (`stt_models_list`).
    pub async fn list(&self) -> Vec<SttModelInfo> {
        let mut out = Vec::with_capacity(self.manifest.len());
        for e in &self.manifest {
            let downloaded = tokio::fs::metadata(self.final_path(e))
                .await
                .is_ok_and(|m| m.is_file() && m.len() == e.size_bytes);
            out.push(SttModelInfo {
                id: e.id.clone(),
                name: e.name.clone(),
                size_bytes: e.size_bytes,
                multilingual: e.multilingual,
                license_url: e.license_url.clone(),
                downloaded,
            });
        }
        out
    }

    /// Whether `id` is downloading right now.
    pub fn is_downloading(&self, id: &str) -> bool {
        self.downloads_lock().contains_key(id)
    }

    /// Asks a running download to stop. Its `.part` is kept for resuming.
    pub fn cancel(&self, id: &str) -> bool {
        match self.downloads_lock().get(id) {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }

    /// Path of a downloaded model whose SHA-256 matches the manifest (SEC-006). Hashes
    /// the file unless it was verified earlier in this run and hasn't changed since.
    pub async fn verified_path(&self, id: &str) -> Result<PathBuf, ModelError> {
        let e = self.entry_or_err(id)?.clone();
        let path = self.final_path(&e);
        let meta = match tokio::fs::metadata(&path).await {
            Ok(m) if m.is_file() => m,
            _ => return Err(ModelError::NotDownloaded(id.into())),
        };
        let stamp = (meta.len(), meta.modified().ok());
        if self.verified_lock().get(&path) == Some(&stamp) {
            return Ok(path);
        }
        if meta.len() != e.size_bytes || !hash_matches(&path, &e.sha256).await? {
            tracing::warn!(model = id, "whisper model failed its checksum");
            return Err(ModelError::Checksum(id.into()));
        }
        self.verified_lock().insert(path.clone(), stamp);
        Ok(path)
    }

    /// Downloads `id` to completion: resumes a `.part`, retries network failures, then
    /// verifies and moves the file into place. Emits `model://download` throughout. If
    /// the model is already present and valid this only emits `Done`.
    pub async fn download(&self, id: &str) -> Result<PathBuf, ModelError> {
        let e = self.entry_or_err(id)?.clone();
        let token = {
            let mut d = self.downloads_lock();
            if d.contains_key(id) {
                return Err(ModelError::InProgress(id.into()));
            }
            let t = CancellationToken::new();
            d.insert(id.into(), t.clone());
            t
        };
        let result = self.download_inner(&e, &token).await;
        self.downloads_lock().remove(id);

        let (done, status) = match &result {
            Ok(_) => (e.size_bytes, DownloadStatus::Done),
            Err(ModelError::Cancelled) => (self.part_len(&e).await, DownloadStatus::Cancelled),
            Err(err) => {
                tracing::warn!(model = id, error = %err, "model download failed");
                (self.part_len(&e).await, DownloadStatus::Failed)
            }
        };
        self.progress(&e, done, status);
        result
    }

    async fn download_inner(
        &self,
        e: &ModelEntry,
        token: &CancellationToken,
    ) -> Result<PathBuf, ModelError> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let final_path = self.final_path(e);
        if tokio::fs::metadata(&final_path).await.is_ok() {
            match self.verified_path(&e.id).await {
                Ok(p) => return Ok(p),
                Err(ModelError::Checksum(_)) => {
                    tracing::info!(model = %e.id, "re-downloading a damaged model");
                    self.forget(&final_path);
                    tokio::fs::remove_file(&final_path).await?;
                }
                Err(err) => return Err(err),
            }
        }

        let part = self.part_path(e);
        let mut attempt = 0;
        loop {
            match self.fetch(e, &part, token).await {
                Ok(()) => break,
                Err(err) if err.retryable() && attempt < self.retry_delays.len() => {
                    let wait = self.retry_delays[attempt];
                    attempt += 1;
                    tracing::info!(model = %e.id, error = %err, attempt, "model download interrupted; resuming");
                    tokio::select! {
                        _ = token.cancelled() => return Err(ModelError::Cancelled),
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
                Err(err) => return Err(err),
            }
        }

        self.progress(e, e.size_bytes, DownloadStatus::Verifying);
        if !hash_matches(&part, &e.sha256).await? {
            // A bad file can't be resumed into a good one: start over next time.
            let _ = tokio::fs::remove_file(&part).await;
            return Err(ModelError::Checksum(e.id.clone()));
        }
        tokio::fs::rename(&part, &final_path).await?;
        if let Ok(m) = tokio::fs::metadata(&final_path).await {
            self.verified_lock()
                .insert(final_path.clone(), (m.len(), m.modified().ok()));
        }
        tracing::info!(model = %e.id, "whisper model downloaded and verified");
        Ok(final_path)
    }

    /// One HTTP attempt, appending to `part` from where it stops.
    async fn fetch(
        &self,
        e: &ModelEntry,
        part: &Path,
        token: &CancellationToken,
    ) -> Result<(), ModelError> {
        let mut have = self.part_len(e).await;
        if have > e.size_bytes {
            have = 0;
        }
        if have == e.size_bytes {
            return Ok(());
        }
        let client = self.client()?;
        let mut req = client.get(&e.url);
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        self.progress(e, have, DownloadStatus::Downloading);
        let mut resp = tokio::select! {
            _ = token.cancelled() => return Err(ModelError::Cancelled),
            r = req.send() => r.map_err(|err| ModelError::Network(err.to_string()))?,
        };
        let status = resp.status().as_u16();
        let append = match status {
            206 => true,
            200 => {
                have = 0;
                false
            }
            // Range starts at the end: the part is already complete.
            416 if have > 0 => return Ok(()),
            s => return Err(ModelError::Http(s)),
        };

        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(part)
            .await?;
        let mut last = Instant::now();
        loop {
            let chunk = tokio::select! {
                _ = token.cancelled() => {
                    file.flush().await?;
                    return Err(ModelError::Cancelled);
                }
                c = tokio::time::timeout(READ_TIMEOUT, resp.chunk()) => match c {
                    Err(_) => Err(ModelError::Network("no data received for 30 s".into())),
                    Ok(r) => r.map_err(|err| ModelError::Network(err.to_string())),
                },
            };
            let chunk = match chunk {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(err) => {
                    file.flush().await?;
                    return Err(err);
                }
            };
            file.write_all(&chunk).await?;
            have += chunk.len() as u64;
            if have > e.size_bytes {
                file.flush().await?;
                drop(file);
                let _ = tokio::fs::remove_file(part).await;
                return Err(ModelError::Checksum(e.id.clone()));
            }
            if last.elapsed() >= PROGRESS_INTERVAL {
                last = Instant::now();
                self.progress(e, have, DownloadStatus::Downloading);
            }
        }
        file.flush().await?;
        if have < e.size_bytes {
            return Err(ModelError::Network("the connection closed early".into()));
        }
        Ok(())
    }

    /// Deletes a model and any partial download (`stt_model_delete`). Cancels a running
    /// download first.
    pub async fn delete(&self, id: &str) -> Result<(), ModelError> {
        let e = self.entry_or_err(id)?.clone();
        if self.cancel(id) {
            // Let the download task close its file before removing it.
            for _ in 0..100 {
                if !self.is_downloading(id) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let final_path = self.final_path(&e);
        self.forget(&final_path);
        for p in [final_path, self.part_path(&e)] {
            match tokio::fs::remove_file(&p).await {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        tracing::info!(model = id, "whisper model deleted");
        Ok(())
    }

    async fn part_len(&self, e: &ModelEntry) -> u64 {
        tokio::fs::metadata(self.part_path(e))
            .await
            .map_or(0, |m| m.len())
    }

    fn progress(&self, e: &ModelEntry, bytes_done: u64, status: DownloadStatus) {
        self.events.emit(CoreEvent::ModelDownload(DownloadProgress {
            model_id: e.id.clone(),
            bytes_done,
            bytes_total: e.size_bytes,
            status,
        }));
    }

    fn client(&self) -> Result<&reqwest::Client, ModelError> {
        if let Some(c) = self.client.get() {
            return Ok(c);
        }
        ensure_crypto_provider();
        let c = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .tls_backend_rustls()
            .build()
            .map_err(|err| ModelError::Network(err.to_string()))?;
        Ok(self.client.get_or_init(|| c))
    }

    fn forget(&self, path: &Path) {
        self.verified_lock().remove(path);
    }

    fn downloads_lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancellationToken>> {
        self.downloads.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn verified_lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<PathBuf, (u64, Option<SystemTime>)>> {
        self.verified.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Installs the process-wide rustls crypto provider once (ring: MSVC-only build).
fn ensure_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Err means another crate installed one first, which is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

/// SHA-256 of a file, on the blocking pool.
async fn hash_matches(path: &Path, expected_hex: &str) -> Result<bool, ModelError> {
    let path = path.to_owned();
    let expected = expected_hex.to_ascii_lowercase();
    tokio::task::spawn_blocking(move || -> Result<bool, ModelError> {
        let mut f = std::fs::File::open(&path)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(hex(&h.finalize()) == expected)
    })
    .await
    .map_err(|err| ModelError::Io(std::io::Error::other(err.to_string())))?
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests;
