//! `voxctrl-server` — the headless half of VoxCtrl's client-server setup.
//!
//! It loads one speech model and serves it over an OpenAI-compatible HTTP API,
//! so a VoxCtrl client (or anything else that speaks that API) can dictate
//! without holding a model in its own memory. No window, no tray, no audio
//! device: it runs on a machine nobody is sitting at. See `docs/server.md`.
//!
//! This library is the whole server. Two programs start it: the
//! `voxctrl-server` binary (Docker, systemd), and the desktop app when it is
//! run as `voxctrl --server`, which is how one AppImage download covers both
//! the client and the server. See [`main_with`].

mod advice;
mod agent_log;
mod audio;
mod backup;
mod cleanup;
#[cfg(test)]
mod client_contract_tests;
mod config;
mod cores;
mod engine;
mod events;
mod http;
mod isolation;
mod keys;
mod limits;
mod live_tail;
mod llm;
mod plain_http;
mod queue;
mod speech;
mod system;
mod tls;
mod voices;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use tracing::{info, warn};

use config::ServerConfig;

const HELP: &str = "\
voxctrl-server — run VoxCtrl's speech models for clients on your network

USAGE:
    voxctrl-server [OPTIONS]

OPTIONS:
    -c, --config <PATH>   Config file to use
                          [default: ~/.config/voxctrl/server.toml]
    -b, --bind <ADDR>     Address and port to listen on, e.g. 0.0.0.0:8787
                          (overrides the config file and VOXCTRL_SERVER_BIND)
        --print-config    Print the settings the server would start with
                          (API key hidden) and exit
        --pairing-code    Print the code a VoxCtrl app pastes to connect to
                          this server (address, API key and, with encryption
                          on, the certificate fingerprint) and exit
        --voice-isolation <on|off>
                          Turn voice isolation on or off in the config file
                          and exit; restart the server to apply it. With it
                          on, each client's recordings keep only the voice
                          its user enrolled (docs/voice-isolation.md)
        --healthcheck     Ask the server already running with these settings
                          whether it is up; exits 0 if so, 1 if not. This is
                          what the container's health check runs
    -h, --help            Print this help
    -V, --version         Print the version

ENVIRONMENT (each overrides the config file):
    VOXCTRL_SERVER_CONFIG            Config file path
    VOXCTRL_SERVER_BIND              Address and port to listen on
    VOXCTRL_SERVER_API_KEY           Key clients must present
    VOXCTRL_SERVER_REQUIRE_API_KEY   false = accept requests with no key
    VOXCTRL_SERVER_ADMIN_TOKEN       Token for the admin API that makes and
                                     revokes per-user keys (off when empty)
    VOXCTRL_SERVER_PUBLIC_URL        https:// address clients reach this
                                     server at behind a proxy, for new keys
    VOXCTRL_SERVER_BACKEND           whisper-cpp | moonshine | parakeet | cohere
    VOXCTRL_SERVER_MODEL             Model for that backend, e.g. large-v3-turbo
    VOXCTRL_SERVER_DEVICE            auto | cpu
    VOXCTRL_SERVER_LANGUAGE          Language code, or auto
    VOXCTRL_SERVER_MAX_UPLOAD_MB     Largest upload accepted
    VOXCTRL_SERVER_LLM               true = answer clients' AI-processing requests
                                     with the language model service below
    VOXCTRL_SERVER_LLM_ENDPOINT      That service's address (OpenAI-compatible),
                                     e.g. http://localhost:11434 for Ollama
    VOXCTRL_SERVER_LLM_MODEL         The model it should answer with
    VOXCTRL_SERVER_LLM_API_KEY       The service's key, if it needs one
    VOXCTRL_SERVER_AGENT             true = let clients talk to an AI agent by voice
                                     (\"Hey Carl, …\", or \"Hey Vox, …\" with no name)
    VOXCTRL_SERVER_AGENT_URL         The agent's API address, e.g. http://hermes:8642
    VOXCTRL_SERVER_AGENT_API_KEY     The agent's key (Hermes's API_SERVER_KEY)
    VOXCTRL_SERVER_AGENT_NAME        The agent's name (\"Hey Carl\"), default none (\"Vox\")
    VOXCTRL_SERVER_AGENT_TIMEOUT_SECS    Longest one turn may run, default 300
    VOXCTRL_SERVER_AGENT_IDLE_MINUTES    Minutes before a quiet conversation ends, default 30
    VOXCTRL_SERVER_VOICE_ISOLATION   true = keep only each client's enrolled voice
    VOXCTRL_SERVER_VOICE_ISOLATION_GPU         false = keep voice isolation on the CPU
    VOXCTRL_SERVER_VOICE_ISOLATION_PRECISION   auto | int8 | int8-full | fp16 | fp32
    VOXCTRL_SERVER_VOICE_ISOLATION_THREADS     CPU threads per isolation (0 = cores, up to 4)
    VOXCTRL_SERVER_VOICE_ISOLATION_LIVE        auto (GPU only) | true | false: isolate live text
    VOXCTRL_SERVER_TLS               true = encrypt connections (HTTPS only);
                                     clients connect with the pairing code
    VOXCTRL_SERVER_PUBLIC_HOST       Name or IP address clients reach this
                                     machine by, for the pairing code
    VOXCTRL_SERVER_CLEANUP           true = clean up dictation for clients
                                     (downloads the S1-mini model, ~470 MB)
    VOXCTRL_SERVER_CLEANUP_GPU       false = keep the cleanup model on the CPU
    VOXCTRL_SERVER_TTS               true = speak for clients (text-to-speech)
    VOXCTRL_SERVER_TTS_ENGINE        piper, espeak, pocket_tts, breeze_tts_2,
                                     vox_cpm_2, kitten_tts_2, reverb,
                                     qwen3_tts, phonon or neutts
    VOXCTRL_SERVER_TTS_ENGINES       Several engines for clients to choose
                                     between, comma-separated; first = default
    VOXCTRL_SERVER_TTS_VOICE         Default voice for the default engine
    VOXCTRL_SERVER_AUDIOCPP_SERVER   audiocpp_server binary to use instead of
                                     the managed one (Reverb needs a build
                                     with the reverb family)
    VOXCTRL_SERVER_TRANSCRIPTION_WORKERS  Copies of the speech model to load
                                     (each runs one request at once), default 1
    VOXCTRL_SERVER_SPEECH_WORKERS    Copies of the text-to-speech engine, default 1
    VOXCTRL_SERVER_MAX_WAITING_PER_WORKER  Requests that may wait per copy, default 8
    VOXCTRL_SERVER_MAX_WAITING_PER_KEY     Requests one key may have waiting, default 4
    VOXCTRL_SERVER_MAX_WAIT_SECS     Longest a request waits for a copy, default 30

