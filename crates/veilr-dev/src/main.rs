//! Developer CLI to run Veilr's Track B services without the Tauri app.
//!
//! **Owner: Track B (Intelligence & Data).**
//!
//! By default everything is sandboxed away from a real install:
//! - the app data directory (database) is `%TEMP%\veilr-dev`, not `%APPDATA%\com.veilr.app`;
//! - keys go to Credential Manager under service `veilr-dev`, not `veilr`.
//!
//! Use `--data-dir` and `--keyring-service veilr` to point at the real app on purpose.
//!
//! ```text
//! veilr-dev settings show
//! veilr-dev key set openai          # prompts for the key, input hidden
//! veilr-dev key status openai
//! veilr-dev key delete openai
//! ```

use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;
use veilr_contract::redact::redacting_fmt_layer;
use veilr_contract::{CoreEvent, EventSink, SecretsService, SettingsService};
use veilr_store::{KeyringSecretsService, SqliteSettingsService, Store};
use zeroize::Zeroizing;

/// Credential Manager service used unless `--keyring-service` says otherwise.
const DEV_KEYRING_SERVICE: &str = "veilr-dev";

/// Run Veilr's Track B services (storage, settings, keys) without the app.
#[derive(Debug, Parser)]
#[command(name = "veilr-dev", version, about)]
struct Cli {
    /// App data directory holding `veilr.db` [default: %TEMP%\veilr-dev].
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,

    /// Credential Manager service for keys. Use `veilr` to work with the real app's keys.
    #[arg(long, global = true, value_name = "NAME", default_value = DEV_KEYRING_SERVICE)]
    keyring_service: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Non-secret settings stored in the database.
    #[command(subcommand)]
    Settings(SettingsCmd),
    /// Provider API keys in Windows Credential Manager.
    #[command(subcommand)]
    Key(KeyCmd),
}

#[derive(Debug, Subcommand)]
enum SettingsCmd {
    /// Print the current settings as JSON (defaults are stored on first use).
    Show,
}

#[derive(Debug, Subcommand)]
enum KeyCmd {
    /// Store a provider's key. Prompts with hidden input, or reads one line from stdin
    /// when piped. The key is never accepted as an argument (it would end up in shell
    /// history).
    Set {
        /// Provider id, for example `openai` or `openai_compat:groq`.
        provider: String,
    },
    /// Say whether a key is stored for a provider (never prints the key).
    Status {
        /// Provider id.
        provider: String,
    },
    /// Remove a provider's key.
    Delete {
        /// Provider id.
        provider: String,
    },
}

/// Prints user-facing errors (for example the DB write warning) to stderr.
struct StderrEvents;

impl EventSink for StderrEvents {
    fn emit(&self, ev: CoreEvent) {
        if let CoreEvent::UserError(e) = ev {
            eprintln!("warning: {}", e.message);
        }
    }
}

fn init_logging() {
    // All output goes through the redaction layer (SET-003), to stderr.
    let filter = EnvFilter::try_from_env("VEILR_LOG").unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(redacting_fmt_layer(std::io::stderr))
        .try_init();
}

fn data_dir(cli: &Cli) -> PathBuf {
    cli.data_dir
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join("veilr-dev"))
}

fn read_key(provider: &str) -> anyhow::Result<Zeroizing<String>> {
    let key = if std::io::stdin().is_terminal() {
        Zeroizing::new(
            rpassword::prompt_password(format!("Key for {provider} (input hidden): "))
                .context("couldn't read the key from the terminal")?,
        )
    } else {
        let mut line = Zeroizing::new(String::new());
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .context("couldn't read the key from stdin")?;
        line
    };
    if key.trim().is_empty() {
        bail!("no key given");
    }
    Ok(key)
}

fn settings_show(cli: &Cli) -> anyhow::Result<()> {
    let dir = data_dir(cli);
    let store = Store::open(&dir, Arc::new(StderrEvents))
        .with_context(|| format!("couldn't open the database in {}", dir.display()))?;
    eprintln!("database: {}", store.path().display());
    let svc = SqliteSettingsService::load_blocking(store.writer().clone())?;
    let settings = svc.subscribe().borrow().clone();
    println!("{}", serde_json::to_string_pretty(&settings)?);
    store.writer().shutdown(Duration::from_secs(5))?;
    Ok(())
}

fn key_cmd(cli: &Cli, cmd: &KeyCmd, rt: &tokio::runtime::Runtime) -> anyhow::Result<()> {
    let secrets = KeyringSecretsService::with_service(&cli.keyring_service);
    let service = &cli.keyring_service;
    match cmd {
        KeyCmd::Set { provider } => {
            let key = read_key(provider)?;
            rt.block_on(secrets.set(provider, &key))?;
            println!("Stored the key for {provider} (Credential Manager service \"{service}\").");
        }
        KeyCmd::Status { provider } => {
            let has = rt.block_on(secrets.has(provider))?;
            println!("{provider}: {}", if has { "key set" } else { "no key" });
        }
        KeyCmd::Delete { provider } => {
            rt.block_on(secrets.delete(provider))?;
            println!("Removed the key for {provider} (if there was one).");
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    init_logging();
    let cli = Cli::parse();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .context("couldn't start the async runtime")?;
    match &cli.command {
        Command::Settings(SettingsCmd::Show) => settings_show(&cli),
        Command::Key(cmd) => key_cmd(&cli, cmd, &rt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn defaults_are_sandboxed() {
        let cli = Cli::parse_from(["veilr-dev", "settings", "show"]);
        assert_eq!(cli.keyring_service, DEV_KEYRING_SERVICE);
        assert!(data_dir(&cli).ends_with("veilr-dev"));
    }
}
