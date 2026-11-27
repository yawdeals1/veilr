//! A5-03 / REL-004: a panic runs the registered flush hooks. Its own test binary,
//! because the panic hook is process-wide.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[test]
fn panic_in_a_thread_runs_flush_hooks() {
    let flushed = Arc::new(AtomicUsize::new(0));
    let f = flushed.clone();
    veilr_lib::panic::register_flush("test", move || {
        f.fetch_add(1, Ordering::SeqCst);
    });
    veilr_lib::panic::install();

    let joined =
        std::thread::spawn(|| panic!("worker blew up with sk-test-000aaaabbbbcccc")).join();
    assert!(joined.is_err());
    assert_eq!(flushed.load(Ordering::SeqCst), 1);

    // A caught panic on this thread runs them too.
    let caught = std::panic::catch_unwind(|| panic!("again"));
    assert!(caught.is_err());
    assert_eq!(flushed.load(Ordering::SeqCst), 2);
}