Full guide: docs/server.md
";

#[derive(Debug, Default, PartialEq)]
struct Cli {
    config: Option<PathBuf>,
    bind: Option<String>,
    print_config: bool,
    healthcheck: bool,
    pairing_code: bool,
    /// `--voice-isolation on|off`: write the switch to the config file and exit.
    voice_isolation: Option<bool>,
}

/// What the command line asked for.
#[derive(Debug, PartialEq)]
enum Invocation {
    Run(Cli),
    Help,
    Version,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Invocation> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        // Accept both `--flag value` and `--flag=value`.
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = |name: &str| -> Result<String> {
            inline
                .clone()
                .or_else(|| args.next())
                .with_context(|| format!("{name} needs a value. Run with --help for usage."))
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(Invocation::Help),
            "-V" | "--version" => return Ok(Invocation::Version),
            "-c" | "--config" => cli.config = Some(PathBuf::from(value("--config")?)),
            "-b" | "--bind" => cli.bind = Some(value("--bind")?),
            "--print-config" => cli.print_config = true,
            "--healthcheck" => cli.healthcheck = true,
            "--pairing-code" => cli.pairing_code = true,
            "--voice-isolation" => {
                cli.voice_isolation = Some(match value("--voice-isolation")?.trim().to_ascii_lowercase().as_str() {
                    "on" | "true" | "yes" | "1" => true,
                    "off" | "false" | "no" | "0" => false,
                    other => bail!("--voice-isolation takes on or off, got '{other}'"),
                })
            }
            other => bail!("Unknown option '{other}'. Run with --help for usage."),
        }
    }
    Ok(Invocation::Run(cli))
}

/// How the server was started, as a person would type it: `voxctrl-server`,
/// or `VoxCtrl.AppImage --server` from the desktop app. Used wherever the
/// server tells someone what to run.
static PROGRAM: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn program() -> &'static str {
    PROGRAM.get().map_or("voxctrl-server", String::as_str)
}

/// The help text, with the usage line showing how this server was started.
fn help() -> String {
    HELP.replacen("    voxctrl-server [OPTIONS]", &format!("    {} [OPTIONS]", program()), 1)
}

/// Run the server as a command-line program and return its exit code.
///
/// `program` is how it was started, for messages (see [`PROGRAM`]); `args`
/// are its options, without the program name. Blocks until the server stops.
/// Sets up logging and its own async runtime, so call it from a plain `main`
/// before anything else has done either.
pub fn main_with(program: &str, args: impl IntoIterator<Item = String>) -> i32 {
    let _ = PROGRAM.set(program.to_string());
    let program = self::program();
    let cli = match parse_args(args) {
        Ok(Invocation::Help) => {
            print!("{}", help());
            return 0;
        }
        Ok(Invocation::Version) => {
            println!("voxctrl-server {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Ok(Invocation::Run(cli)) => cli,
        Err(e) => {
            eprintln!("{program}: {e:#}");
            return 2;
        }
    };

    {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;
        tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(std::io::stderr)
                    // Colour codes only for a terminal: in `journalctl` and
                    // `docker logs` they would show up as escape sequences.
                    .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr())),
            )
            // Warnings and errors also go to `/admin/v1/events`.
            .with(events::Layer)
            .with(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .init();
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("{program}: could not start the async runtime: {e}");
            return 1;
        }
    };
    let result = runtime.block_on(run(cli));
    // Stopped on its own terms, with or without an error: not a crash.
    events::events().end_run();
    if let Err(e) = result {
        // `{:#}` prints the whole cause chain on one line.
        eprintln!("{program}: {e:#}");
        return 1;
    }
    if RESTARTING.load(std::sync::atomic::Ordering::SeqCst) {
        // Not 0, so `Restart=on-failure` (systemd) starts it again too;
        // Docker's `unless-stopped` does for any code.
        eprintln!("{program}: stopped to start again with a restored backup");
        return RESTART_EXIT_CODE;
    }
    0
}

