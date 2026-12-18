//! Command-line interface (port of cmd/liftgate).

mod chatgpt;
mod plugin;
mod provider;

use crate::antigravity::{self, HostEnv};
use crate::config::{self, Store};
use crate::{server, telemetry};
use anyhow::{Context, Result, anyhow, bail};
use clap::{ArgAction, Args, Parser, Subcommand};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "liftgate", version, about = "Local Liftgate / BYOK gateway & Studio for Google Antigravity", disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

/// `--config <path>` shared by most commands.
#[derive(Args, Clone, Default)]
pub(crate) struct ConfigArg {
    /// Path to the config.json vault
    #[arg(long = "config", value_name = "PATH")]
    pub path: Option<PathBuf>,
}

impl ConfigArg {
    pub fn open(&self) -> Result<Arc<Store>> {
        Store::new(self.path.clone())
    }
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant, reason = "parsed once per process")]
enum Command {
    /// Start the loopback gateway (UI: Liftgate Studio plugin)
    Serve {
        #[command(flatten)]
        config: ConfigArg,
        /// Override the listen port on 127.0.0.1
        #[arg(long)]
        port: Option<u16>,
    },
    /// Stop the running gateway (Antigravity then uses its own backend until
    /// the next `liftgate serve`)
    Stop {
        #[command(flatten)]
        config: ConfigArg,
    },
    /// Add or update a provider and its models
    AddProvider(provider::AddProviderArgs),
    /// Detect local Ollama / LM Studio / vLLM / llama.cpp runtimes
    DetectLocal(provider::DetectLocalArgs),
    /// Verify tool-calling compatibility for a provider model
    TestTools(provider::TestToolsArgs),
    /// Manage ChatGPT accounts, the account pool and subscription models
    Chatgpt(chatgpt::ChatgptArgs),
    /// Launch an isolated agy CLI session routed through liftgate
    Agy {
        /// Arguments passed to agy unchanged
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Sync models into Antigravity settings (or remove them)
    SyncAntigravity {
        #[command(flatten)]
        config: ConfigArg,
        /// Remove liftgate entries from settings.json
        #[arg(long)]
        remove: bool,
        /// With --remove: only restore Antigravity IDE's own routing; the
        /// Desktop App and the gateway keep working
        #[arg(long, requires = "remove")]
        ide_only: bool,
        /// Unlock Orchestrator/Executor mode (persists; =false disables)
        #[arg(long, num_args = 0..=1, default_missing_value = "true", value_name = "BOOL")]
        unlock_orchestrator: Option<bool>,
    },
    /// Show live gateway status and metrics (JSON)
    Status {
        #[command(flatten)]
        config: ConfigArg,
    },
    /// Verify vault security, Antigravity sync and live upstreams
    Doctor {
        #[command(flatten)]
        config: ConfigArg,
        /// Emit machine-readable JSON diagnostics
        #[arg(long)]
        json: bool,
    },
    /// Install the background service and sync Antigravity
    Install {
        /// Also sync Antigravity settings (--sync=false to skip)
        #[arg(long, default_value_t = true, action = ArgAction::Set, num_args = 0..=1, default_missing_value = "true", value_name = "BOOL")]
        sync: bool,
        /// Unlock Orchestrator/Executor mode (persists; =false disables)
        #[arg(long, num_args = 0..=1, default_missing_value = "true", value_name = "BOOL")]
        unlock_orchestrator: Option<bool>,
    },
    /// Install the Liftgate Studio plugin (sidecar UI, MCP, rules, skill)
    InstallPlugin {
        /// Plugin directory (default: ./plugin if present, else the embedded copy)
        #[arg(long)]
        source: Option<PathBuf>,
    },
    /// Remove the Liftgate Studio plugin from Antigravity (the gateway and
    /// routing stay). While Antigravity runs on Windows, removal finishes
    /// once it closes, if the gateway is running.
    UninstallPlugin,
    /// Remove the service (--purge also deletes vault, metrics and plugin)
    Uninstall {
        /// Keep customModelsConfig in Antigravity settings.json
        #[arg(long)]
        keep_settings: bool,
        /// Delete the config vault, telemetry data and installed plugin
        #[arg(long)]
        purge: bool,
    },
    /// Run the stdio MCP telemetry server for Antigravity
    Mcp {
        #[command(flatten)]
        config: ConfigArg,
    },
    /// Antigravity hook entry points (session-start, pre-tool-use)
    Hook {
        #[arg(allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

pub fn run() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return code;
        }
    };
    let Some(command) = cli.command else {
        use clap::CommandFactory;
        let _ = Cli::command().print_help();
        return 0;
    };
    // One-time move of a pre-rename MoonAGY config directory. Reported on
    // stderr so `--json` output and the MCP stdio stream stay clean.
    match config::migrate_legacy_config_dir() {
        Ok(Some(dir)) => eprintln!("✓ Moved MoonAGY settings to {}", dir.display()),
        Ok(None) => {}
        Err(e) => eprintln!("! Could not move MoonAGY settings to the Liftgate folder: {e:#}"),
    }
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Error: start async runtime: {e}");
            return 1;
        }
    };
    match rt.block_on(dispatch(command)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e:#}");
            1
        }
    }
}

