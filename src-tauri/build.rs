//! Tauri build script. Generates an `allow-<command>` / `deny-<command>` permission for
//! every app command, so the capability files can grant each window only what it needs
//! (SEC-001).

include!("src/command_list.rs");

fn main() {
    println!("cargo:rerun-if-changed=src/command_list.rs");
    let manifest = tauri_build::AppManifest::new().commands(COMMANDS);
    if let Err(e) = tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)) {
        // Build scripts report failure by panicking; there is no caller to return to.
        #[allow(clippy::panic)]
        {
            panic!("tauri build failed: {e:#}");
        }
    }
}