/// Exit code after `/admin/v1/restore` asked for a restart (EX_TEMPFAIL).
pub const RESTART_EXIT_CODE: i32 = 75;

static RESTARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn restart_signal() -> &'static tokio::sync::Notify {
    static SIGNAL: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    SIGNAL.get_or_init(tokio::sync::Notify::new)
}

/// Stop the server so whatever supervises it (Docker, systemd) starts it
/// again: settings restored from a backup only load at start.
pub(crate) fn request_restart() {
    RESTARTING.store(true, std::sync::atomic::Ordering::SeqCst);
    restart_signal().notify_one();
}

/// Download and load the voice isolation model, or say why this build can't.
/// Returns the isolation and a description of where it runs.
async fn prepare_isolation(cfg: &config::VoiceIsolationConfig) -> Result<(isolation::Isolation, String)> {
    #[cfg(feature = "voice-isolation")]
    {
        let model = isolation::VoxLock::prepare(cfg).await?;
        let described = model.describe();
        let live = cfg.live.applies(model.on_gpu());
        let isolation = isolation::Isolation::new(
            Arc::new(model),
            isolation::SampleStore::new(isolation::SampleStore::default_root()),
            live,
        );
        Ok((isolation, described))
    }
    #[cfg(not(feature = "voice-isolation"))]
    {
        let _ = cfg;
        bail!(
            "voice_isolation.enabled is set, but this server was built without voice isolation. \
             Rebuild with the `voice-isolation` feature, or turn the setting off."
        )
    }
}