async fn dispatch(command: Command) -> Result<i32> {
    match command {
        Command::Serve { config, port } => return cmd_serve(config, port).await,
        Command::Stop { config } => return cmd_stop(config).await,
        Command::AddProvider(a) => provider::cmd_add_provider(a)?,
        Command::DetectLocal(a) => provider::cmd_detect_local(a).await?,
        Command::TestTools(a) => provider::cmd_test_tools(a).await?,
        Command::Chatgpt(a) => chatgpt::cmd_chatgpt(a).await?,
        Command::Agy { args } => return cmd_agy(args).await,
        Command::SyncAntigravity { config, remove, ide_only, unlock_orchestrator } => cmd_sync(config, remove, ide_only, unlock_orchestrator).await?,
        Command::Status { config } => cmd_status(config).await?,
        Command::Doctor { config, json } => cmd_doctor(config, json).await?,
        Command::Install { sync, unlock_orchestrator } => cmd_install(sync, unlock_orchestrator)?,
        Command::InstallPlugin { source } => plugin::cmd_install_plugin(source)?,
        Command::UninstallPlugin => plugin::cmd_uninstall_plugin()?,
        Command::Uninstall { keep_settings, purge } => {
            // Read before --purge deletes the vault.
            let base = Store::new(None).map(|s| antigravity::endpoint_base(&s.get())).ok();
            cmd_uninstall(keep_settings, purge)?;
            if let Some(base) = base {
                stop_gateway_quietly(&base).await;
            }
        }
        Command::Mcp { config } => antigravity::mcp::run_mcp_server(&antigravity::endpoint_base(&config.open()?.get())).await?,
        Command::Hook { args } => cmd_hook(&args),
    }
    Ok(0)
}

/// Loopback client for talking to a running gateway.
pub(crate) fn gateway_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder().timeout(timeout).no_proxy().redirect(reqwest::redirect::Policy::none()).build().expect("http client")
}

pub(crate) fn print_json(v: &impl serde::Serialize) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".into()));
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = term => {}
    }
}

