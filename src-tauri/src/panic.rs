//! Global panic hook (A5-03, REL-004).
//!
//! Every panic, in any thread or Tokio task, is logged (through the redaction layer) and
//! then every registered flush hook runs, so buffered data reaches disk even if the
//! process is about to exit. The log file registers one in [`crate::logging::init`];
//! Track B's DB writer `flush()` is registered at the join (J-02). Then the previous hook
//! runs (the default prints the message to stderr).
//!
//! Flush hooks run inside the panic hook, so they must not panic (that aborts the
//! process) and must not block on a lock the panicking thread might hold: use
//! `try_lock` and give up.

use std::panic::PanicHookInfo;
use std::sync::{Mutex, Once};

/// A flush callback, with a name for the log.
type Hook = (&'static str, Box<dyn Fn() + Send + Sync>);

static HOOKS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());
static INSTALL: Once = Once::new();

/// Registers `flush` to run on every panic. `name` appears in the log.
pub fn register_flush(name: &'static str, flush: impl Fn() + Send + Sync + 'static) {
    if let Ok(mut hooks) = HOOKS.lock() {
        hooks.push((name, Box::new(flush)));
    }
}

/// Runs every registered flush hook. Returns how many ran. Skips them all if the
/// registry is locked (a panic during registration), rather than deadlocking.
pub fn flush_all() -> usize {
    let Ok(hooks) = HOOKS.try_lock() else {
        return 0;
    };
    for (name, flush) in hooks.iter() {
        tracing::debug!(hook = name, "flushing after panic");
        flush();
    }
    hooks.len()
}

/// Installs the hook once; later calls do nothing. Call after logging is set up.
pub fn install() {
    INSTALL.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log_panic(info);
            flush_all();
            previous(info);
        }));
    });
}

fn log_panic(info: &PanicHookInfo<'_>) {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no message)");
    let location = info
        .location()
        .map(|l| format!("{}:{}", l.file(), l.line()))
        .unwrap_or_default();
    let thread = std::thread::current();
    tracing::error!(
        thread = thread.name().unwrap_or("unnamed"),
        location,
        message,
        "panic"
    );
}
