//! Desktop App 2.0 integration.
//!
//! - macOS / Linux: env.sh, sourced from shell RCs. Variables are injected
//!   only while Antigravity resolves its environment and the gateway is
//!   healthy, and scrubbed again in child terminals.
//! - Windows: the routing variables go into the User environment, so
//!   Antigravity started any way (taskbar, desktop, Start Menu) goes through
//!   Liftgate, as MoonAGY did. A value the user set themselves (anything but a
//!   loopback URL or Liftgate's placeholder key) is never overwritten or
//!   removed. `launch-antigravity.cmd` is still written for manual use.

use super::{HostEnv, UserEnv, write_backup_once};
use crate::config::{self, Config};
use crate::fsutil;
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) const MARKER_BEGIN: &str = "# >>> liftgate (Antigravity Desktop App integration) >>>";
pub(crate) const MARKER_END: &str = "# <<< liftgate <<<";
/// Hook written by builds from before the rename to Liftgate.
const LEGACY_MARKER_BEGIN: &str = "# >>> moonagy (Antigravity Desktop App integration) >>>";
const LEGACY_MARKER_END: &str = "# <<< moonagy <<<";
const FISH_HOOK: &str = "liftgate.fish";
const LEGACY_FISH_HOOK: &str = "moonagy.fish";

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopHookStatus {
    pub installed: bool,
    pub env_file: String,
    pub rc_file: String,
    /// Windows: where the User-environment routing points — "gateway",
    /// "missing", "stale" (another loopback port) or "custom" (the user's own).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub routing: String,
    /// A problem that did not stop the sync (e.g. the registry was not writable).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub warning: String,
}

pub(crate) fn env_script_path(env: &HostEnv) -> PathBuf {
    env.config_dir.join(if env.windows { "launch-antigravity.cmd" } else { "env.sh" })
}

pub(crate) fn detect_shell_rc_files(env: &HostEnv) -> Vec<PathBuf> {
    let home = &env.home;
    let shell = Path::new(&env.shell).file_name().and_then(|s| s.to_str()).unwrap_or("");
    match shell {
        "zsh" => {
            let z = env.zdotdir.clone().unwrap_or_else(|| home.clone());
            vec![z.join(".zlogin"), z.join(".zshrc")]
        }
        "fish" => vec![fish_dir(home).join(FISH_HOOK)],
        _ => {
            // Login RC (read when Antigravity resolves its environment) plus
            // the interactive RC (scrubs injected vars in child terminals).
            let login = [".bash_profile", ".bash_login", ".profile"].iter().map(|n| home.join(n)).find(|p| p.exists()).unwrap_or_else(|| home.join(".profile"));
            let mut out = vec![login];
            let bashrc = home.join(".bashrc");
            if bashrc.exists() {
                out.push(bashrc);
            }
            out
        }
    }
}

fn fish_dir(home: &Path) -> PathBuf {
    home.join(".config").join("fish").join("conf.d")
}