async fn run(cli: Cli) -> Result<()> {
    let env = |name: &str| std::env::var(name).ok();
    let path = cli
        .config
        .clone()
        .or_else(|| env("VOXCTRL_SERVER_CONFIG").filter(|v| !v.trim().is_empty()).map(PathBuf::from))
        .unwrap_or_else(ServerConfig::default_path);

    // The file's own contents are kept apart from the effective settings, so
    // that saving a generated key never writes an environment override into it.
    let mut file_config = ServerConfig::load(&path)?;
    let mut effective = file_config.clone();
    effective.apply_env(env)?;
    if let Some(bind) = &cli.bind {
        effective.bind = bind.clone();
    }
    effective.validate()?;

    // Beside the config file, so it is kept wherever the API key is kept.
    let identity_dir = path.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));

    if cli.healthcheck {
        let fingerprint = match effective.tls.enabled {
            true => Some(tls::Identity::load_or_create(&identity_dir)?.0.fingerprint()),
            false => None,
        };
        return healthcheck(&effective.bind, fingerprint.as_deref());
    }

    if cli.pairing_code {
        if effective.require_api_key && effective.api_key.is_empty() {
            bail!(
                "This server has no API key yet: one is made the first time it starts. \
                 Start the server once, then ask for the pairing code again."
            );
        }
        let fingerprint = match effective.tls.enabled {
            true => Some(tls::Identity::load_or_create(&identity_dir)?.0.fingerprint()),
            false => None,
        };
        println!("{}", pairing_code(&effective, fingerprint).encode());
        return Ok(());
    }

    if let Some(on) = cli.voice_isolation {
        file_config.voice_isolation.enabled = on;
        file_config.save(&path)?;
        let state = if on { "on" } else { "off" };
        println!("Voice isolation is now {state} in {}. Restart the server to apply it.", path.display());
        if std::env::var("VOXCTRL_SERVER_VOICE_ISOLATION").is_ok_and(|v| !v.trim().is_empty()) {
            println!("Note: VOXCTRL_SERVER_VOICE_ISOLATION is set and overrides the file.");
        }
        if on {
            println!(
                "On the next start the server downloads the model (74 MB) once. Each client then records a \
                 voice sample in Settings → Audio → Voice isolation."
            );
        }
        return Ok(());
    }

    if cli.print_config {
        let mut shown = effective.clone();
        if !shown.api_key.is_empty() {
            shown.api_key = "(set)".into();
        }
        // The Hugging Face token is a secret too.
        if !shown.admin_token.is_empty() {
            shown.admin_token = "(set)".into();
        }
        if !shown.llm.api_key.is_empty() {
            shown.llm.api_key = "(set)".into();
        }
        if !shown.agent.api_key.is_empty() {
            shown.agent.api_key = "(set)".into();
        }
        if shown.tts.hf_token.as_deref().is_some_and(|t| !t.is_empty()) {
            shown.tts.hf_token = Some("(set)".into());
        }
        println!("# Effective settings: {} plus environment and flags", path.display());
        print!("{}", toml::to_string_pretty(&shown).context("Could not print the config")?);
        return Ok(());
    }

    // From here on this is a run of the server: note it, so a crash is
    // reported at the next start (`/admin/v1/events`).
    events::events().start_run(&identity_dir);

    let mut generated_key = false;
    if effective.require_api_key && effective.api_key.is_empty() {
        let key = config::generate_api_key()?;
        file_config.api_key = key.clone();
        effective.api_key = key;
        generated_key = true;
        match file_config.save(&path) {
            Ok(()) => info!("Generated an API key and saved it to {}", path.display()),
            Err(e) => warn!(
                "Generated an API key but could not save it ({e:#}). It will change on every \
                 restart: set VOXCTRL_SERVER_API_KEY, or make {} writable.",
                path.display()
            ),
        }
    }
    if !effective.require_api_key {
        warn!("require_api_key is off: anyone who can reach {} can send audio to this server", effective.bind);
    }

    let engine = engine::Engine::prepare(&effective).await?;
    let model_id = engine.info().model_id();

    let cleaner: Option<Arc<dyn cleanup::Cleaner>> = if effective.cleanup.enabled {
        Some(Arc::new(cleanup::S1MiniCleaner::prepare(effective.cleanup.gpu).await?))
    } else {
        None
    };
    let cleanup_line = match &cleaner {
        Some(c) => format!("on ({})", c.model()),
        None => "off (set cleanup.enabled or VOXCTRL_SERVER_CLEANUP to offer it)".to_string(),
    };

    let relay = match effective.llm.enabled {
        true => Some(Arc::new(llm::LlmRelay::prepare(&effective.llm).await?)),
        false => None,
    };
    let llm_line = match &relay {
        Some(relay) => format!("on ({} at {})", relay.model(), effective.llm.endpoint.trim()),
        None => "off (set llm.enabled or VOXCTRL_SERVER_LLM to offer it)".to_string(),
    };

    let agent = match effective.agent.enabled {
        true => Some(Arc::new(voxctrl_agent::Agent::prepare(&effective.agent.settings(&identity_dir)).await?)),
        false => None,
    };
    let agent_line = match &agent {
        Some(agent) => format!("on ({} at {})", agent.name(), agent.base()),
        None => "off (set agent.enabled or VOXCTRL_SERVER_AGENT to offer it)".to_string(),
    };

    let speaker: Option<Arc<dyn speech::Speaker>> = if effective.tts.enabled {
        Some(Arc::new(
            speech::EngineSpeaker::prepare(
                effective.tts.clone(),
                &effective.speech.engines,
                effective.capacity.speech_workers,
            )
            .await?,
        ))
    } else {
        None
    };
    let speech_line = match &speaker {
        Some(s) => {
            let engines: Vec<String> = s.engines().into_iter().map(|e| e.id).collect();
            format!("on ({}), clients may upload voices", engines.join(", "))
        }
        None => "off (set tts.enabled or VOXCTRL_SERVER_TTS to offer it)".to_string(),
    };

    let (isolation, isolation_line) = match effective.voice_isolation.enabled {
        true => {
            let (isolation, described) = prepare_isolation(&effective.voice_isolation).await?;
            let line = format!(
                "on (VoxLock {described}, live text {}); clients enroll at /v1/voice-sample",
                if isolation.live { "isolated too" } else { "not isolated" }
            );
            (Some(Arc::new(isolation)), line)
        }
        false => (None, "off (set voice_isolation.enabled or VOXCTRL_SERVER_VOICE_ISOLATION to offer it)".to_string()),
    };

    let identity = match effective.tls.enabled {
        true => {
            let (identity, made) = tls::Identity::load_or_create(&identity_dir)?;
            if made {
                info!("Made a certificate for this server and saved it in {}", identity_dir.display());
            }
            Some(identity)
        }
        false => None,
    };

    // Per-user keys: read whenever the server requires a key, so keys made
    // earlier keep working even with the admin API turned off.
    let key_store = match effective.require_api_key {
        true => Some(Arc::new(keys::KeyStore::open(keys::KeyStore::default_path(&identity_dir))?)),
        false => None,
    };
    let users_line = match (&key_store, effective.admin_token.is_empty()) {
        (None, _) => "off (no key is required)".to_string(),
        (Some(store), true) => {
            format!("{} active; admin API off (set admin_token to manage them)", store.active_count())
        }
        (Some(store), false) => format!("{} active; admin API on at /admin/v1/keys", store.active_count()),
    };
    let users = http::UserKeys {
        store: key_store.clone(),
        admin_token: (!effective.admin_token.is_empty()).then(|| effective.admin_token.trim().to_string()),
        connect: connect_info(&effective, identity.as_ref().map(tls::Identity::fingerprint)),
        backup: Some(backup::Files::for_config(&path)),
    };
    if let Some(store) = key_store.clone() {
        // Usage is counted in memory and written every few seconds.
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                every.tick().await;
                if let Err(e) = store.flush() {
                    warn!("Could not save per-user key usage: {e:#}");
                }
            }
        });
    }

    let speech_limits = effective.capacity.limits(speaker.as_ref().map_or(1, |s| s.workers()));
    let state = Arc::new(http::AppState {
        engine,
        cleanup: cleaner,
        llm: relay,
        agent,
        agent_log: Default::default(),
        voices: speaker.is_some().then(|| voices::VoiceStore::new(voices::VoiceStore::default_root())),
        isolation,
        speech: speaker,
        api_key: effective.require_api_key.then(|| effective.api_key.clone()),
        max_upload_bytes: usize::try_from(effective.max_upload_mb.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX),
        users,
        speech_pool: http::SpeechPool(queue::Pool::new("speech", speech_limits)),
        capacity: http::Capacity {
            config: std::sync::Mutex::new(effective.capacity.clone()),
            save_to: Some(path.clone()),
        },
    });
    let monitor = system::monitor();
    monitor.watch(&state.engine.pool_arc());
    if state.speech.is_some() {
        monitor.watch(&state.speech_pool.0);
    }
    // With admin_bind set, the admin API, /metrics and /status move to their own
    // address, so the public port answers only clients.
    let admin_bind = effective.admin_bind.trim().to_string();
    let (app, admin_app) = if admin_bind.is_empty() {
        (http::router(state), None)
    } else {
        (http::client_router(state.clone()), Some(http::admin_router(state)))
    };
    let admin_listener = match &admin_app {
        Some(_) => {
            let l = std::net::TcpListener::bind(&admin_bind)
                .with_context(|| format!("Could not listen on {admin_bind} (admin_bind)"))?;
            l.set_nonblocking(true).context("Could not prepare the admin socket")?;
            Some(l)
        }
        None => None,
    };

    let listener = std::net::TcpListener::bind(&effective.bind)
        .with_context(|| format!("Could not listen on {}", effective.bind))?;
    listener.set_nonblocking(true).context("Could not prepare the listening socket")?;
    let addr = listener.local_addr().unwrap_or_else(|_| effective.bind.parse().expect("validated above"));
    let scheme = if identity.is_some() { "https" } else { "http" };

    info!("voxctrl-server {} is ready", env!("CARGO_PKG_VERSION"));
    info!("  Model:    {model_id}");
    info!("  Cleanup:  {cleanup_line}");
    info!("  Speech:   {speech_line}");
    info!("  AI processing: {llm_line}");
    info!("  Agent:    {agent_line}");
    info!("  Voice isolation: {isolation_line}");
    info!("  Per-user keys: {users_line}");
    info!(
        "  Capacity: {} transcription worker(s), {} speech worker(s); up to {} per worker waiting, {} per key",
        effective.capacity.transcription_workers,
        speech_limits.workers,
        effective.capacity.max_waiting_per_worker,
        effective.capacity.max_waiting_per_key
    );
    info!("  Endpoint: {scheme}://{addr}/v1  (use this machine's address from a client)");
    let admin_addr = admin_listener.as_ref().and_then(|l| l.local_addr().ok()).map_or(addr, |a| a);
    if effective.admin_token.trim().is_empty() {
        info!("  Live load page: off (set admin_token to watch CPU, GPU and queues at /status)");
    } else {
        info!("  Live load page: {scheme}://{admin_addr}/status  (sign in with the admin token)");
        if admin_listener.is_some() {
            info!("  Admin API: {scheme}://{admin_addr}/admin/v1  (only there, not on the public port)");
        } else {
            warn!(
                "  Admin API: on the public port. Set admin_bind (or VOXCTRL_SERVER_ADMIN_BIND), e.g. \
                 127.0.0.1:8789 or a tailnet address, so /admin, /metrics and /status are not reachable \
                 where clients are."
            );
        }
    }
    match &identity {
        Some(identity) => info!(
            "  Encryption: on. Certificate fingerprint {}",
            voxctrl_pairing::display_fingerprint(&identity.fingerprint())
        ),
        None => warn!(
            "  Encryption: off. The API key and every recording cross the network unencrypted. \
             Set enabled = true under [tls] in {} (or VOXCTRL_SERVER_TLS=true) and pair each client again.",
            path.display()
        ),
    }
    if generated_key {
        // The one time the key is shown: nobody has seen it yet, and on a
        // container the log is the only place to read it.
        info!("  API key:  {}", effective.api_key);
        info!(
            "  Pairing code (paste it into the app instead of the address and key): {}",
            pairing_code(&effective, identity.as_ref().map(tls::Identity::fingerprint)).encode()
        );
    } else if effective.require_api_key {
        info!("  API key:  required (set in {} or VOXCTRL_SERVER_API_KEY)", path.display());
        // The code holds the key, so it is not written to the log on every
        // start.
        info!("  Pairing code: run `{} --pairing-code` to print it", program());
    }

    let handle = axum_server::Handle::new();
    let stop = handle.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        stop.graceful_shutdown(Some(std::time::Duration::from_secs(10)));
    });
    let tls = match &identity {
        Some(identity) => Some(axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(identity.server_config()?))),
        None => None,
    };
    if let (Some(admin_app), Some(admin_listener)) = (admin_app, admin_listener) {
        let (tls, handle) = (tls.clone(), handle.clone());
        tokio::spawn(async move {
            if let Err(e) = serve_on(admin_listener, admin_app, tls, handle).await {
                tracing::error!("The admin listener stopped: {e:#}");
            }
        });
    }
    serve_on(listener, app, tls, handle).await?;
    if let Some(store) = &key_store {
        if let Err(e) = store.flush() {
            warn!("Could not save per-user key usage: {e:#}");
        }
    }
    info!("voxctrl-server stopped");
    Ok(())
}

