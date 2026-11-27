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
//!
//! veilr-dev provider add openai --kind openai
//! veilr-dev provider add openai_compat:ollama --kind openai-compat --no-key
//! veilr-dev provider add azure --kind azure --base-url https://my-res.openai.azure.com
//! veilr-dev provider list
//! veilr-dev provider test openai
//! veilr-dev provider models openai --refresh
//! veilr-dev provider add opencode_go --kind opencode-go
//! veilr-dev provider go-usage
//! veilr-dev provider vision-check opencode_go <model>
//! veilr-dev chat --provider openai --model gpt-5-mini "Say hello"
//! veilr-dev chat --provider gemini --model gemini-2.5-flash --image shot.png "What is this?"
//!
//! veilr-dev key set deepgram
//! veilr-dev stt --engine deepgram --wav call.wav
//! veilr-dev stt --engine openai --wav call.wav --utterance-ms 5000
//! ```

use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use std::io::Write as _;
use std::time::Instant;

use anyhow::{anyhow, bail, Context};
use clap::{Parser, Subcommand, ValueEnum};
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;
use veilr_contract::redact::redacting_fmt_layer;
use veilr_contract::{
    CoreEvent, EventSink, ProviderConfig, ProviderKind, ProviderService, SecretsService,
    SettingsService, Tier, UserError,
};
use veilr_llm::{
    stream_with_policy, ChatDelta, ChatMessage, ChatRequest, ContentPart, LlmProviderService,
    UsagePoll,
};
use veilr_store::{KeyringSecretsService, SqliteSettingsService, Store};
use zeroize::Zeroizing;

mod stt;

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
    /// Configured AI providers.
    #[command(subcommand)]
    Provider(ProviderCmd),
    /// Stream one answer from a provider to stdout.
    Chat(ChatArgs),
    /// Transcribe a WAV file with a cloud STT engine and print the segments.
    Stt(stt::SttArgs),
}

/// Adapter kinds, as typed on the command line.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum KindArg {
    /// OpenAI.
    Openai,
    /// Anthropic.
    Anthropic,
    /// Google Gemini.
    Gemini,
    /// Azure AI Foundry.
    Azure,
    /// Any OpenAI-compatible endpoint (Groq, DeepSeek, Ollama, ...).
    OpenaiCompat,
    /// OpenCode Go (no base URL needed).
    OpencodeGo,
}

impl From<KindArg> for ProviderKind {
    fn from(k: KindArg) -> Self {
        match k {
            KindArg::Openai => ProviderKind::OpenAi,
            KindArg::Anthropic => ProviderKind::Anthropic,
            KindArg::Gemini => ProviderKind::Gemini,
            KindArg::Azure => ProviderKind::Azure,
            KindArg::OpenaiCompat => ProviderKind::OpenaiCompat,
            KindArg::OpencodeGo => ProviderKind::OpencodeGo,
        }
    }
}

#[derive(Debug, Subcommand)]
enum ProviderCmd {
    /// Add or update a provider. Store its key with `key set <id>`.
    Add {
        /// Provider id: `openai`, `anthropic`, `gemini`, `azure`, or
        /// `openai_compat:<name>` (presets: groq, deepseek, cerebras, openrouter, ollama,
        /// lmstudio).
        id: String,
        /// Adapter.
        #[arg(long, value_enum)]
        kind: KindArg,
        /// Display name [default: the id].
        #[arg(long)]
        name: Option<String>,
        /// Base URL (required for azure and custom OpenAI-compatible providers).
        #[arg(long)]
        base_url: Option<String>,
        /// The provider needs no key (local Ollama / LM Studio).
        #[arg(long)]
        no_key: bool,
        /// Allow plain HTTP to a non-local host (SEC-007).
        #[arg(long)]
        allow_insecure_http: bool,
    },
    /// List configured providers and whether each has a key.
    List,
    /// "Test connection" (LLM-011).
    Test {
        /// Provider id.
        id: String,
    },
    /// List a provider's models.
    Models {
        /// Provider id.
        id: String,
        /// Bypass the 24-hour cache.
        #[arg(long)]
        refresh: bool,
    },
    /// OpenCode Go allowance for the 5-hour, weekly and monthly windows (OCG-006).
    GoUsage,
    /// Send a tiny test image and record whether the model can see it (OCG-009).
    VisionCheck {
        /// Provider id.
        id: String,
        /// Model id.
        model: String,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TierArg {
    /// Fast tier timeouts (first token 30 s by default).
    Fast,
    /// Smart tier timeouts (first token 60 s by default).
    Smart,
}

#[derive(Debug, clap::Args)]
struct ChatArgs {
    /// Provider id.
    #[arg(long)]
    provider: String,
    /// Model id (Azure: deployment name).
    #[arg(long)]
    model: String,
    /// System prompt.
    #[arg(long, default_value = "You are a concise assistant.")]
    system: String,
    /// Attach an image (png, jpg, webp, gif). Repeatable.
    #[arg(long, value_name = "PATH")]
    image: Vec<PathBuf>,
    /// Which tier's timeouts to use.
    #[arg(long, value_enum, default_value = "fast")]
    tier: TierArg,
    /// Output token cap.
    #[arg(long, default_value_t = 512)]
    max_tokens: u32,
    /// Sampling temperature [default: provider default].
    #[arg(long)]
    temperature: Option<f32>,
    /// The question.
    prompt: String,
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

/// Turns a [`UserError`] into a CLI error with the same plain-English message.
fn user(e: UserError) -> anyhow::Error {
    anyhow!("{}", e.message)
}

fn image_mime(path: &std::path::Path) -> anyhow::Result<&'static str> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    Ok(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => bail!("{} is not a png, jpg, webp or gif image", path.display()),
    })
}

