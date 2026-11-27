//! Log files (A5-03, SET-003, SRS §6.1).
//!
//! Every line goes through the contract redaction layer, to stderr and to a rotating file
//! in `%LOCALAPPDATA%\com.veilr.app\logs`. Files are `veilr.YYYY-MM-DD.log` (UTC date).
//! A file that reaches 10 MB continues in `veilr.YYYY-MM-DD.1.log`, `.2.log` and so on.
//! Files older than 7 days are deleted at startup and on each rotation.
//!
//! Writes are synchronous behind a mutex. Log volume is low, nothing logs from audio
//! callbacks (AUD-004), and a synchronous writer means a panic hook can flush it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tracing_subscriber::fmt::MakeWriter;
use veilr_contract::redact::{redacting_fmt_layer, RedactingMakeWriter};

/// The Tauri app id; the log folder sits under `%LOCALAPPDATA%\<id>`.
pub const APP_ID: &str = "com.veilr.app";
/// Largest size of one log file before it rolls over (SRS §6.1).
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// How long log files are kept (SRS §6.1).
pub const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// File name prefix of every log file.
const PREFIX: &str = "veilr.";
/// File name suffix of every log file.
const SUFFIX: &str = ".log";

/// The process-wide file log, set by [`init`]. The panic hook flushes it.
static FILE_LOG: OnceLock<RotatingLog> = OnceLock::new();

/// `%LOCALAPPDATA%\com.veilr.app\logs`, or a folder under the temp dir if
/// `LOCALAPPDATA` is not set.
pub fn log_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(APP_ID).join("logs")
}

/// Installs the global subscriber: redacted lines to stderr and to the rotating file
/// log. `RUST_LOG` overrides the default `info` filter. If the log folder can't be
/// created, logging continues on stderr only and says so.
pub fn init() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::{EnvFilter, Layer};

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(RedactingMakeWriter::new(std::io::stderr))
        .boxed();

    let dir = log_dir();
    let (file, file_err) = match RotatingLog::open(&dir, MAX_FILE_BYTES, MAX_AGE) {
        Ok(log) => {
            let _ = FILE_LOG.set(log.clone());
            crate::panic::register_flush("log file", || {
                if let Some(log) = FILE_LOG.get() {
                    log.flush_now();
                }
            });
            (Some(redacting_fmt_layer(log).boxed()), None)
        }
        Err(e) => (None, Some(e)),
    };

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(stderr)
        .with(file)
        .try_init();

    match file_err {
        None => tracing::info!(dir = %dir.display(), "logging to file"),
        Some(e) => {
            tracing::warn!(dir = %dir.display(), error = %e, "could not open the log folder; logging to the console only")
        }
    }
}

/// Clock used for file dates and pruning; injectable for tests.
type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// A log file that rolls over by UTC date and by size, and deletes old files.
/// Cheap to clone; clones share the open file.
#[derive(Clone)]
pub struct RotatingLog {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    dir: PathBuf,
    max_bytes: u64,
    max_age: Duration,
    clock: Clock,
    /// The open file, its date stamp, index and current size.
    file: Option<File>,
    date: String,
    index: u32,
    size: u64,
}

impl RotatingLog {
    /// Opens (creating `dir` if needed) the log for today, after deleting files older
    /// than `max_age`.
    pub fn open(dir: &Path, max_bytes: u64, max_age: Duration) -> io::Result<Self> {
        Self::open_with_clock(dir, max_bytes, max_age, Arc::new(SystemTime::now))
    }

    fn open_with_clock(
        dir: &Path,
        max_bytes: u64,
        max_age: Duration,
        clock: Clock,
    ) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut inner = Inner {
            dir: dir.to_path_buf(),
            max_bytes,
            max_age,
            clock,
            file: None,
            date: String::new(),
            index: 0,
            size: 0,
        };
        inner.prune();
        inner.open_current()?;
        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }

    /// Path of the file being written now.
    pub fn current_path(&self) -> Option<PathBuf> {
        let inner = self.inner.lock().ok()?;
        Some(inner.path_for(&inner.date.clone(), inner.index))
    }

    /// Flushes the open file. Never blocks: if another thread holds the lock (or the
    /// panicking thread itself does), it gives up, because this runs in the panic hook.
    pub fn flush_now(&self) {
        if let Ok(mut inner) = self.inner.try_lock() {
            if let Some(f) = inner.file.as_mut() {
                let _ = f.flush();
            }
        }
    }
}

impl Inner {
    fn path_for(&self, date: &str, index: u32) -> PathBuf {
        let name = if index == 0 {
            format!("{PREFIX}{date}{SUFFIX}")
        } else {
            format!("{PREFIX}{date}.{index}{SUFFIX}")
        };
        self.dir.join(name)
    }

    /// Opens today's file with the lowest index that is still under the size limit.
    fn open_current(&mut self) -> io::Result<()> {
        let date = utc_date((self.clock)());
        let mut index = if date == self.date { self.index } else { 0 };
        loop {
            let path = self.path_for(&date, index);
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size < self.max_bytes {
                let file = OpenOptions::new().create(true).append(true).open(&path)?;
                self.file = Some(file);
                self.date = date;
                self.index = index;
                self.size = size;
                return Ok(());
            }
            index += 1;
        }
    }

    /// Rolls over if the date changed or the file is full.
    fn rotate_if_needed(&mut self, incoming: usize) -> io::Result<()> {
        let date_changed = utc_date((self.clock)()) != self.date;
        let full = self.size > 0 && self.size + incoming as u64 > self.max_bytes;
        if self.file.is_none() || date_changed || full {
            if let Some(mut f) = self.file.take() {
                let _ = f.flush();
            }
            if full && !date_changed {
                self.index += 1;
            }
            self.prune();
            self.open_current()?;
        }
        Ok(())
    }

