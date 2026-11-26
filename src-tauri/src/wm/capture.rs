//! Capture exclusion (OVL-002, OVL-003, SRS A.1, decision in `docs/decisions/wda.md`).
//!
//! We call `SetWindowDisplayAffinity` directly instead of using Tauri's
//! `content_protected`, because tao ignores that call's result, so a failure could never
//! fall back to `WDA_MONITOR` or warn the user. The fallback logic sits behind the
//! [`DisplayAffinity`] trait so it can be tested without a real window (POR-001).

use tauri::WebviewWindow;
use veilr_contract::{CaptureExclusion, ErrorCode, UserError};

/// A display-affinity mode we ask Windows for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Affinity {
    /// `WDA_EXCLUDEFROMCAPTURE` (Windows 10 2004+): the window is absent from captures.
    ExcludeFromCapture,
    /// `WDA_MONITOR`: the window shows as a black box in captures.
    Monitor,
}

/// Something that can set a window's display affinity.
pub trait DisplayAffinity {
    /// Sets the affinity. The error is a diagnostic string for logs only.
    fn set_affinity(&self, affinity: Affinity) -> Result<(), String>;
}

/// Tries `WDA_EXCLUDEFROMCAPTURE`, then falls back to `WDA_MONITOR`.
pub fn apply(target: &dyn DisplayAffinity) -> CaptureExclusion {
    match target.set_affinity(Affinity::ExcludeFromCapture) {
        Ok(()) => CaptureExclusion::Excluded,
        Err(e) => {
            tracing::warn!(error = %e, "WDA_EXCLUDEFROMCAPTURE failed, falling back to WDA_MONITOR");
            match target.set_affinity(Affinity::Monitor) {
                Ok(()) => CaptureExclusion::MonitorFallback,
                Err(e) => {
                    tracing::error!(error = %e, "WDA_MONITOR failed too; the panel is capturable");
                    CaptureExclusion::Failed
                }
            }
        }
    }
}

/// The warning to show for a capture-exclusion outcome, or `None` when it worked.
pub fn warning(status: CaptureExclusion) -> Option<UserError> {
    let message = match status {
        CaptureExclusion::Excluded | CaptureExclusion::Unknown => return None,
        CaptureExclusion::MonitorFallback => {
            "Veilr couldn't fully hide the panel from screen capture on this version of \
             Windows, so it will show as a black box in screen shares and recordings. \
             Update to Windows 10 version 2004 or later to hide it completely."
        }
        CaptureExclusion::Failed => {
            "Veilr couldn't hide the panel from screen capture, so it will be visible in \
             screen shares and recordings. Hide the panel before you share your screen."
        }
    };
    Some(UserError::new(ErrorCode::CaptureExclusion, message))
}

/// Applies capture exclusion to a Tauri window. Call after the window is created (before
/// it is first shown) and again after anything that recreates the native window.
pub fn exclude_window(window: &WebviewWindow) -> CaptureExclusion {
    #[cfg(target_os = "windows")]
    {
        match window.hwnd() {
            Ok(hwnd) => apply(&win::HwndAffinity::new(hwnd)),
            Err(e) => {
                tracing::error!(error = %e, "no native handle for capture exclusion");
                CaptureExclusion::Failed
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        CaptureExclusion::Unknown
    }
}

#[cfg(target_os = "windows")]
mod win {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR,
    };

    use super::{Affinity, DisplayAffinity};

    /// Display affinity on a real window handle.
    pub struct HwndAffinity {
        hwnd: HWND,
        /// Dev-only failure injection, see [`forced_failures`].
        forced: Forced,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Forced {
        None,
        /// Pretend `WDA_EXCLUDEFROMCAPTURE` fails.
        Monitor,
        /// Pretend both calls fail.
        Fail,
    }

    impl HwndAffinity {
        pub fn new(hwnd: HWND) -> Self {
            Self {
                hwnd,
                forced: forced_failures(),
            }
        }
    }

    impl DisplayAffinity for HwndAffinity {
        fn set_affinity(&self, affinity: Affinity) -> Result<(), String> {
            let (flag, forced_err) = match affinity {
                Affinity::ExcludeFromCapture => {
                    (WDA_EXCLUDEFROMCAPTURE, self.forced != Forced::None)
                }
                Affinity::Monitor => (WDA_MONITOR, self.forced == Forced::Fail),
            };
            if forced_err {
                return Err("forced failure (VEILR_FORCE_CAPTURE_FALLBACK)".into());
            }
            // SAFETY: `hwnd` is a live top-level window owned by this process; the call
            // only changes how the compositor treats it.
            unsafe { SetWindowDisplayAffinity(self.hwnd, flag) }.map_err(|e| e.to_string())
        }
    }

    /// Debug builds read `VEILR_FORCE_CAPTURE_FALLBACK=monitor|fail` to exercise the
    /// warning path without an old Windows build. Release builds ignore it.
    fn forced_failures() -> Forced {
        if !cfg!(debug_assertions) {
            return Forced::None;
        }
        match std::env::var("VEILR_FORCE_CAPTURE_FALLBACK").as_deref() {
            Ok("monitor") => Forced::Monitor,
            Ok("fail") => Forced::Fail,
            _ => Forced::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Records calls and fails the affinities it's told to.
    struct Fake {
        fail: Vec<Affinity>,
        calls: RefCell<Vec<Affinity>>,
    }

    impl Fake {
        fn failing(fail: &[Affinity]) -> Self {
            Self {
                fail: fail.to_vec(),
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl DisplayAffinity for Fake {
        fn set_affinity(&self, a: Affinity) -> Result<(), String> {
            self.calls.borrow_mut().push(a);
            if self.fail.contains(&a) {
                Err("nope".into())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn exclude_works_first_time() {
        let f = Fake::failing(&[]);
        assert_eq!(apply(&f), CaptureExclusion::Excluded);
        assert_eq!(*f.calls.borrow(), vec![Affinity::ExcludeFromCapture]);
        assert!(warning(CaptureExclusion::Excluded).is_none());
    }

    #[test]
    fn falls_back_to_monitor_and_warns() {
        let f = Fake::failing(&[Affinity::ExcludeFromCapture]);
        let status = apply(&f);
        assert_eq!(status, CaptureExclusion::MonitorFallback);
        assert_eq!(
            *f.calls.borrow(),
            vec![Affinity::ExcludeFromCapture, Affinity::Monitor]
        );
        let w = warning(status).unwrap();
        assert_eq!(w.code, ErrorCode::CaptureExclusion);
        assert!(w.message.contains("black box"));
    }

    #[test]
    fn both_fail() {
        let f = Fake::failing(&[Affinity::ExcludeFromCapture, Affinity::Monitor]);
        let status = apply(&f);
        assert_eq!(status, CaptureExclusion::Failed);
        assert!(warning(status).unwrap().message.contains("visible"));
    }
}