/// Opens the database and builds the provider service.
fn open_services(
    cli: &Cli,
    rt: &tokio::runtime::Runtime,
) -> anyhow::Result<(Store, LlmProviderService)> {
    let dir = data_dir(cli);
    let store = Store::open(&dir, Arc::new(StderrEvents))
        .with_context(|| format!("couldn't open the database in {}", dir.display()))?;
    let settings = Arc::new(SqliteSettingsService::load_blocking(
        store.writer().clone(),
    )?);
    let secrets = Arc::new(KeyringSecretsService::with_service(&cli.keyring_service));
    let svc = rt
        .block_on(LlmProviderService::new(settings, secrets))
        .map_err(user)?;
    Ok((store, svc))
}

async fn provider_run(svc: &LlmProviderService, cmd: &ProviderCmd) -> anyhow::Result<()> {
    match cmd {
        ProviderCmd::Add {
            id,
            kind,
            name,
            base_url,
            no_key,
            allow_insecure_http,
        } => {
            let info = svc
                .save(ProviderConfig {
                    id: id.clone(),
                    kind: (*kind).into(),
                    name: name.clone().unwrap_or_else(|| id.clone()),
                    base_url: base_url.clone(),
                    requires_key: !no_key,
                    allow_insecure_http: *allow_insecure_http,
                })
                .await
                .map_err(user)?;
            println!("Saved provider {}.", info.config.id);
            if info.config.requires_key && !info.has_key {
                println!(
                    "Next: store its key with `veilr-dev key set {}`.",
                    info.config.id
                );
            }
        }
        ProviderCmd::List => {
            let list = svc.list().await.map_err(user)?;
            if list.is_empty() {
                println!("No providers. Add one with `veilr-dev provider add`.");
            }
            for p in list {
                let key = if !p.config.requires_key {
                    "no key needed"
                } else if p.has_key {
                    "key set"
                } else {
                    "NO KEY"
                };
                println!(
                    "{:<28} {:<14} {:<14} {}",
                    p.config.id,
                    format!("{:?}", p.config.kind),
                    key,
                    p.config.base_url.as_deref().unwrap_or("(default URL)")
                );
            }
        }
        ProviderCmd::Test { id } => {
            let r = svc.test(id).await.map_err(user)?;
            let ms = r
                .latency_ms
                .map(|m| format!(" in {m} ms"))
                .unwrap_or_default();
            match r.error {
                None => println!("OK{ms}"),
                Some(e) => bail!("failed{ms}: {}", e.message),
            }
        }
        ProviderCmd::GoUsage => {
            let u = svc
                .poll_go_usage(UsagePoll::SettingsOpened)
                .await
                .map_err(user)?
                .ok_or_else(|| anyhow!("no usage returned"))?;
            for (label, w) in [
                ("5-hour", &u.five_hour),
                ("weekly", &u.weekly),
                ("monthly", &u.monthly),
            ] {
                println!(
                    "{label:<8} {:>5.1}%  resets {}",
                    if w.limit > 0.0 {
                        w.used / w.limit * 100.0
                    } else {
                        0.0
                    },
                    w.resets_at.as_deref().unwrap_or("?")
                );
            }
            if veilr_llm::opencode_go::usage_warning(&u) {
                println!("WARNING: at least one window is at 90% or more.");
            }
        }
        ProviderCmd::VisionCheck { id, model } => {
            let ok = svc.vision_check(id, model).await.map_err(user)?;
            println!(
                "{model}: {}",
                if ok {
                    "sees images (vision on)"
                } else {
                    "can't see images (vision off)"
                }
            );
        }
        ProviderCmd::Models { id, refresh } => {
            let models = svc.models(id, *refresh).await.map_err(user)?;
            if models.is_empty() {
                println!("{id} can't list its models; enter the model id by hand.");
            }
            for m in models {
                println!(
                    "{:<48} {}{}",
                    m.id,
                    m.name.unwrap_or_default(),
                    if m.vision { "  [vision]" } else { "" }
                );
            }
        }
    }
    Ok(())
}