async fn cmd_serve(config: ConfigArg, port: Option<u16>) -> Result<i32> {
    let store = config.open()?;
    if let Some(p) = port.filter(|p| *p > 0) {
        store
            .update(|c| {
                c.server.port = p as i64;
                Ok(())
            })
            .with_context(|| format!("apply --port {p}"))?;
    }
    let tel = telemetry::Store::new(Some(config::default_data_dir()?));
    let env = HostEnv::detect()?;
    let state = server::AppState::new(store.clone(), tel.clone(), env.clone());
    let addr = state.listen_addr();
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && gateway_online(&format!("http://{addr}")).await => {
            // The startup launcher reads this code: another Liftgate already serves.
            eprintln!("liftgate is already running at http://{addr}");
            return Ok(EXIT_ALREADY_RUNNING);
        }
        Err(e) => bail!("listen on {addr}: {e}"),
    };
    // While the gateway runs, the User environment routes Antigravity to it.
    let routed = match antigravity::resume_desktop_routing(&store.get(), &env) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("! Could not route Antigravity through Liftgate: {e:#}");
            false
        }
    };
    println!("liftgate v{VERSION} listening on http://{addr}");
    println!("  Liftgate Studio : Open the Liftgate Studio panel in Antigravity");
    println!("  Gemini Proxy   : http://{addr}/v1beta/models");
    println!("  Config Vault   : {}", store.path().display());
    let res = server::serve_on(listener, state, shutdown_signal()).await;
    tel.flush();
    if routed && let Err(e) = antigravity::suspend_desktop_routing(&env) {
        eprintln!("! Could not restore Antigravity's own routing: {e:#}");
    }
    res.map(|()| 0)
}

/// `liftgate serve` exit code when another gateway already holds the port.
const EXIT_ALREADY_RUNNING: i32 = 3;

async fn gateway_online(base: &str) -> bool {
    gateway_client(Duration::from_secs(2)).get(format!("{base}/healthz")).send().await.is_ok_and(|r| r.status().is_success())
}

/// Best effort: asks a running gateway to stop (after `uninstall` removed the
/// launcher that would otherwise restart it).
async fn stop_gateway_quietly(base: &str) {
    if !gateway_online(base).await {
        return;
    }
    let sent = gateway_client(Duration::from_secs(5)).post(format!("{base}/api/v1/shutdown")).header("content-type", "application/json").body("{}").send().await;
    if sent.is_ok_and(|r| r.status().is_success()) {
        println!("✓ Stopped the running gateway");
    }
}

async fn cmd_stop(config: ConfigArg) -> Result<i32> {
    let base = antigravity::endpoint_base(&config.open()?.get());
    if !gateway_online(&base).await {
        println!("liftgate is not running at {base}.");
        return Ok(0);
    }
    let r = gateway_client(Duration::from_secs(5)).post(format!("{base}/api/v1/shutdown")).header("content-type", "application/json").body("{}").send().await.context("ask the gateway to stop")?;
    if !r.status().is_success() {
        bail!("the gateway refused to stop: HTTP {} (builds before 2.0.2 have no stop endpoint)", r.status());
    }
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if !gateway_online(&base).await {
            println!("✓ Stopped liftgate at {base}.");
            return Ok(0);
        }
    }
    bail!("the gateway at {base} did not stop within 10s")
}

async fn cmd_sync(config: ConfigArg, remove: bool, ide_only: bool, unlock: Option<bool>) -> Result<()> {
    let store = config.open()?;
    if remove {
        if unlock.is_some() {
            eprintln!("! Ignoring --unlock-orchestrator because --remove was specified; the setting is unchanged.");
        }
        if ide_only {
            let st = antigravity::remove_ide_sync(&store.get())?;
            match st.settings_path.is_empty() {
                true => println!("Antigravity IDE not found; nothing to remove."),
                false => println!("Restored Antigravity IDE's default routing in {} (the Desktop App is unchanged).", st.settings_path),
            }
            return Ok(());
        }
        let st = antigravity::remove_sync(&store.get())?;
        println!("Removed liftgate models from {} (Google OAuth untouched).", st.settings_path);
        return Ok(());
    }
    if let Some(enabled) = unlock {
        save_unlock_orchestrator(&store, enabled).await?;
    }
    let st = antigravity::apply_sync(&store.get())?;
    println!("Synced {} models into {} (backup saved, Google OAuth untouched):", st.synced_keys.len(), st.settings_path);
    for k in &st.synced_keys {
        println!("  - {k}");
    }
    Ok(())
}

