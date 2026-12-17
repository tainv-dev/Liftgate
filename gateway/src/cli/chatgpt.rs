//! `liftgate chatgpt ...`: accounts, pool, subscription models and quota.

use super::provider::{dedupe_provider_aliases, sync_if};
use super::{ConfigArg, print_json};
use crate::auth::{self, AccountSummary, SiwcManager};
use crate::config::{ModelConfig, ProviderConfig, ThinkingConfig};
use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::PathBuf;

#[derive(Args)]
pub(crate) struct ChatgptArgs {
    #[command(subcommand)]
    sub: Sub,
}

#[derive(Args, Clone, Default)]
struct Common {
    #[command(flatten)]
    config: ConfigArg,
    /// ChatGPT account ID
    #[arg(long)]
    account: Option<String>,
    /// Emit JSON output
    #[arg(long)]
    json: bool,
}

impl Common {
    fn account(&self) -> String {
        self.account.as_deref().unwrap_or("").trim().to_string()
    }
}

#[derive(Subcommand)]
enum Sub {
    /// Sign in with ChatGPT in the browser
    Login {
        #[command(flatten)]
        c: Common,
        /// OAuth mode: codex (Free/Plus/Pro) or siwc (subscription sharing)
        #[arg(long, default_value = "codex")]
        mode: String,
    },
    /// Import the Codex CLI login (~/.codex/auth.json)
    ImportCodex {
        #[command(flatten)]
        c: Common,
        /// Codex auth.json path (default: $CODEX_HOME/auth.json or ~/.codex/auth.json)
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// List accounts and pool settings
    #[command(alias = "list")]
    Status {
        #[command(flatten)]
        c: Common,
    },
    /// Fetch the models the account can use (--add saves them as a provider)
    Models {
        #[command(flatten)]
        c: Common,
        /// Add fetched models as the chatgpt-sub provider
        #[arg(long)]
        add: bool,
        /// Sync Antigravity after adding
        #[arg(long)]
        sync: bool,
    },
    /// Show live quota (5-hour / weekly windows)
    Usage {
        #[command(flatten)]
        c: Common,
        /// Bypass the 60-second cache
        #[arg(long)]
        force: bool,
    },
    /// Show or set the pool strategy
    Pool {
        #[command(flatten)]
        c: Common,
        /// fill-first or round-robin
        #[arg(long)]
        strategy: Option<String>,
        /// Round-robin sticky limit (1..50)
        #[arg(long)]
        sticky: Option<i64>,
    },
    /// Include an account in the pool
    Enable {
        #[command(flatten)]
        c: Common,
        id: Option<String>,
    },
    /// Exclude an account from the pool
    Disable {
        #[command(flatten)]
        c: Common,
        id: Option<String>,
    },
    /// Clear cooldowns (one account, or all when no ID is given)
    ResetCooldown {
        #[command(flatten)]
        c: Common,
        id: Option<String>,
    },
    /// Make an account the active one
    #[command(alias = "activate")]
    Use {
        #[command(flatten)]
        c: Common,
        id: Option<String>,
    },
    /// Remove an account (revokes its tokens)
    #[command(alias = "remove")]
    Logout {
        #[command(flatten)]
        c: Common,
        id: Option<String>,
    },
}

fn manager(c: &Common) -> Result<(std::sync::Arc<crate::config::Store>, SiwcManager)> {
    let store = c.config.open()?;
    let dir = store.path().parent().map(PathBuf::from).unwrap_or_default();
    Ok((store, SiwcManager::new(auth::default_chatgpt_accounts_path(&dir))))
}

fn id_arg(c: &Common, positional: Option<String>, required: bool) -> Result<String> {
    let id = if c.account().is_empty() { positional.unwrap_or_default().trim().to_string() } else { c.account() };
    if required && id.is_empty() {
        bail!("account ID required: --account <id> or positional argument");
    }
    Ok(id)
}

fn accounts_out(c: &Common, accounts: &[AccountSummary], msg: String) {
    if c.json { print_json(&json!({"accounts": accounts})) } else { println!("{msg}") }
}

/// Default Codex auth file: $CODEX_HOME/auth.json, else ~/.codex/auth.json.
fn default_codex_auth_path() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(h).join("auth.json"));
    }
    crate::fsutil::home_dir().map(|h| h.join(".codex").join("auth.json"))
}