fn dedup(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for p in paths {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

pub(crate) fn apply_paths(env: &HostEnv) -> Vec<PathBuf> {
    let mut v = vec![env_script_path(env)];
    if !env.windows {
        v.extend(detect_shell_rc_files(env));
    }
    dedup(v)
}

pub(crate) fn remove_candidate_paths(env: &HostEnv) -> Vec<PathBuf> {
    let mut v = apply_paths(env);
    if !env.windows {
        let h = &env.home;
        v.extend([".profile", ".bash_profile", ".bash_login", ".bashrc", ".zlogin", ".zshrc"].iter().map(|n| h.join(n)));
        v.push(fish_dir(h).join(FISH_HOOK));
        v.push(fish_dir(h).join(LEGACY_FISH_HOOK));
    }
    dedup(v)
}

/// The gateway URL the desktop hook points Antigravity at.
pub(crate) fn hook_base(cfg: &Config) -> String {
    let port = if cfg.server.port == 0 { config::DEFAULT_LISTEN_PORT as i64 } else { cfg.server.port };
    format!("http://127.0.0.1:{port}")
}

/// Where the User-environment routing variables point (see [`DesktopHookStatus::routing`]).
pub(crate) fn classify_routing(current: &BTreeMap<String, String>, base: &str) -> &'static str {
    let vals: Vec<&str> = ROUTING_VARS.iter().map(|k| current.get(*k).map_or("", |v| v.trim())).collect();
    if vals.iter().all(|v| v.is_empty()) {
        "missing"
    } else if vals.iter().any(|v| !v.is_empty() && !is_loopback_url(v)) {
        "custom"
    } else if vals.iter().all(|v| v.trim_end_matches('/') == base) {
        "gateway"
    } else {
        "stale"
    }
}

pub(crate) fn status(env: &HostEnv, base: &str) -> DesktopHookStatus {
    let env_path = env_script_path(env);
    let env_file = env_path.display().to_string();
    if env.windows {
        // The routing itself lives in the User environment; env_file is the
        // launcher kept for starting Antigravity by hand.
        let (routing, warning) = match read_user_env(env) {
            Ok(cur) => (classify_routing(&cur, base).to_string(), String::new()),
            Err(e) => ("unknown".to_string(), format!("could not read the Antigravity routing variables: {e:#}")),
        };
        return DesktopHookStatus { installed: env_path.exists() && routing == "gateway", rc_file: "User environment (HKCU\\Environment)".into(), env_file, routing, warning };
    }
    let targets = detect_shell_rc_files(env);
    let mut rc = targets.first().map(|p| p.display().to_string()).unwrap_or_default();
    let mut installed = false;
    if env_path.exists()
        && let Some(c) = targets.iter().find(|c| std::fs::read_to_string(c).is_ok_and(|s| s.contains(MARKER_BEGIN)))
    {
        installed = true;
        rc = c.display().to_string();
    }
    DesktopHookStatus { installed, env_file, rc_file: rc, ..Default::default() }
}

fn windows_launcher(base: &str) -> String {
    format!(
        r#"@echo off
REM Generated by liftgate: launches Antigravity routed through the local Liftgate gateway.
REM The variables below only exist for this launch; nothing is set globally.
set "CLOUD_CODE_URL={base}"
set "GOOGLE_GEMINI_BASE_URL={base}"
set "AICODE_ENDPOINT_URL={base}"
if "%GEMINI_API_KEY%"=="" set "GEMINI_API_KEY=liftgate-local"
set "AGY_EXE="
if exist "%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe" set "AGY_EXE=%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe"
if "%AGY_EXE%"=="" if exist "%LOCALAPPDATA%\Antigravity\Antigravity.exe" set "AGY_EXE=%LOCALAPPDATA%\Antigravity\Antigravity.exe"
if "%AGY_EXE%"=="" if exist "%ProgramFiles%\Antigravity\Antigravity.exe" set "AGY_EXE=%ProgramFiles%\Antigravity\Antigravity.exe"
if not "%AGY_EXE%"=="" (
  start "" "%AGY_EXE%" %*
) else (
  echo Antigravity.exe not found in %LOCALAPPDATA%\Programs\Antigravity, %LOCALAPPDATA%\Antigravity, or %ProgramFiles%\Antigravity
  echo Launch Antigravity manually from this shell with CLOUD_CODE_URL={base}
  pause
)
"#
    )
    .replace('\n', "\r\n")
}

fn posix_script(base: &str) -> String {
    format!(
        r#"# Generated by liftgate — injects ONLY during Antigravity launch and scrubs child shells
if [ "${{ANTIGRAVITY_RESOLVING_ENVIRONMENT:-}}" = "1" ] && [ "${{LIFTGATE_HOOK_ACTIVE:-}}" != "1" ]; then
  if command -v curl >/dev/null 2>&1 && curl -fsS --max-time 1 "{base}/healthz" >/dev/null 2>&1; then
    _liftgate_prefix="LIFTGATE_ORIG_"
    if [ -n "${{CLOUD_CODE_URL:-}}" ]; then
      export LIFTGATE_ORIG_CLOUD_CODE_URL="$CLOUD_CODE_URL"
    fi
    if [ -n "${{GOOGLE_GEMINI_BASE_URL:-}}" ]; then
      export LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL="$GOOGLE_GEMINI_BASE_URL"
    fi
    if [ -n "${{AICODE_ENDPOINT_URL:-}}" ]; then
      export LIFTGATE_ORIG_AICODE_ENDPOINT_URL="$AICODE_ENDPOINT_URL"
    fi
    _liftgate_vars="CLOUD_CODE_URL,GOOGLE_GEMINI_BASE_URL,AICODE_ENDPOINT_URL"
    if [ -z "${{GEMINI_API_KEY:-}}" ] || [ "${{GEMINI_API_KEY:-}}" = "liftgate-local" ]; then
      export GEMINI_API_KEY="liftgate-local"
      _liftgate_vars="${{_liftgate_vars}},GEMINI_API_KEY"
    fi
    export CLOUD_CODE_URL="{base}"
    export GOOGLE_GEMINI_BASE_URL="{base}"
    export AICODE_ENDPOINT_URL="{base}"
    export LIFTGATE_HOOK_ACTIVE="1"
    export JETSKI_MCP_ENV_RESTORE_PREFIX="$_liftgate_prefix"
    export JETSKI_MCP_ENV_RESTORE_VARS="$_liftgate_vars"
  fi
elif [ "${{ANTIGRAVITY_RESOLVING_ENVIRONMENT:-}}" != "1" ] && [ "${{LIFTGATE_HOOK_ACTIVE:-}}" = "1" ]; then
  # Scrub injected proxy env vars inside child terminals so normal scripts stay clean
  if [ -n "${{LIFTGATE_ORIG_CLOUD_CODE_URL:-}}" ]; then
    export CLOUD_CODE_URL="$LIFTGATE_ORIG_CLOUD_CODE_URL"
  else
    unset CLOUD_CODE_URL
  fi
  if [ -n "${{LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL:-}}" ]; then
    export GOOGLE_GEMINI_BASE_URL="$LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL"
  else
    unset GOOGLE_GEMINI_BASE_URL
  fi
  if [ -n "${{LIFTGATE_ORIG_AICODE_ENDPOINT_URL:-}}" ]; then
    export AICODE_ENDPOINT_URL="$LIFTGATE_ORIG_AICODE_ENDPOINT_URL"
  else
    unset AICODE_ENDPOINT_URL
  fi
  if [ "${{GEMINI_API_KEY:-}}" = "liftgate-local" ]; then
    unset GEMINI_API_KEY
  fi
  unset LIFTGATE_HOOK_ACTIVE LIFTGATE_ORIG_CLOUD_CODE_URL LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL LIFTGATE_ORIG_AICODE_ENDPOINT_URL JETSKI_MCP_ENV_RESTORE_PREFIX JETSKI_MCP_ENV_RESTORE_VARS
fi
"#
    )
}

fn fish_script(base: &str) -> String {
    format!(
        r#"{MARKER_BEGIN}
if test "$ANTIGRAVITY_RESOLVING_ENVIRONMENT" = "1" -a "$LIFTGATE_HOOK_ACTIVE" != "1"
  if curl -fsS --max-time 1 "{base}/healthz" >/dev/null 2>&1
    if set -q CLOUD_CODE_URL
      set -gx LIFTGATE_ORIG_CLOUD_CODE_URL "$CLOUD_CODE_URL"
    end
    if set -q GOOGLE_GEMINI_BASE_URL
      set -gx LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL "$GOOGLE_GEMINI_BASE_URL"
    end
    if set -q AICODE_ENDPOINT_URL
      set -gx LIFTGATE_ORIG_AICODE_ENDPOINT_URL "$AICODE_ENDPOINT_URL"
    end
    if test -z "$GEMINI_API_KEY" -o "$GEMINI_API_KEY" = "liftgate-local"
      set -gx GEMINI_API_KEY "liftgate-local"
    end
    set -gx CLOUD_CODE_URL "{base}"
    set -gx GOOGLE_GEMINI_BASE_URL "{base}"
    set -gx AICODE_ENDPOINT_URL "{base}"
    set -gx LIFTGATE_HOOK_ACTIVE "1"
  end
else if test "$ANTIGRAVITY_RESOLVING_ENVIRONMENT" != "1" -a "$LIFTGATE_HOOK_ACTIVE" = "1"
  if set -q LIFTGATE_ORIG_CLOUD_CODE_URL
    set -gx CLOUD_CODE_URL "$LIFTGATE_ORIG_CLOUD_CODE_URL"
  else
    set -e CLOUD_CODE_URL
  end
  if set -q LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL
    set -gx GOOGLE_GEMINI_BASE_URL "$LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL"
  else
    set -e GOOGLE_GEMINI_BASE_URL
  end
  if set -q LIFTGATE_ORIG_AICODE_ENDPOINT_URL
    set -gx AICODE_ENDPOINT_URL "$LIFTGATE_ORIG_AICODE_ENDPOINT_URL"
  else
    set -e AICODE_ENDPOINT_URL
  end
  if test "$GEMINI_API_KEY" = "liftgate-local"
    set -e GEMINI_API_KEY
  end
  set -e LIFTGATE_HOOK_ACTIVE LIFTGATE_ORIG_CLOUD_CODE_URL LIFTGATE_ORIG_GOOGLE_GEMINI_BASE_URL LIFTGATE_ORIG_AICODE_ENDPOINT_URL
end
{MARKER_END}
"#
    )
}

fn write_preserve(path: &Path, data: &[u8], default_mode: u32) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    fsutil::write_atomic_preserve(path, data, ".liftgate-rc-", default_mode)?;
    Ok(())
}