fn persist_unlock(store: &Store, enabled: bool) -> Result<()> {
    store
        .update(|c| {
            c.antigravity.unlock_orchestrator = enabled;
            Ok(())
        })
        .context("persist unlock-orchestrator setting")?;
    Ok(())
}

async fn save_unlock_orchestrator(store: &Store, enabled: bool) -> Result<()> {
    persist_unlock(store, enabled)?;
    if let Err(e) = push_unlock_to_running_gateway(&store.get(), enabled).await {
        eprintln!("! Unlock setting saved locally, but the running gateway could not be updated: {e:#}. It will take effect after the gateway restarts.");
        return Ok(());
    }
    let state = if enabled { "enabled" } else { "disabled" };
    println!("✓ Orchestrator unlock {state} (saved and applied to the running gateway; restart Antigravity to apply).");
    Ok(())
}

/// Applies the unlock flag to a running gateway (a separate process sharing
/// the vault) by round-tripping its own config with only the flag flipped;
/// masked secrets are preserved by the gateway's update_from_api.
async fn push_unlock_to_running_gateway(cfg: &config::Config, unlock: bool) -> Result<()> {
    let base = antigravity::endpoint_base(cfg);
    let client = gateway_client(Duration::from_secs(3));
    let resp = client.get(format!("{base}/api/v1/config")).send().await.context("read running gateway config")?;
    if !resp.status().is_success() {
        return Err(gateway_config_http_error("GET", resp).await);
    }
    let mut wrap: Value = resp.json().await.context("decode running gateway config")?;
    let complete = wrap["config"]["schemaVersion"].as_i64().unwrap_or(0) != 0
        && !wrap["config"]["server"]["host"].as_str().unwrap_or("").is_empty()
        && wrap["config"]["server"]["port"].as_i64().unwrap_or(0) != 0;
    if !complete {
        bail!("GET /api/v1/config returned an incomplete config object");
    }
    let mut next = wrap["config"].take();
    next["antigravity"]["unlockOrchestrator"] = json!(unlock);
    let r2 = client.post(format!("{base}/api/v1/config")).json(&next).send().await.context("update running gateway config")?;
    if !r2.status().is_success() {
        return Err(gateway_config_http_error("POST", r2).await);
    }
    Ok(())
}