/// Serve `app` on `listener` until `handle` shuts it down: HTTPS when `tls` is
/// given (a plain-HTTP client is told how to pair), plain HTTP otherwise.
async fn serve_on(
    listener: std::net::TcpListener,
    app: axum::Router,
    tls: Option<axum_server::tls_rustls::RustlsConfig>,
    handle: axum_server::Handle,
) -> Result<()> {
    match tls {
        Some(tls) => plain_http::https_server(listener, tls)
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .context("The HTTPS server stopped with an error"),
        None => limits::apply(axum_server::from_tcp(listener))
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .context("The HTTP server stopped with an error"),
    }
}

/// `--healthcheck`: ask the server listening on `bind` for `/health`.
///
/// Built in so the container image needs no curl or wget just to answer
/// Docker's health check. Plain blocking sockets: it runs for a moment in its
/// own short-lived process.
///
/// With encryption on, `fingerprint` is this server's own certificate: the
/// check speaks TLS and accepts that certificate only, as a client would.
fn healthcheck(bind: &str, fingerprint: Option<&str>) -> Result<()> {
    use std::io::{Read, Write};
    use std::time::Duration;

    const REQUEST: &[u8] = b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let target = health_target(bind)?;
    let timeout = Duration::from_secs(5);
    let mut stream = std::net::TcpStream::connect_timeout(&target, timeout)
        .with_context(|| format!("No server is answering on {target}"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let mut response = String::new();
    // A reset after the status line has arrived still tells us the status.
    match fingerprint {
        Some(fingerprint) => {
            let config = Arc::new(voxctrl_pairing::client_tls(fingerprint)?);
            let name = rustls::pki_types::ServerName::try_from("localhost").expect("a valid name");
            let session = rustls::ClientConnection::new(config, name).context("Could not set up encryption")?;
            let mut tls = rustls::StreamOwned::new(session, stream);
            tls.write_all(REQUEST)
                .with_context(|| format!("The server on {target} did not accept an encrypted connection"))?;
            let _ = tls.read_to_string(&mut response);
        }
        None => {
            stream.write_all(REQUEST)?;
            let _ = stream.read_to_string(&mut response);
        }
    }
    if is_healthy_response(&response) {
        println!("ok");
        Ok(())
    } else {
        bail!("The server on {target} did not report healthy: {}", response.lines().next().unwrap_or("no response"))
    }
}

/// The code a client pastes to connect: where the server is, the key, and the
/// certificate fingerprint when it encrypts.
fn pairing_code(config: &ServerConfig, fingerprint: Option<String>) -> voxctrl_pairing::PairingCode {
    let bound: Option<std::net::SocketAddr> = config.bind.parse().ok();
    let host = match config.public_host.trim() {
        "" => match bound {
            // Bound to one particular address: that is the one to use.
            Some(addr) if !addr.ip().is_unspecified() && !addr.ip().is_loopback() => Some(addr.ip().to_string()),
            _ => tls::guess_public_host(),
        },
        host => Some(host.to_string()),
    };
    voxctrl_pairing::PairingCode {
        host,
        port: bound.map_or(8787, |addr| addr.port()),
        api_key: config.require_api_key.then(|| config.api_key.clone()),
        fingerprint,
    }
}

/// Where clients connect, for the admin API's answer to a new key: the
/// pairing code without a key, and the endpoint URL. `public_url` wins for
/// the URL, since behind a proxy that does HTTPS (Tailscale serve, Caddy) the
/// address and port the server listens on are not the ones clients use.
fn connect_info(config: &ServerConfig, fingerprint: Option<String>) -> http::Connect {
    let mut pairing = pairing_code(config, fingerprint);
    pairing.api_key = None;
    // Behind such a proxy clients meet the proxy's certificate, which their
    // own trust store checks, not this server's: no fingerprint to pin.
    let (url, fingerprint) = match config.public_url.trim().trim_end_matches('/') {
        "" => (pairing.host.is_some().then(|| pairing.endpoint("").ok()).flatten(), pairing.fingerprint.clone()),
        url if url.ends_with("/v1") => (Some(url.to_string()), None),
        url => (Some(format!("{url}/v1")), None),
    };
    http::Connect { url, fingerprint, pairing: Some(pairing) }
}

/// Where to reach a server bound to `bind` from the same machine: a wildcard
/// address is not connectable, so it becomes loopback.
fn health_target(bind: &str) -> Result<std::net::SocketAddr> {
    let mut addr: std::net::SocketAddr =
        bind.parse().with_context(|| format!("bind is not an address and port: '{bind}'"))?;
    if addr.ip().is_unspecified() {
        addr.set_ip(match addr {
            std::net::SocketAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
            std::net::SocketAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
        });
    }
    Ok(addr)
}

fn is_healthy_response(response: &str) -> bool {
    let status_ok = response
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("HTTP/1.") && line.split_whitespace().nth(1) == Some("200"));
    status_ok && response.contains("\"status\":\"ok\"")
}

/// Resolves on Ctrl-C or, on Unix, SIGTERM — what `docker stop` and
/// `systemctl stop` send.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
        _ = restart_signal().notified() => {
            info!("Restarting to load a restored backup");
            return;
        }
    }
    info!("Shutting down");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_arguments_runs_with_defaults() {
        assert_eq!(parse_args(args(&[])).unwrap(), Invocation::Run(Cli::default()));
    }

    #[test]
    fn flags_take_values_separately_or_inline() {
        let expected = Invocation::Run(Cli {
            config: Some(PathBuf::from("/etc/voxctrl/server.toml")),
            bind: Some("127.0.0.1:9000".into()),
            print_config: true,
            healthcheck: false,
            pairing_code: false,
            voice_isolation: None,
        });
        assert_eq!(
            parse_args(args(&["--config", "/etc/voxctrl/server.toml", "-b", "127.0.0.1:9000", "--print-config"]))
                .unwrap(),
            expected
        );
        assert_eq!(
            parse_args(args(&["--config=/etc/voxctrl/server.toml", "--bind=127.0.0.1:9000", "--print-config"]))
                .unwrap(),
            expected
        );
    }

    #[test]
    fn help_and_version_win_over_other_flags() {
        assert_eq!(parse_args(args(&["--bind", "x", "--help"])).unwrap(), Invocation::Help);
        assert_eq!(parse_args(args(&["-V"])).unwrap(), Invocation::Version);
    }

    #[test]
    fn voice_isolation_can_be_switched_from_the_command_line() {
        let parsed = |a: &[&str]| match parse_args(args(a)).unwrap() {
            Invocation::Run(cli) => cli.voice_isolation,
            other => panic!("{other:?}"),
        };
        assert_eq!(parsed(&["--voice-isolation", "on"]), Some(true));
        assert_eq!(parsed(&["--voice-isolation=OFF"]), Some(false));
        assert_eq!(parsed(&[]), None);
        assert!(parse_args(args(&["--voice-isolation", "maybe"])).unwrap_err().to_string().contains("on or off"));
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse_args(args(&["--port", "1"])).unwrap_err().to_string().contains("--port"));
        assert!(parse_args(args(&["--config"])).unwrap_err().to_string().contains("needs a value"));
    }

    #[test]
    fn the_pairing_code_carries_what_a_client_needs() {
        let mut config =
            ServerConfig { api_key: "vx_key".into(), public_host: "speechbox.lan".into(), ..Default::default() };
        config.bind = "0.0.0.0:9000".into();
        let encrypted = pairing_code(&config, Some("ab".repeat(32)));
        assert_eq!(encrypted.endpoint("").unwrap(), "https://speechbox.lan:9000/v1");
        assert_eq!(encrypted.api_key.as_deref(), Some("vx_key"));
        assert_eq!(voxctrl_pairing::PairingCode::decode(&encrypted.encode()).unwrap(), encrypted);

        // Without encryption the code is still a shortcut for address and key.
        assert_eq!(pairing_code(&config, None).endpoint("").unwrap(), "http://speechbox.lan:9000/v1");

        // Bound to one address: that address is the one clients use.
        config.public_host.clear();
        config.bind = "192.168.1.50:8787".into();
        assert_eq!(pairing_code(&config, None).host.as_deref(), Some("192.168.1.50"));

        // No key required, none handed out.
        config.require_api_key = false;
        assert_eq!(pairing_code(&config, None).api_key, None);
    }

    #[test]
    fn new_keys_are_handed_out_with_the_address_clients_use() {
        let mut config =
            ServerConfig { api_key: "vx_key".into(), public_host: "speechbox.lan".into(), ..Default::default() };
        let fp = "ab".repeat(32);
        // Reached directly: the server's own address and certificate.
        let direct = connect_info(&config, Some(fp.clone()));
        assert_eq!(direct.url.as_deref(), Some("https://speechbox.lan:8787/v1"));
        assert_eq!(direct.fingerprint.as_deref(), Some(fp.as_str()));
        assert_eq!(direct.pairing.as_ref().unwrap().api_key, None, "the owner's key is never handed out");

        // Behind a proxy that does HTTPS: its address, and no pin.
        for url in ["https://vox.tail1234.ts.net", "https://vox.tail1234.ts.net/", "https://vox.tail1234.ts.net/v1"] {
            config.public_url = url.into();
            let proxied = connect_info(&config, Some(fp.clone()));
            assert_eq!(proxied.url.as_deref(), Some("https://vox.tail1234.ts.net/v1"));
            assert_eq!(proxied.fingerprint, None);
        }

        // In a container with neither set, there is no address to give.
        config.public_url.clear();
        config.public_host.clear();
        config.bind = "0.0.0.0:8787".into();
        if tls::guess_public_host().is_none() {
            assert_eq!(connect_info(&config, None).url, None);
        }
    }

    #[test]
    fn help_shows_the_command_as_it_was_started() {
        // Not started through `main_with`: the server's own name.
        assert!(help().contains("    voxctrl-server [OPTIONS]"));
        assert_eq!(program(), "voxctrl-server");
        let from_app = HELP.replacen("    voxctrl-server [OPTIONS]", "    VoxCtrl.AppImage --server [OPTIONS]", 1);
        assert!(from_app.contains("USAGE:\n    VoxCtrl.AppImage --server [OPTIONS]"));
    }

    #[test]
    fn a_bad_option_is_exit_code_2_and_help_is_0() {
        assert_eq!(main_with("voxctrl-server", ["--no-such-option".to_string()]), 2);
        assert_eq!(main_with("voxctrl-server", ["--help".to_string()]), 0);
    }

    #[test]
    fn the_pairing_code_flag_is_understood() {
        let Invocation::Run(cli) = parse_args(["--pairing-code".to_string()]).unwrap() else {
            panic!("expected a run")
        };
        assert!(cli.pairing_code);
    }

    #[test]
    fn healthcheck_targets_loopback_for_a_wildcard_bind() {
        assert_eq!(health_target("0.0.0.0:8787").unwrap().to_string(), "127.0.0.1:8787");
        assert_eq!(health_target("[::]:8787").unwrap().to_string(), "[::1]:8787");
        assert_eq!(health_target("192.168.1.20:9000").unwrap().to_string(), "192.168.1.20:9000");
        assert!(health_target("nonsense").is_err());
    }

    #[test]
    fn healthy_means_a_200_with_status_ok() {
        assert!(is_healthy_response("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{\"model\":\"x\",\"status\":\"ok\",\"version\":\"0.9.0\"}"));
        assert!(!is_healthy_response("HTTP/1.1 503 Service Unavailable\r\n\r\n{\"status\":\"ok\"}"));
        assert!(!is_healthy_response("HTTP/1.1 200 OK\r\n\r\n<html>some other service</html>"));
        assert!(!is_healthy_response(""));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn healthcheck_passes_against_a_running_server_and_fails_without_one() {
        let (engine, _) = engine::test_support::fake_engine("x", false);
        let state = Arc::new(http::AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: Some("vx_key".into()),
            max_upload_bytes: 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, http::router(state)).await });

        let bind = addr.to_string();
        let up = tokio::task::spawn_blocking(move || healthcheck(&bind, None)).await.unwrap();
        assert!(up.is_ok(), "{up:?}");

        server.abort();
        let _ = server.await;
        let bind = addr.to_string();
        let down = tokio::task::spawn_blocking(move || healthcheck(&bind, None)).await.unwrap();
        assert!(down.is_err());
    }

    #[test]
    fn help_names_every_environment_variable_the_config_reads() {
        for name in [
            "VOXCTRL_SERVER_CONFIG",
            "VOXCTRL_SERVER_BIND",
            "VOXCTRL_SERVER_API_KEY",
            "VOXCTRL_SERVER_REQUIRE_API_KEY",
            "VOXCTRL_SERVER_BACKEND",
            "VOXCTRL_SERVER_MODEL",
            "VOXCTRL_SERVER_DEVICE",
            "VOXCTRL_SERVER_LANGUAGE",
            "VOXCTRL_SERVER_MAX_UPLOAD_MB",
            "VOXCTRL_SERVER_CLEANUP",
            "VOXCTRL_SERVER_CLEANUP_GPU",
            "VOXCTRL_SERVER_TTS",
            "VOXCTRL_SERVER_TTS_ENGINE",
            "VOXCTRL_SERVER_TTS_ENGINES",
            "VOXCTRL_SERVER_TTS_VOICE",
        ] {
            assert!(HELP.contains(name), "--help does not mention {name}");
        }
    }
}