/// Variables Antigravity App reads to find its Cloud Code and Gemini endpoints.
const ROUTING_VARS: [&str; 3] = ["CLOUD_CODE_URL", "GOOGLE_GEMINI_BASE_URL", "AICODE_ENDPOINT_URL"];
const API_KEY_VAR: &str = "GEMINI_API_KEY";
const PLACEHOLDER_KEY: &str = "liftgate-local";
const LEGACY_PLACEHOLDER_KEY: &str = "moonagy-local";

fn is_loopback_url(v: &str) -> bool {
    let v = v.trim().trim_end_matches('/');
    ["http://127.0.0.1:", "http://localhost:"].iter().any(|p| v.strip_prefix(p).is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())))
}

/// What to change in the User environment so programs route through `base`
/// (or, with `None`, stop doing so). Values the user set are left alone.
pub(crate) fn user_env_changes(current: &BTreeMap<String, String>, base: Option<&str>) -> Vec<(String, Option<String>)> {
    let get = |k: &str| current.get(k).map(|v| v.trim()).unwrap_or("");
    let mut out = Vec::new();
    for k in ROUTING_VARS {
        let cur = get(k);
        match base {
            Some(b) if cur.trim_end_matches('/') != b && (cur.is_empty() || is_loopback_url(cur)) => out.push((k.to_string(), Some(b.to_string()))),
            None if is_loopback_url(cur) => out.push((k.to_string(), None)),
            _ => {}
        }
    }
    let key = get(API_KEY_VAR);
    match base {
        Some(_) if key.is_empty() || key == LEGACY_PLACEHOLDER_KEY => out.push((API_KEY_VAR.to_string(), Some(PLACEHOLDER_KEY.to_string()))),
        None if key == PLACEHOLDER_KEY || key == LEGACY_PLACEHOLDER_KEY => out.push((API_KEY_VAR.to_string(), None)),
        _ => {}
    }
    out
}