pub(crate) async fn cmd_chatgpt(a: ChatgptArgs) -> Result<()> {
    match a.sub {
        Sub::Login { c, mode } => {
            let (_, mgr) = manager(&c)?;
            let json_out = c.json;
            let m = mode.clone();
            let on_url = move |u: &str| {
                if !json_out {
                    eprintln!("Open this URL to sign in with ChatGPT ({m} mode):\n{u}");
                }
            };
            let acc = mgr.start_sign_in(&c.account(), false, &mode, None, &on_url).await?;
            if c.json {
                print_json(&acc);
            } else {
                println!("✓ Signed in to ChatGPT: {} ({}, mode={}, plan={})", acc.email, acc.id, acc.auth_mode, plan(&acc.plan_type));
            }
        }
        Sub::ImportCodex { c, file } => {
            let (_, mgr) = manager(&c)?;
            let path = file.or_else(default_codex_auth_path);
            let acc = mgr.import_codex_auth_file(path.as_deref())?;
            if c.json {
                print_json(&acc);
            } else {
                println!("✓ Imported Codex CLI login: {} ({}, plan={})", acc.email, acc.id, plan(&acc.plan_type));
            }
        }
        Sub::Status { c } => {
            let (_, mgr) = manager(&c)?;
            let accounts = mgr.list()?;
            let pool = mgr.pool_config().unwrap_or_default();
            if c.json {
                print_json(&json!({"accounts": accounts, "pool": pool}));
                return Ok(());
            }
            if accounts.is_empty() {
                println!("No ChatGPT accounts signed in. Run `liftgate chatgpt login` (Codex OAuth) or `liftgate chatgpt import-codex`.");
                return Ok(());
            }
            println!("Pool: strategy={} stickyLimit={}", pool.strategy, pool.sticky_limit);
            let now = chrono::Utc::now().timestamp_millis();
            for a in &accounts {
                let mut line = format!("{} {} ({}) mode={} status={}", if a.active { "*" } else { " " }, a.id, a.email, a.auth_mode, a.status);
                if !a.plan_type.is_empty() {
                    line += &format!(" plan={}", a.plan_type);
                }
                if a.priority > 0 {
                    line += &format!(" priority={}", a.priority);
                }
                if a.disabled {
                    line += " DISABLED";
                }
                if a.cooldown_until > now {
                    line += &format!(" cooldown={}", auth::format_reset_duration(a.cooldown_until - now));
                }
                if a.request_count > 0 {
                    line += &format!(" req={}", a.request_count);
                }
                println!("{line}");
            }
        }
        Sub::Pool { c, strategy, sticky } => {
            let (_, mgr) = manager(&c)?;
            let mut pool = mgr.pool_config()?;
            if strategy.is_some() || sticky.is_some_and(|s| s != 0) {
                if let Some(s) = strategy {
                    if s != auth::POOL_STRATEGY_FILL_FIRST && s != auth::POOL_STRATEGY_ROUND_ROBIN {
                        bail!("--strategy must be {:?} or {:?}", auth::POOL_STRATEGY_FILL_FIRST, auth::POOL_STRATEGY_ROUND_ROBIN);
                    }
                    pool.strategy = s;
                }
                if let Some(n) = sticky.filter(|n| *n != 0) {
                    pool.sticky_limit = n;
                }
                pool = mgr.set_pool_config(pool)?;
                if !c.json {
                    println!("✓ Pool: strategy={} stickyLimit={}", pool.strategy, pool.sticky_limit);
                    return Ok(());
                }
            }
            if c.json {
                print_json(&pool);
            } else {
                println!("Pool: strategy={} stickyLimit={}", pool.strategy, pool.sticky_limit);
            }
        }
        Sub::Enable { c, id } => {
            let (_, mgr) = manager(&c)?;
            let id = id_arg(&c, id, true)?;
            let accounts = mgr.set_account_enabled(&id, true)?;
            accounts_out(&c, &accounts, format!("✓ Account {id} enabled"));
        }
        Sub::Disable { c, id } => {
            let (_, mgr) = manager(&c)?;
            let id = id_arg(&c, id, true)?;
            let accounts = mgr.set_account_enabled(&id, false)?;
            accounts_out(&c, &accounts, format!("✓ Account {id} disabled"));
        }
        Sub::ResetCooldown { c, id } => {
            let (_, mgr) = manager(&c)?;
            let id = id_arg(&c, id, false)?;
            let accounts = mgr.reset_cooldown(&id)?;
            let msg = if id.is_empty() { "✓ Cleared cooldowns for all ChatGPT accounts".to_string() } else { format!("✓ Cleared cooldown for account {id}") };
            accounts_out(&c, &accounts, msg);
        }
        Sub::Use { c, id } => {
            let (_, mgr) = manager(&c)?;
            let id = id_arg(&c, id, true)?;
            let accounts = mgr.activate(&id)?;
            accounts_out(&c, &accounts, format!("✓ Activated ChatGPT account {id}"));
        }
        Sub::Logout { c, id } => {
            let (_, mgr) = manager(&c)?;
            let id = id_arg(&c, id, true)?;
            let accounts = mgr.remove(&id).await?;
            accounts_out(&c, &accounts, format!("✓ Removed ChatGPT account {id}"));
        }
        Sub::Models { c, add, sync } => cmd_models(c, add, sync).await?,
        Sub::Usage { c, force } => {
            let (_, mgr) = manager(&c)?;
            let id = c.account();
            let usages = if id.is_empty() { mgr.fetch_all_chatgpt_usage(force).await? } else { vec![mgr.fetch_account_usage(&id, force).await?] };
            if c.json {
                print_json(&json!({"usage": usages}));
                return Ok(());
            }
            if usages.is_empty() {
                println!("No ChatGPT accounts signed in.");
            }
            for u in &usages {
                let mut line = format!("{} ({}) plan={} status={}", u.account_id, u.email, plan(&u.plan_type), u.status);
                if u.limit_reached {
                    line += " LIMIT REACHED";
                }
                println!("{line}");
                if !u.message.is_empty() {
                    println!("    {}", u.message);
                }
                for (name, q) in &u.quotas {
                    let reset = if q.reset_at.is_empty() { String::new() } else { format!(", resets {}", q.reset_at) };
                    println!("    {name}: {:.0}% used, {:.0}% left{reset}", q.used_pct, q.remaining_pct);
                }
            }
        }
    }
    Ok(())
}