async fn gateway_config_http_error(method: &str, resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status().as_u16();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    let detail: String = body["error"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(256).collect();
    if detail.is_empty() { anyhow!("{method} /api/v1/config returned HTTP {status}") } else { anyhow!("{method} /api/v1/config returned HTTP {status}: {detail}") }
}

async fn cmd_status(config: ConfigArg) -> Result<()> {
    let base = antigravity::endpoint_base(&config.open()?.get());
    let resp = gateway_client(Duration::from_secs(3)).get(format!("{base}/api/v1/overview")).send().await.with_context(|| format!("gateway offline at {base} (start with `liftgate serve`)"))?;
    let ov: Value = resp.json().await?;
    print_json(&json!({
        "endpoint": ov["endpoint"],
        "ui": "Liftgate Studio plugin",
        "uptimeSec": ov["uptimeSec"],
        "inFlight": ov["inFlight"],
        "health": ov["health"],
        "antigravity": ov["antigravity"],
    }));
    Ok(())
}

async fn cmd_doctor(config: ConfigArg, json_out: bool) -> Result<()> {
    let store = config.open()?;
    let mut cfg = store.get();
    let base = antigravity::endpoint_base(&cfg);
    let val_err = config::validate_config(&mut cfg).err();
    let st = antigravity::get_sync_status(&cfg, &HostEnv::detect()?);
    let siwc = crate::auth::SiwcManager::new(crate::auth::default_chatgpt_accounts_path(store.path().parent().unwrap_or(std::path::Path::new("."))));
    let accounts = siwc.list().unwrap_or_default();

    let online = gateway_client(Duration::from_secs(3)).get(format!("{base}/healthz")).send().await.is_ok();
    let mut probes: Vec<Value> = vec![];
    if online {
        let client = gateway_client(Duration::from_secs(25));
        for p in cfg.providers.iter().filter(|p| p.enabled && !p.models.is_empty()) {
            let (pid, mid) = (p.id.clone(), p.models[0].id.clone());
            let res = client.post(format!("{base}/api/v1/providers/test")).json(&json!({"providerId": pid, "modelId": mid})).send().await;
            probes.push(match res {
                Ok(r) => r.json().await.unwrap_or_else(|e| json!({"providerId": pid, "modelId": mid, "ok": false, "error": e.to_string()})),
                Err(e) => json!({"providerId": pid, "modelId": mid, "ok": false, "error": e.to_string()}),
            });
        }
    }

    if json_out {
        let mut out = json!({
            "version": VERSION,
            "configPath": store.path(),
            "configExists": store.exists(),
            "providers": cfg.providers.len(),
            "validationOk": val_err.is_none(),
            "antigravity": st,
            "chatgptAccounts": accounts,
            "gatewayOnline": online,
            "endpoint": base,
            "probes": probes,
        });
        if let Some(e) = &val_err {
            out["validationError"] = json!(format!("{e:#}"));
        }
        print_json(&out);
        return Ok(());
    }

    println!("liftgate Doctor Diagnostics");
    println!("===========================");
    println!("[Config Vault]     {} (exists={}, providers={})", store.path().display(), store.exists(), cfg.providers.len());
    match &val_err {
        Some(e) => println!("  ✗ Validation error: {e:#}"),
        None => println!("  ✓ Security & SSRF validation passed"),
    }
    println!("[ChatGPT OAuth]    {} account(s) saved", accounts.len());
    println!("[Antigravity App]  {} (inSync={}, synced={}, pending={})", st.settings_path, st.in_sync, st.synced_keys.len(), st.pending_keys.len());
    let dh = &st.desktop_hook;
    if cfg!(windows) {
        let line = match dh.routing.as_str() {
            "gateway" => format!("✓ User environment points Antigravity at {}", antigravity::endpoint_base(&cfg)),
            "custom" => "! CLOUD_CODE_URL is your own value; Antigravity is not routed through Liftgate".to_string(),
            "stale" => "! Routing variables point at another port (run `liftgate sync-antigravity`)".to_string(),
            "missing" => "- Not set (run `liftgate sync-antigravity`)".to_string(),
            other => format!("? {other}"),
        };
        println!("[Desktop Routing]  {line}");
    } else {
        println!("[Desktop Hook]     {} (installed={})", dh.rc_file, dh.installed);
    }
    if !dh.warning.is_empty() {
        println!("  ! {}", dh.warning);
    }
    let ide = serde_json::to_value(&st.ide).unwrap_or(Value::Null);
    if ide["installed"].as_bool().unwrap_or(false) {
        println!("[Antigravity IDE]  {} (inSync={})", ide["settingsPath"].as_str().unwrap_or(""), ide["inSync"].as_bool().unwrap_or(false));
        if let Some(note) = ide["note"].as_str().filter(|n| !n.is_empty()) {
            println!("  ! {note}");
        }
    } else {
        println!("[Antigravity IDE]  - Not detected (App 2.0 / CLI integration only)");
    }
    if online {
        println!("[Gateway]          ✓ Running at {base} (UI: Liftgate Studio plugin)");
        for r in &probes {
            let s = |k: &str| r[k].as_str().map(String::from).unwrap_or_else(|| r[k].to_string());
            if r["ok"].as_bool().unwrap_or(false) {
                println!("  ✓ Probe {}/{} OK ({}ms)", s("providerId"), s("modelId"), r["latencyMs"]);
            } else {
                println!("  ✗ Probe {}/{} FAILED: {}", s("providerId"), s("modelId"), s("error"));
            }
        }
    } else {
        println!("[Gateway]          - Offline at {base} (start with `liftgate serve` or `liftgate install`)");
    }
    Ok(())
}

fn cmd_install(sync: bool, unlock: Option<bool>) -> Result<()> {
    let store = Store::new(None);
    if unlock.is_some()
        && let Err(e) = &store
    {
        bail!("load config vault for --unlock-orchestrator: {e:#}");
    }
    if let Ok(store) = &store {
        if !store.exists() {
            match store.save(store.get()) {
                Ok(()) => println!("✓ Initialized 0600 config vault: {}", store.path().display()),
                Err(e) if unlock.is_some() => bail!("initialize config vault for --unlock-orchestrator: {e:#}"),
                Err(_) => {}
            }
        }
        if let Some(enabled) = unlock {
            persist_unlock(store, enabled)?;
            println!("✓ Orchestrator unlock {} saved locally before service installation.", if enabled { "enabled" } else { "disabled" });
        }
    }
    if let Some(msg) = antigravity::service::remove_legacy_service() {
        println!("✓ {msg}");
    }
    println!("✓ {}", antigravity::service::install_service(None)?);
    if sync && let Ok(store) = &store {
        match antigravity::apply_sync(&store.get()) {
            Ok(st) => println!("✓ Antigravity integration active ({} models synced, {})", st.synced_keys.len(), st.settings_path),
            Err(e) => eprintln!("! Antigravity sync note: {e:#}"),
        }
    }
    Ok(())
}

fn cmd_uninstall(keep_settings: bool, purge: bool) -> Result<()> {
    println!("✓ {}", antigravity::service::uninstall_service()?);
    if !keep_settings
        && let Ok(store) = Store::new(None)
        && let Ok(st) = antigravity::remove_sync(&store.get())
    {
        println!("✓ Cleaned liftgate entries from {}", st.settings_path);
    }
    if purge {
        if let Ok(dir) = config::default_config_dir() {
            if dir.file_name().is_some_and(|n| n == "liftgate") {
                let _ = std::fs::remove_dir_all(&dir);
                println!("✓ Purged config & telemetry vault: {}", dir.display());
            } else {
                eprintln!("! Skipped unsafe --purge on non-liftgate dir {:?}; remove files manually", dir.display().to_string());
            }
        }
        if let Some(home) = crate::fsutil::home_dir() {
            plugin::report_removal(&antigravity::plugin::request_removal(&home)?);
        }
    }
    Ok(())
}

/// Launches `agy` with gateway variables set for that child process only;
/// nothing is written to the user's global environment.
async fn cmd_agy(args: Vec<String>) -> Result<i32> {
    let cfg = Store::new(None)?.get();
    let base = antigravity::endpoint_base(&cfg);
    if gateway_client(Duration::from_secs(2)).get(format!("{base}/healthz")).send().await.is_err() {
        bail!("liftgate gateway is not running at {base} — start it with `liftgate serve` or `liftgate install`");
    }
    let mut final_args = args;
    if !final_args.iter().any(|a| a == "--model" || a.starts_with("--model=")) {
        let def = cfg.routing.default_model.rsplit_once('/').map(|(_, m)| m.to_string()).unwrap_or_else(|| cfg.routing.default_model.clone());
        if !def.is_empty() {
            final_args.splice(0..0, ["--model".to_string(), def]);
        }
    }
    let status = tokio::process::Command::new("agy")
        .args(&final_args)
        .env("GEMINI_API_KEY", "liftgate-local")
        .env("GOOGLE_GEMINI_BASE_URL", &base)
        .env("GEMINI_API_BASE_URL", &base)
        .env("LIFTGATE_ACTIVE", "1")
        .status()
        .await
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { anyhow!("`agy` CLI not found in PATH") } else { anyhow!("launch agy: {e}") })?;
    Ok(status.code().unwrap_or(1))
}

fn cmd_hook(args: &[String]) {
    match args.first().map(String::as_str) {
        Some("session-start") => antigravity::mcp::run_session_start_hook(),
        Some("pre-tool-use") => antigravity::mcp::run_pre_tool_use_hook(),
        _ => println!("{{}}"),
    }
}

#[cfg(test)]
mod tests;
