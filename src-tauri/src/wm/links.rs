//! Navigation guard (SEC-002): every window stays on Veilr's bundled pages. A link to
//! anywhere else (for example in a model's answer) opens in the default browser instead of
//! inside the webview, and only `http`, `https` and `mailto` links are opened at all.

use tauri::Url;

/// What to do with a navigation or new-window request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAction {
    /// One of Veilr's own pages: let the webview load it.
    Allow,
    /// A web or mail link: open it in the default browser / mail app.
    OpenExternally,
    /// Anything else (`file:`, `javascript:`, custom schemes): ignore.
    Block,
}

/// Dev server origin (`build.devUrl`), allowed in debug builds only.
const DEV_HOST: &str = "localhost";
const DEV_PORT: u16 = 1420;

/// Classifies a URL. `dev` allows the Vite dev server (debug builds).
pub fn classify(url: &Url, dev: bool) -> LinkAction {
    let host = url.host_str().unwrap_or_default();
    match url.scheme() {
        // Bundled assets: `tauri://localhost` and `http(s)://tauri.localhost` on Windows.
        "tauri" if host == "localhost" => LinkAction::Allow,
        "http" | "https" if host == "tauri.localhost" => LinkAction::Allow,
        "http" if dev && host == DEV_HOST && url.port() == Some(DEV_PORT) => LinkAction::Allow,
        "about" if url.as_str() == "about:blank" => LinkAction::Allow,
        "http" | "https" | "mailto" => LinkAction::OpenExternally,
        _ => LinkAction::Block,
    }
}

/// `on_navigation` hook: returns whether the webview may load `url`.
pub fn on_navigation(url: &Url) -> bool {
    match classify(url, cfg!(debug_assertions)) {
        LinkAction::Allow => true,
        LinkAction::OpenExternally => {
            open_external(url);
            false
        }
        LinkAction::Block => {
            tracing::warn!(scheme = url.scheme(), "blocked navigation");
            false
        }
    }
}

/// `on_new_window` hook (`target="_blank"`, `window.open`): never opens a webview window;
/// web links go to the default browser.
pub fn on_new_window(url: &Url) {
    match classify(url, false) {
        LinkAction::OpenExternally => open_external(url),
        _ => tracing::warn!(scheme = url.scheme(), "blocked new window"),
    }
}

/// Opens a web or mail link with the user's default app. The URL is not logged (it can
/// come from a model answer about the user's meeting).
fn open_external(url: &Url) {
    #[cfg(target_os = "windows")]
    {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let target = HSTRING::from(url.as_str());
        // SAFETY: both strings are valid, NUL-terminated wide strings that outlive the call.
        let r = unsafe {
            ShellExecuteW(
                None,
                &HSTRING::from("open"),
                &target,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecute returns a value above 32 on success.
        if r.0 as isize <= 32 {
            tracing::warn!(
                code = r.0 as isize,
                "could not open the link in the default browser"
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = url;
        tracing::warn!("opening links is only implemented on Windows");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str, dev: bool) -> LinkAction {
        classify(&Url::parse(s).unwrap_or_else(|e| panic!("{s}: {e}")), dev)
    }

    #[test]
    fn bundled_pages_stay_in_the_webview() {
        assert_eq!(
            c("tauri://localhost/src/windows/overlay/index.html", false),
            LinkAction::Allow
        );
        assert_eq!(
            c(
                "http://tauri.localhost/src/windows/settings/index.html",
                false
            ),
            LinkAction::Allow
        );
        assert_eq!(
            c("http://localhost:1420/src/windows/overlay/index.html", true),
            LinkAction::Allow
        );
    }

    #[test]
    fn web_links_open_in_the_browser() {
        assert_eq!(
            c("https://example.com/docs", false),
            LinkAction::OpenExternally
        );
        assert_eq!(
            c("mailto:someone@example.com", false),
            LinkAction::OpenExternally
        );
        // The dev server is a plain web page in release builds.
        assert_eq!(
            c("http://localhost:1420/", false),
            LinkAction::OpenExternally
        );
        // Look-alike hosts are external.
        assert_eq!(
            c("https://tauri.localhost.evil.example/", false),
            LinkAction::OpenExternally
        );
    }

    #[test]
    fn other_schemes_are_blocked() {
        assert_eq!(
            c("file:///C:/Windows/System32/calc.exe", false),
            LinkAction::Block
        );
        assert_eq!(c("javascript:alert(1)", false), LinkAction::Block);
        assert_eq!(c("ms-settings:privacy", false), LinkAction::Block);
    }
}