fn provider_cmd(cli: &Cli, cmd: &ProviderCmd, rt: &tokio::runtime::Runtime) -> anyhow::Result<()> {
    let (store, svc) = open_services(cli, rt)?;
    let result = rt.block_on(provider_run(&svc, cmd));
    store.writer().shutdown(Duration::from_secs(5))?;
    result
}

fn chat_request(args: &ChatArgs) -> anyhow::Result<ChatRequest> {
    let mut msg = ChatMessage::user(args.prompt.clone());
    for path in &args.image {
        let mime = image_mime(path)?;
        let bytes =
            std::fs::read(path).with_context(|| format!("couldn't read {}", path.display()))?;
        msg = msg.with_part(ContentPart::image(mime, bytes));
    }
    Ok(ChatRequest {
        model: args.model.clone(),
        system: args.system.clone(),
        messages: vec![msg],
        max_output_tokens: args.max_tokens,
        temperature: args.temperature,
        conversation_id: None,
    })
}

async fn chat_run(svc: &LlmProviderService, args: &ChatArgs) -> anyhow::Result<()> {
    let req = chat_request(args)?;
    let tier = match args.tier {
        TierArg::Fast => Tier::Fast,
        TierArg::Smart => Tier::Smart,
    };
    let provider = svc.provider(&args.provider).await.map_err(user)?;
    let policy = svc.policy(tier).await;
    let start = Instant::now();
    let mut first: Option<Duration> = None;
    let mut usage = None;
    let mut stream = stream_with_policy(provider, req, policy, CancellationToken::new());
    let mut out = std::io::stdout().lock();
    while let Some(item) = stream.next().await {
        match item {
            Ok(ChatDelta::Text(t)) => {
                first.get_or_insert_with(|| start.elapsed());
                out.write_all(t.as_bytes())?;
                out.flush()?;
            }
            Ok(ChatDelta::Usage {
                input_tokens,
                output_tokens,
            }) => usage = Some((input_tokens, output_tokens)),
            Ok(ChatDelta::FellBack { from, to, model }) => {
                eprintln!(
                    "[{}]",
                    veilr_llm::fallback::fallback_notice(&from, &to, &model)
                );
            }
            Ok(ChatDelta::Done) => break,
            Err(e) => {
                writeln!(out)?;
                bail!("{}", e.to_user_error(&args.provider).message);
            }
        }
    }
    writeln!(out)?;
    let usage = usage
        .map(|(i, o)| format!("{i} in / {o} out tokens, "))
        .unwrap_or_default();
    let first = first
        .map(|d| format!("first token {} ms, ", d.as_millis()))
        .unwrap_or_default();
    eprintln!("[{usage}{first}total {} ms]", start.elapsed().as_millis());
    Ok(())
}

fn chat(cli: &Cli, args: &ChatArgs, rt: &tokio::runtime::Runtime) -> anyhow::Result<()> {
    let (store, svc) = open_services(cli, rt)?;
    let result = rt.block_on(chat_run(&svc, args));
    store.writer().shutdown(Duration::from_secs(5))?;
    result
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
        .enable_all()
        .build()
        .context("couldn't start the async runtime")?;
    match &cli.command {
        Command::Settings(SettingsCmd::Show) => settings_show(&cli),
        Command::Key(cmd) => key_cmd(&cli, cmd, &rt),
        Command::Provider(cmd) => provider_cmd(&cli, cmd, &rt),
        Command::Chat(args) => chat(&cli, args, &rt),
        Command::Stt(args) => rt.block_on(stt::run(args, &cli.keyring_service)),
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
    fn stt_args_parse() {
        let cli = Cli::parse_from([
            "veilr-dev",
            "stt",
            "--engine",
            "deepgram",
            "--wav",
            "call.wav",
            "--language",
            "auto",
        ]);
        let Command::Stt(a) = cli.command else {
            panic!("expected stt");
        };
        assert!(matches!(a.engine, stt::EngineArg::Deepgram));
        assert_eq!(a.language, "auto");
        assert!(matches!(a.channel, stt::ChannelArg::Them));
        assert_eq!(a.utterance_ms, 0);
    }

    #[test]
    fn defaults_are_sandboxed() {
        let cli = Cli::parse_from(["veilr-dev", "settings", "show"]);
        assert_eq!(cli.keyring_service, DEV_KEYRING_SERVICE);
        assert!(data_dir(&cli).ends_with("veilr-dev"));
    }

    #[test]
    fn chat_args_parse() {
        let cli = Cli::parse_from([
            "veilr-dev",
            "chat",
            "--provider",
            "openai",
            "--model",
            "m",
            "--image",
            "a.PNG",
            "--tier",
            "smart",
            "hi",
        ]);
        let Command::Chat(a) = cli.command else {
            panic!("expected chat");
        };
        assert_eq!(a.prompt, "hi");
        assert!(matches!(a.tier, TierArg::Smart));
        assert_eq!(image_mime(&a.image[0]).ok(), Some("image/png"));
        assert!(image_mime(std::path::Path::new("x.bmp")).is_err());
    }
}