    /// Deletes log files last modified more than `max_age` ago.
    fn prune(&self) {
        let Some(cutoff) = (self.clock)().checked_sub(self.max_age) else {
            return;
        };
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with(PREFIX) && name.ends_with(SUFFIX)) {
                continue;
            }
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .map(|t| t < cutoff)
                .unwrap_or(false);
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.rotate_if_needed(buf.len())?;
        let Some(f) = self.file.as_mut() else {
            return Err(io::Error::other("log file not open"));
        };
        f.write_all(buf)?;
        self.size += buf.len() as u64;
        Ok(buf.len())
    }
}

/// Writer handed to `tracing_subscriber` for one event.
pub struct RotatingWriter<'a> {
    log: &'a RotatingLog,
}

impl Write for RotatingWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.log.inner.lock() {
            Ok(mut inner) => inner.write(buf),
            Err(_) => Ok(buf.len()), // A panic mid-write poisoned it; drop the line.
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.log.inner.lock() {
            Ok(mut inner) => match inner.file.as_mut() {
                Some(f) => f.flush(),
                None => Ok(()),
            },
            Err(_) => Ok(()),
        }
    }
}

impl<'a> MakeWriter<'a> for RotatingLog {
    type Writer = RotatingWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingWriter { log: self }
    }
}

/// `YYYY-MM-DD` in UTC (Howard Hinnant's days-to-civil algorithm).
fn utc_date(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    const DAY: u64 = 86_400;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "veilr-log-test-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn fake_clock(start_secs: u64) -> (Clock, Arc<AtomicU64>) {
        let now = Arc::new(AtomicU64::new(start_secs));
        let n = now.clone();
        let clock: Clock =
            Arc::new(move || UNIX_EPOCH + Duration::from_secs(n.load(Ordering::SeqCst)));
        (clock, now)
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn utc_dates() {
        assert_eq!(utc_date(UNIX_EPOCH), "1970-01-01");
        // 2026-11-27T12:00:00Z
        assert_eq!(
            utc_date(UNIX_EPOCH + Duration::from_secs(1_795_780_800)),
            "2026-11-27"
        );
        // Leap day 2024-02-29T00:00:00Z
        assert_eq!(
            utc_date(UNIX_EPOCH + Duration::from_secs(1_709_164_800)),
            "2024-02-29"
        );
    }

    #[test]
    fn rolls_over_by_size() {
        let dir = temp_dir("size");
        let (clock, _) = fake_clock(1_795_780_800);
        let log = RotatingLog::open_with_clock(&dir, 100, MAX_AGE, clock).unwrap();
        let mut w = log.make_writer();
        for _ in 0..5 {
            w.write_all(&[b'x'; 40]).unwrap();
        }
        w.flush().unwrap();
        assert_eq!(
            files(&dir),
            [
                "veilr.2026-11-27.1.log",
                "veilr.2026-11-27.2.log",
                "veilr.2026-11-27.log"
            ]
        );
        for f in files(&dir) {
            assert!(fs::metadata(dir.join(f)).unwrap().len() <= 100);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rolls_over_by_date() {
        let dir = temp_dir("date");
        let (clock, now) = fake_clock(1_795_780_800);
        let log = RotatingLog::open_with_clock(&dir, MAX_FILE_BYTES, MAX_AGE, clock).unwrap();
        log.make_writer().write_all(b"day one\n").unwrap();
        now.fetch_add(DAY, Ordering::SeqCst);
        log.make_writer().write_all(b"day two\n").unwrap();
        log.flush_now();
        assert_eq!(
            files(&dir),
            ["veilr.2026-11-27.log", "veilr.2026-11-28.log"]
        );
        assert_eq!(
            fs::read_to_string(dir.join("veilr.2026-11-28.log")).unwrap(),
            "day two\n"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prunes_files_older_than_max_age() {
        let dir = temp_dir("prune");
        fs::create_dir_all(&dir).unwrap();
        // Written "now" (real mtime); the fake clock is 8 days later.
        fs::write(dir.join("veilr.2026-11-01.log"), "old").unwrap();
        fs::write(dir.join("notes.txt"), "not a log").unwrap();
        let real_now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let (clock, _) = fake_clock(real_now + 8 * DAY);
        let log = RotatingLog::open_with_clock(&dir, MAX_FILE_BYTES, MAX_AGE, clock).unwrap();
        let current = log.current_path().unwrap();
        let names = files(&dir);
        assert!(!names.contains(&"veilr.2026-11-01.log".to_string()));
        assert!(names.contains(&"notes.txt".to_string()));
        assert!(current.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fake_key_is_redacted_in_the_file() {
        use tracing_subscriber::layer::SubscriberExt;

        let dir = temp_dir("redact");
        let log = RotatingLog::open(&dir, MAX_FILE_BYTES, MAX_AGE).unwrap();
        let subscriber = tracing_subscriber::registry().with(redacting_fmt_layer(log.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                header = "Authorization: Bearer sk-test-000aaaabbbbcccc",
                "calling provider with key sk-test-000aaaabbbbcccc"
            );
        });
        log.flush_now();
        let text = fs::read_to_string(log.current_path().unwrap()).unwrap();
        assert!(text.contains("[REDACTED]"), "{text}");
        assert!(!text.contains("sk-test-000"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
