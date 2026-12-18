//! Background loop for the optional ChatGPT wake-up (auth/wake.rs).

use super::Shared;
use crate::auth::{WAKE_CHECK_INTERVAL, WakeModel, WakeResult};
use crate::config::Config;
use std::time::Duration;

/// Rough size tier from the model name: smaller models use less of the
/// plan's quota. Unknown names rank last.
fn size_rank(id: &str) -> u8 {
    let id = id.to_lowercase();
    ["nano", "mini", "luna", "lite", "flash"].iter().position(|k| id.contains(k)).map_or(u8::MAX, |i| i as u8)
}

/// Picks the request model from the ChatGPT-subscription catalog: the
/// chosen `preferred` model when it is listed, otherwise the smallest by
/// name (enabled models first, then catalog order), with the lowest
/// reasoning effort it supports. Spark models are skipped: they have their
/// own limit and would not start the main 5-hour window.
pub(crate) fn wake_model(cfg: &Config, preferred: &str) -> WakeModel {
    let models: Vec<_> = cfg.providers.iter().filter(|p| p.enabled && p.auth_type == "chatgpt-oauth").flat_map(|p| p.models.iter()).filter(|m| !m.id.to_lowercase().contains("spark")).collect();
    let pick = models.iter().find(|m| !preferred.is_empty() && m.id == preferred).or_else(|| models.iter().enumerate().min_by_key(|(i, m)| (size_rank(&m.id), !m.enabled, *i)).map(|(_, m)| m));
    let Some(m) = pick else { return WakeModel::default() };
    let effort = if m.reasoning && !m.thinking.mode.eq_ignore_ascii_case("off") {
        ["none", "minimal", "low"].iter().find(|e| m.thinking.efforts.iter().any(|x| x.eq_ignore_ascii_case(e))).map(|e| e.to_string()).unwrap_or_default()
    } else {
        String::new()
    };
    WakeModel { id: m.id.clone(), effort }
}

pub(crate) async fn wake_now(s: &Shared) -> anyhow::Result<Vec<WakeResult>> {
    let preferred = s.siwc.pool_config().map(|c| c.wake_model).unwrap_or_default();
    let results = s.siwc.wake_idle_accounts(&wake_model(&s.store.get(), &preferred)).await?;
    for r in &results {
        if r.ok {
            eprintln!("[liftgate] wake-up: started the 5-hour window for account {}", r.account_id);
        } else {
            eprintln!("[liftgate] wake-up: account {} failed: {}", r.account_id, r.message);
        }
    }
    Ok(results)
}

/// Runs while the gateway serves; each check is a no-op when wake-up is off.
pub(crate) fn spawn_wake_loop(s: Shared) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            if s.siwc.pool_config().is_ok_and(|c| c.wake_up)
                && let Err(e) = wake_now(&s).await
            {
                eprintln!("[liftgate] wake-up check failed: {e}");
            }
            tokio::time::sleep(WAKE_CHECK_INTERVAL).await;
        }
    })
}
