//! Launch at Windows startup (F-PR-06, P2). Off by default.
//!
//! `settings.launchAtStartup` is the source of truth. It's applied at launch and whenever
//! settings change (the tray's "Launch at startup" item, or the Settings window once it has
//! the toggle), through `tauri-plugin-autostart`, which writes the per-user
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value [`APP_NAME`]. Per-user, so no
//! admin rights, like the installer. The uninstaller removes the value
//! (`src-tauri/nsis/hooks.nsh`).

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Runtime};
use tauri_plugin_autostart::ManagerExt;
use veilr_contract::{ErrorCode, UserError};

/// Name of the startup entry. `src-tauri/nsis/hooks.nsh` deletes this value on uninstall.
pub const APP_NAME: &str = "Veilr";

/// The plugin, registered in `lib.rs`. Only the Core calls it; no window has its
/// permissions.
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_autostart::Builder::new()
        .app_name(APP_NAME)
        .build()
}

/// Reads and writes the OS startup entry.
pub trait Launcher {
    /// Whether the entry is there.
    fn is_enabled(&self) -> Result<bool, String>;
    /// Adds (`true`) or removes (`false`) the entry.
    fn set(&self, on: bool) -> Result<(), String>;
}

/// Makes the startup entry match `want`. Returns whether anything changed.
pub fn reconcile(launcher: &dyn Launcher, want: bool) -> Result<bool, String> {
    if launcher.is_enabled()? == want {
        return Ok(false);
    }
    launcher.set(want)?;
    Ok(true)
}

/// [`Launcher`] over the autostart plugin.
struct PluginLauncher<'a, R: Runtime>(&'a AppHandle<R>);

impl<R: Runtime> Launcher for PluginLauncher<'_, R> {
    fn is_enabled(&self) -> Result<bool, String> {
        self.0.autolaunch().is_enabled().map_err(|e| e.to_string())
    }

    fn set(&self, on: bool) -> Result<(), String> {
        let m = self.0.autolaunch();
        if on { m.enable() } else { m.disable() }.map_err(|e| e.to_string())
    }
}

/// Applies `want` to the OS. Blocking (registry calls). On failure returns a plain-English
/// error for the panel (USA-002).
pub fn apply<R: Runtime>(app: &AppHandle<R>, want: bool) -> Result<(), UserError> {
    match reconcile(&PluginLauncher(app), want) {
        Ok(changed) => {
            if changed {
                tracing::info!(on = want, "launch at startup changed");
            }
            Ok(())
        }
        Err(e) => {
            tracing::warn!(on = want, error = %e, "could not change launch at startup");
            Err(UserError::new(
                ErrorCode::Internal,
                if want {
                    "Veilr couldn't add itself to the programs that start when you sign in. Try the tray's \"Launch at startup\" again, or add it in Windows Settings → Apps → Startup."
                } else {
                    "Veilr couldn't remove itself from the programs that start when you sign in. Try the tray's \"Launch at startup\" again, or turn it off in Windows Settings → Apps → Startup."
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::cell::{Cell, RefCell};

    use veilr_contract::Settings;

    use super::*;

    #[derive(Default)]
    struct Fake {
        on: Cell<bool>,
        fail: Cell<bool>,
        calls: RefCell<Vec<bool>>,
    }

    impl Launcher for Fake {
        fn is_enabled(&self) -> Result<bool, String> {
            Ok(self.on.get())
        }
        fn set(&self, on: bool) -> Result<(), String> {
            if self.fail.get() {
                return Err("access denied".into());
            }
            self.calls.borrow_mut().push(on);
            self.on.set(on);
            Ok(())
        }
    }

    #[test]
    fn off_by_default_on_a_fresh_install() {
        assert!(!Settings::default().launch_at_startup);
        let f = Fake::default();
        assert!(!reconcile(&f, Settings::default().launch_at_startup).unwrap());
        assert!(f.calls.borrow().is_empty(), "nothing written by default");
    }

    #[test]
    fn toggling_writes_only_when_it_differs() {
        let f = Fake::default();
        assert!(reconcile(&f, true).unwrap());
        assert!(f.on.get());
        assert!(!reconcile(&f, true).unwrap(), "already on");
        assert!(reconcile(&f, false).unwrap());
        assert!(!f.on.get());
        assert_eq!(*f.calls.borrow(), vec![true, false]);
    }

    #[test]
    fn errors_are_returned() {
        let f = Fake::default();
        f.fail.set(true);
        assert!(reconcile(&f, true).is_err());
    }
}
