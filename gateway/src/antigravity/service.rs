//! Opt-in user-level background service (`liftgate install`): systemd --user,
//! a macOS LaunchAgent, or a visible Windows Startup entry. Nothing is
//! installed unless the user runs that command; `liftgate uninstall` removes it.

use anyhow::{Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

type Runner<'a> = &'a dyn Fn(&str, &[&str]) -> Result<Vec<u8>, (String, Vec<u8>)>;

fn run_cmd(name: &str, args: &[&str]) -> Result<Vec<u8>, (String, Vec<u8>)> {
    match Command::new(name).args(args).output() {
        Ok(o) if o.status.success() => Ok([o.stdout, o.stderr].concat()),
        Ok(o) => Err((o.status.to_string(), [o.stdout, o.stderr].concat())),
        Err(e) => Err((e.to_string(), vec![])),
    }
}

fn fmt_output(out: &[u8]) -> String {
    String::from_utf8_lossy(out).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn wrap_err(kind: &str, path: &Path, cmd: &str, err: &str, out: &[u8], hint: &str) -> anyhow::Error {
    let detail = fmt_output(out);
    if detail.is_empty() {
        anyhow!("wrote {kind} at {}, but {cmd:?} failed ({err}); {hint}", path.display())
    } else {
        anyhow!("wrote {kind} at {}, but {cmd:?} failed ({err}: {detail}); {hint}", path.display())
    }
}

fn home() -> Result<PathBuf> {
    crate::fsutil::home_dir().ok_or_else(|| anyhow!("could not determine home directory"))
}

pub fn install_service(binary: Option<&Path>) -> Result<String> {
    let bin = match binary {
        Some(p) => p.to_path_buf(),
        None => std::env::current_exe()?,
    };
    let abs = std::path::absolute(&bin)?;
    let abs = abs.to_string_lossy().to_string();
    if cfg!(target_os = "linux") {
        install_systemd_user(&abs, &home()?, &run_cmd)
    } else if cfg!(target_os = "macos") {
        install_launch_agent(&abs, &home()?, &run_cmd)
    } else if cfg!(windows) {
        install_windows_startup(&abs)
    } else {
        bail!("unsupported OS {:?} for automatic service installation", std::env::consts::OS)
    }
}

/// File names of one generation of the background service.
struct ServiceNames {
    systemd_unit: &'static str,
    launch_agent: &'static str,
    startup_vbs: &'static str,
    exe: &'static str,
}

const SERVICE: ServiceNames = ServiceNames { systemd_unit: "liftgate.service", launch_agent: "io.agy.liftgate", startup_vbs: "liftgate.vbs", exe: "liftgate.exe" };
/// The service installed by builds from before the rename to Liftgate.
const LEGACY_SERVICE: ServiceNames = ServiceNames { systemd_unit: "moonagy.service", launch_agent: "io.agy.moonagy", startup_vbs: "moonagy.vbs", exe: "moonagy.exe" };

pub fn uninstall_service() -> Result<String> {
    remove_service(&SERVICE)
}

/// Stops and removes a pre-rename MoonAGY service so it does not hold the
/// gateway port. Returns a message only when one was found.
pub fn remove_legacy_service() -> Option<String> {
    let home = home().ok()?;
    let found = if cfg!(target_os = "linux") {
        home.join(".config/systemd/user").join(LEGACY_SERVICE.systemd_unit).exists()
    } else if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents").join(format!("{}.plist", LEGACY_SERVICE.launch_agent)).exists()
    } else {
        windows_startup_path(LEGACY_SERVICE.startup_vbs).is_ok_and(|p| p.exists())
    };
    if cfg!(windows) {
        // The old gateway may run without its Startup entry (e.g. started by
        // the old IDE extension); it would keep the port busy.
        let _ = run_cmd("taskkill", &["/F", "/IM", LEGACY_SERVICE.exe]);
    }
    if !found {
        return None;
    }
    remove_service(&LEGACY_SERVICE).ok().map(|m| format!("{m} (MoonAGY)"))
}

fn remove_service(names: &ServiceNames) -> Result<String> {
    let home = home()?;
    if cfg!(target_os = "linux") {
        let _ = run_cmd("systemctl", &["--user", "disable", "--now", names.systemd_unit]);
        let unit = home.join(".config/systemd/user").join(names.systemd_unit);
        let _ = std::fs::remove_file(&unit);
        let _ = run_cmd("systemctl", &["--user", "daemon-reload"]);
        Ok(format!("Removed systemd --user unit: {}", unit.display()))
    } else if cfg!(target_os = "macos") {
        let plist = home.join("Library/LaunchAgents").join(format!("{}.plist", names.launch_agent));
        let p = plist.to_string_lossy().to_string();
        let _ = run_cmd("launchctl", &["bootout", &format!("gui/{}", uid()), &p]);
        let _ = run_cmd("launchctl", &["unload", &p]);
        let _ = std::fs::remove_file(&plist);
        Ok(format!("Removed LaunchAgent: {}", plist.display()))
    } else if cfg!(windows) {
        let path = windows_startup_path(names.startup_vbs)?;
        let _ = std::fs::remove_file(&path);
        Ok(format!("Removed Windows Startup launcher: {} (stop any running {} from Task Manager if needed)", path.display(), names.exe))
    } else {
        bail!("unsupported OS {:?}", std::env::consts::OS)
    }
}

#[cfg(unix)]
fn uid() -> u32 {
    unsafe { libc::getuid() }
}
#[cfg(not(unix))]
fn uid() -> u32 {
    0
}

pub(crate) fn quote_systemd_arg(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(crate) fn systemd_unit(abs_bin: &str) -> String {
    format!(
        "[Unit]\nDescription=Antigravity Liftgate Local Gateway (liftgate)\nAfter=network-online.target\n\n[Service]\nType=simple\nExecStart={} serve\nRestart=on-failure\nRestartSec=3\nNoNewPrivileges=true\nPrivateTmp=true\n\n[Install]\nWantedBy=default.target\n",
        quote_systemd_arg(abs_bin)
    )
}

pub(crate) fn install_systemd_user(abs_bin: &str, home: &Path, run: Runner) -> Result<String> {
    let dir = home.join(".config").join("systemd").join("user");
    std::fs::create_dir_all(&dir)?;
    let unit = dir.join("liftgate.service");
    std::fs::write(&unit, systemd_unit(abs_bin))?;
    let steps: [(&[&str], &str); 3] = [
        (&["--user", "daemon-reload"], r#"ensure a systemd --user session is active or start the gateway manually with "liftgate serve""#),
        (&["--user", "enable", "liftgate.service"], r#"check "systemctl --user status liftgate.service" or start the gateway manually with "liftgate serve""#),
        (
            &["--user", "restart", "liftgate.service"],
            r#"check "systemctl --user status liftgate.service" and "journalctl --user -u liftgate.service", or start the gateway manually with "liftgate serve""#,
        ),
    ];
    for (args, hint) in steps {
        if let Err((err, out)) = run("systemctl", args) {
            return Err(wrap_err("systemd user unit", &unit, &format!("systemctl {}", args.join(" ")), &err, &out, hint));
        }
    }
    Ok(format!("Installed and enabled systemd user service at {}", unit.display()))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&#34;").replace('\'', "&#39;")
}

pub(crate) fn launch_agent_plist(abs_bin: &str, log: &str) -> String {
    let (b, l) = (xml_escape(abs_bin), xml_escape(log));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>io.agy.liftgate</string>
  <key>ProgramArguments</key>
  <array>
    <string>{b}</string>
    <string>serve</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{l}</string>
  <key>StandardErrorPath</key><string>{l}</string>
</dict>
</plist>
"#
    )
}

pub(crate) fn install_launch_agent(abs_bin: &str, home: &Path, run: Runner) -> Result<String> {
    let dir = home.join("Library").join("LaunchAgents");
    let log_dir = home.join("Library").join("Logs");
    std::fs::create_dir_all(&dir)?;
    std::fs::create_dir_all(&log_dir)?;
    let log = log_dir.join("liftgate.log").to_string_lossy().to_string();
    let plist = dir.join("io.agy.liftgate.plist");
    std::fs::write(&plist, launch_agent_plist(abs_bin, &log))?;
    let p = plist.to_string_lossy().to_string();
    let gui = format!("gui/{}", uid());
    let _ = run("launchctl", &["bootout", &gui, &p]);
    let _ = run("launchctl", &["unload", &p]);
    if let Err((boot_err, boot_out)) = run("launchctl", &["bootstrap", &gui, &p])
        && let Err((load_err, load_out)) = run("launchctl", &["load", &p])
    {
        let mut boot = boot_err;
        let d = fmt_output(&boot_out);
        if !d.is_empty() {
            boot = format!("{boot}: {d}");
        }
        let ld = fmt_output(&load_out);
        let load = if ld.is_empty() { load_err } else { format!("{load_err}: {ld}") };
        bail!(
            "wrote LaunchAgent plist at {p} (logs: {log}), but launchctl failed (bootstrap: {boot}; load fallback: {load}); run \"launchctl bootstrap {gui} {p}\" from a logged-in macOS GUI session or start the gateway manually with \"liftgate serve\""
        );
    }
    Ok(format!("Installed and loaded LaunchAgent at {p} (logs: {log})"))
}

fn windows_startup_path(file: &str) -> Result<PathBuf> {
    let appdata = std::env::var("APPDATA").ok().filter(|s| !s.trim().is_empty()).ok_or_else(|| anyhow!("APPDATA environment variable not set"))?;
    Ok(PathBuf::from(appdata).join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup").join(file))
}

/// The Windows Startup launcher: keeps `liftgate serve` running and, when it
/// cannot (Liftgate deleted without `liftgate uninstall`, or crashing on
/// start), gives Antigravity its own backend back.
pub(crate) fn windows_startup_vbs(abs_bin: &str) -> String {
    const TEMPLATE: &str = r#"' Started by `liftgate install`; remove with `liftgate uninstall`.
' Keeps the Liftgate gateway running. If it cannot run, the Antigravity
' routing variables are removed so Antigravity uses its own backend again.
Option Explicit
Dim sh, fso, exe, quick, started, code
Set sh = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
exe = "__EXE__"
quick = 0
Do
  If Not fso.FileExists(exe) Then
    RestoreAntigravity
    On Error Resume Next
    fso.DeleteFile WScript.ScriptFullName, True
    WScript.Quit
  End If
  started = Now
  code = sh.Run("""" & exe & """ serve", 0, True)
  ' 0: stopped on purpose (liftgate stop); 3: another gateway already runs.
  If code = 0 Or code = 3 Then WScript.Quit
  If DateDiff("s", started, Now) < 60 Then quick = quick + 1 Else quick = 0
  If quick >= 3 Then
    RestoreAntigravity
    WScript.Quit
  End If
  WScript.Sleep 3000
Loop

Function IsLoopback(v)
  Dim p, rest
  IsLoopback = False
  For Each p In Array("http://127.0.0.1:", "http://localhost:")
    If LCase(Left(v, Len(p))) = p Then
      rest = Mid(v, Len(p) + 1)
      If Right(rest, 1) = "/" Then rest = Left(rest, Len(rest) - 1)
      If Len(rest) > 0 And IsNumeric(rest) And InStr(rest, ".") = 0 Then IsLoopback = True
    End If
  Next
End Function

' Removes only Liftgate's values, then has setx broadcast the change so
' programs started from now on see it.
Sub RestoreAntigravity()
  Dim env, k, v, changed
  Set env = sh.Environment("USER")
  changed = False
  For Each k In Array("CLOUD_CODE_URL", "GOOGLE_GEMINI_BASE_URL", "AICODE_ENDPOINT_URL")
    v = Trim(env(k))
    If v <> "" And IsLoopback(v) Then
      env.Remove k
      changed = True
    End If
  Next
  v = env("GEMINI_API_KEY")
  If v = "liftgate-local" Or v = "moonagy-local" Then
    env.Remove "GEMINI_API_KEY"
    changed = True
  End If
  If changed Then
    sh.Run "setx LIFTGATE_ENV_REFRESH 1", 0, True
    env.Remove "LIFTGATE_ENV_REFRESH"
  End If
End Sub
"#;
    TEMPLATE.replace("__EXE__", &abs_bin.replace('"', "\"\"")).replace('\n', "\r\n")
}

fn install_windows_startup(abs_bin: &str) -> Result<String> {
    let path = windows_startup_path(SERVICE.startup_vbs)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, windows_startup_vbs(abs_bin))?;
    // Start now so the user does not have to sign out first.
    if Command::new("wscript.exe").arg(&path).spawn().is_err() {
        let _ = Command::new(abs_bin).arg("serve").spawn();
    }
    Ok(format!("Installed and started Windows Startup launcher at {} (remove with `liftgate uninstall`)", path.display()))
}