fn plan(p: &str) -> &str {
    if p.is_empty() { "unknown" } else { p }
}

async fn cmd_models(c: Common, add: bool, sync: bool) -> Result<()> {
    let (store, mgr) = manager(&c)?;
    let pinned = c.account();
    let (infos, acc) = tokio::time::timeout(std::time::Duration::from_secs(30), mgr.fetch_models(&pinned)).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out fetching models")))?;
    let is_codex = acc.auth_mode == auth::AUTH_MODE_CODEX;
    let (base_url, default_ctx) = if is_codex { (auth::DEFAULT_CODEX_BASE_URL, 272_000) } else { (auth::DEFAULT_SIWC_RESOURCE_URL, 400_000) };
    if add && !infos.is_empty() {
        let mut cfg = store.get();
        let existing = cfg.providers.iter().find(|p| p.id == "chatgpt-sub").map(|p| p.models.clone()).unwrap_or_default();
        let mut models = merge_subscription_models(&existing, infos.iter().map(|m| subscription_model(m, default_ctx)).collect());
        dedupe_provider_aliases(&cfg, "chatgpt-sub", "chatgpt", &mut models);
        // Pool mode by default (all enabled accounts rotate); an explicit
        // --account pins the provider to that account.
        let prov = ProviderConfig {
            id: "chatgpt-sub".into(),
            name: "ChatGPT Subscription".into(),
            enabled: true,
            api: "openai-responses".into(),
            base_url: base_url.into(),
            auth_type: "chatgpt-oauth".into(),
            account_id: if pinned.is_empty() { String::new() } else { acc.id.clone() },
            source: "chatgpt".into(),
            models,
            ..Default::default()
        };
        match cfg.providers.iter_mut().find(|p| p.id == "chatgpt-sub") {
            Some(p) => *p = prov,
            None => cfg.providers.push(prov),
        }
        store.save(cfg)?;
        sync_if(sync, &store)?;
    }
    if c.json {
        print_json(&json!({"account": acc, "authMode": acc.auth_mode, "baseUrl": base_url, "models": infos}));
        return Ok(());
    }
    let ids: Vec<&str> = infos.iter().map(|m| m.id.as_str()).collect();
    println!("ChatGPT models ({}, mode={}): {}", acc.email, acc.auth_mode, ids.join(", "));
    if add {
        println!("✓ Saved {} model(s) as provider chatgpt-sub{}", infos.len(), if sync { " and synced Antigravity" } else { "" });
    }
    Ok(())
}

/// Maps backend model metadata to a provider model, filling sensible
/// defaults where the backend leaves fields out.
/// Keeps the user's settings (on/off, alias, roles, effort) for models that
/// are already configured and adds new ones in the backend's order. Models
/// the backend no longer lists (or that were added by hand) stay at the end,
/// as Liftgate Studio's "Fetch & add models" does.
pub(crate) fn merge_subscription_models(existing: &[ModelConfig], fetched: Vec<ModelConfig>) -> Vec<ModelConfig> {
    let mut out: Vec<ModelConfig> = fetched.into_iter().map(|m| existing.iter().find(|e| e.id == m.id).cloned().unwrap_or(m)).collect();
    for e in existing {
        if !out.iter().any(|m| m.id == e.id) {
            out.push(e.clone());
        }
    }
    out
}

pub(crate) fn subscription_model(m: &auth::ChatGPTModelInfo, default_ctx: i64) -> ModelConfig {
    let efforts = if m.reasoning_efforts.is_empty() { vec!["low".into(), "medium".into(), "high".into()] } else { m.reasoning_efforts.clone() };
    let default_level = if m.default_effort.is_empty() { "medium".to_string() } else { m.default_effort.clone() };
    ModelConfig {
        id: m.id.clone(),
        alias: m.id.to_lowercase(),
        name: m.name.clone(),
        enabled: true,
        inputs: if m.inputs.is_empty() { vec!["text".into(), "image".into()] } else { m.inputs.clone() },
        reasoning: m.reasoning,
        thinking: ThinkingConfig { mode: "anthropic-adaptive".into(), efforts, default_level, ..Default::default() },
        context_window: if m.context_window > 0 { m.context_window } else { default_ctx },
        max_tokens: 128_000,
        default_max_out: 16_384,
        supports_tools: true,
        ..Default::default()
    }
}