pub(crate) fn read_user_env(env: &HostEnv) -> Result<BTreeMap<String, String>> {
    let keys: Vec<&str> = ROUTING_VARS.iter().copied().chain([API_KEY_VAR]).collect();
    match &env.user_env {
        UserEnv::File(p) => {
            let raw = match std::fs::read_to_string(p) {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
                Err(e) => return Err(e.into()),
            };
            if raw.trim().is_empty() {
                return Ok(BTreeMap::new());
            }
            let all: BTreeMap<String, String> = serde_json::from_str(&raw).context("parse User environment")?;
            Ok(all.into_iter().filter(|(k, _)| keys.contains(&k.as_str())).collect())
        }
        UserEnv::Real => real_user_env(&keys),
    }
}

#[cfg(windows)]
fn real_user_env(keys: &[&str]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for k in keys {
        if let Some(v) = super::winenv::get(k)?.filter(|v| !v.is_empty()) {
            out.insert(k.to_string(), v);
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
fn real_user_env(_keys: &[&str]) -> Result<BTreeMap<String, String>> {
    Ok(BTreeMap::new())
}

fn write_user_env(env: &HostEnv, changes: &[(String, Option<String>)]) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    match &env.user_env {
        UserEnv::File(p) => {
            let mut all: BTreeMap<String, String> = match std::fs::read_to_string(p) {
                Ok(s) if !s.trim().is_empty() => serde_json::from_str(&s)?,
                _ => BTreeMap::new(),
            };
            for (k, v) in changes {
                match v {
                    Some(v) => all.insert(k.clone(), v.clone()),
                    None => all.remove(k),
                };
            }
            std::fs::write(p, serde_json::to_vec_pretty(&all)?)?;
            Ok(())
        }
        #[cfg(windows)]
        UserEnv::Real => super::winenv::set_all(changes),
        #[cfg(not(windows))]
        UserEnv::Real => Ok(()),
    }
}

/// Points the User environment at the gateway (Windows).
fn apply_user_env(env: &HostEnv, base: &str) -> Result<()> {
    let current = read_user_env(env)?;
    write_user_env(env, &user_env_changes(&current, Some(base)))
}

/// Removes the routing variables Liftgate set (Windows).
fn remove_user_env(env: &HostEnv) -> Result<()> {
    let current = read_user_env(env)?;
    write_user_env(env, &user_env_changes(&current, None))
}

/// Windows: routes Antigravity to a gateway that just started, if the user
/// synced Liftgate (the launcher marks that). Returns whether it did.
pub fn resume_desktop_routing(cfg: &Config, env: &HostEnv) -> Result<bool> {
    if !env.windows || !env_script_path(env).exists() {
        return Ok(false);
    }
    apply_user_env(env, &hook_base(cfg))?;
    Ok(true)
}

/// Windows: withdraws the routing while the gateway is stopped, so
/// Antigravity started meanwhile uses its own backend. The launcher stays, so
/// the next `liftgate serve` resumes it.
pub fn suspend_desktop_routing(env: &HostEnv) -> Result<()> {
    if !env.windows {
        return Ok(());
    }
    remove_user_env(env)
}

/// Writes env.sh (or the Windows launcher and User environment) and hooks the
/// shell RC files.
pub fn install_desktop_hook(cfg: &Config, env: &HostEnv) -> Result<DesktopHookStatus> {
    let env_path = env_script_path(env);
    fsutil::ensure_safe_dir(&env.config_dir)?;
    let base = hook_base(cfg);
    if env.windows {
        write_preserve(&env_path, windows_launcher(&base).as_bytes(), 0o644)?;
        // A registry problem must not stop the model sync: report it instead.
        let err = apply_user_env(env, &base).err();
        let mut st = status(env, &base);
        if let Some(e) = err {
            st.warning = format!("could not set the Antigravity routing variables in the User environment: {e:#}");
        }
        return Ok(st);
    }
    write_preserve(&env_path, posix_script(&base).as_bytes(), 0o600)?;
    remove_legacy_hook(env);
    for rc in detect_shell_rc_files(env) {
        if rc.extension().is_some_and(|e| e == "fish") {
            write_preserve(&rc, fish_script(&base).as_bytes(), 0o600)?;
            continue;
        }
        let p = env_path.display();
        upsert_marker_block(&rc, &format!("{MARKER_BEGIN}\n[ -f \"{p}\" ] && . \"{p}\"\n{MARKER_END}\n"))?;
    }
    Ok(status(env, &base))
}

/// Removes the marker blocks, the fish hook and env.sh / the launcher.
pub fn remove_desktop_hook(env: &HostEnv) -> Result<DesktopHookStatus> {
    let _ = std::fs::remove_file(env_script_path(env));
    let warning = if env.windows { remove_user_env(env).err().map(|e| format!("could not remove the Antigravity routing variables from the User environment: {e:#}")) } else { None };
    if !env.windows {
        for rc in remove_candidate_paths(env) {
            if rc.file_name().is_some_and(|n| n == FISH_HOOK || n == LEGACY_FISH_HOOK) {
                let _ = std::fs::remove_file(&rc);
            } else if rc != env_script_path(env) {
                let _ = remove_marker_block(&rc);
            }
        }
    }
    let mut st = status(env, "");
    st.warning = warning.unwrap_or_default();
    Ok(st)
}

pub(crate) fn upsert_marker_block(path: &Path, block: &str) -> Result<()> {
    let raw = match std::fs::read(path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    if !raw.is_empty() {
        write_backup_once(path, &raw)?;
    }
    let mut content = strip_marker_block(&String::from_utf8_lossy(&raw));
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push('\n');
    content.push_str(block);
    write_preserve(path, content.as_bytes(), 0o644)
}

fn remove_marker_block(path: &Path) -> Result<()> {
    let Ok(raw) = std::fs::read_to_string(path) else { return Ok(()) };
    let cleaned = strip_marker_block(&raw);
    if cleaned != raw {
        write_preserve(path, cleaned.as_bytes(), 0o644)?;
    }
    Ok(())
}

/// Drops the hook a pre-rename (MoonAGY) build left in shell RC files.
fn remove_legacy_hook(env: &HostEnv) {
    let _ = std::fs::remove_file(fish_dir(&env.home).join(LEGACY_FISH_HOOK));
    for rc in remove_candidate_paths(env) {
        if let Ok(raw) = std::fs::read_to_string(&rc)
            && raw.contains(LEGACY_MARKER_BEGIN)
        {
            let _ = write_preserve(&rc, strip_block(&raw, LEGACY_MARKER_BEGIN, LEGACY_MARKER_END).as_bytes(), 0o644);
        }
    }
}

/// Removes our marker block, and one left by a pre-rename build.
pub(crate) fn strip_marker_block(text: &str) -> String {
    strip_block(&strip_block(text, MARKER_BEGIN, MARKER_END), LEGACY_MARKER_BEGIN, LEGACY_MARKER_END)
}

fn strip_block(text: &str, begin: &str, end_marker: &str) -> String {
    let Some(start) = text.find(begin) else { return text.into() };
    let Some(end) = text[start..].find(end_marker) else { return text.into() };
    let mut end_pos = start + end + end_marker.len();
    if text.as_bytes().get(end_pos) == Some(&b'\n') {
        end_pos += 1;
    }
    let before = text[..start].trim_end_matches('\n');
    let after = text[end_pos..].trim_start_matches('\n');
    match (before.is_empty(), after.is_empty()) {
        (true, _) => after.into(),
        (false, true) => format!("{before}\n"),
        _ => format!("{before}\n\n{after}"),
    }
}
