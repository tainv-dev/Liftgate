# Cross-Platform Guide (Linux / macOS / Windows)

## Default Paths by OS

| Component | Linux | macOS | Windows |
|---|---|---|---|
| Config Vault | `~/.config/liftgate/config.json` | `~/Library/Application Support/liftgate/config.json` | `%AppData%\liftgate\config.json` |
| Telemetry Store | `~/.config/liftgate/data/metrics.json` | `~/Library/Application Support/liftgate/data/metrics.json` | `%AppData%\liftgate\data\metrics.json` |
| Antigravity CLI Settings | `~/.gemini/antigravity-cli/settings.json` | `~/.gemini/antigravity-cli/settings.json` | `%USERPROFILE%\.gemini\antigravity-cli\settings.json` |
| Antigravity Plugin | `~/.gemini/config/plugins/liftgate` | `~/.gemini/config/plugins/liftgate` | `%USERPROFILE%\.gemini\config\plugins\liftgate` |
| Background Service | `~/.config/systemd/user/liftgate.service` | `~/Library/LaunchAgents/io.agy.liftgate.plist` | `%AppData%\Microsoft\Windows\Start Menu\Programs\Startup\liftgate.vbs` |
| Desktop Hook / Launcher | `~/.config/liftgate/env.sh` + Shell RC | `~/Library/Application Support/liftgate/env.sh` + Shell RC | User environment + `%AppData%\liftgate\launch-antigravity.cmd` |

> Set `LIFTGATE_CONFIG_DIR` to override the config & telemetry directory on any OS (`MOONAGY_CONFIG_DIR` is still read for older setups).

---

## Linux

1. **Install binary:**
   ```bash
   make install-local
   ```
   Ensure `~/.local/bin` is in your `PATH`.
2. **Install background daemon & plugin:**
   ```bash
   liftgate install
   liftgate install-plugin
   ```
   Then open **Liftgate Studio** in Antigravity (or use `liftgate add-provider`, `liftgate detect-local`, or `liftgate chatgpt login`) to connect your models.
3. **Inspect service & logs:**
   ```bash
   systemctl --user status liftgate.service
   journalctl --user -u liftgate.service -n 50 --no-pager
   ```

---

## macOS (Apple Silicon & Intel)

1. **Build & install binary:**
   ```bash
   cargo build --release --locked
   mkdir -p ~/.local/bin
   install -m 755 target/release/liftgate ~/.local/bin/liftgate
   ```
2. **Install LaunchAgent & plugin:**
   ```bash
   liftgate install
   liftgate install-plugin
   ```
   - `liftgate install` writes `~/Library/LaunchAgents/io.agy.liftgate.plist` (XML-escaped for special characters in paths) and loads it via `launchctl bootstrap` (with `launchctl load` fallback).
   - Gateway logs are written to `~/Library/Logs/liftgate.log`.
3. **Zsh / `$ZDOTDIR` handling:**
   - `sync-antigravity` honors `$ZDOTDIR` when set, backs up existing RC files to `.liftgate.bak`, writes atomically while preserving file permissions, and restores `LIFTGATE_ORIG_*` variables in child terminals.

---

## Windows

1. **Prepare binary:**
   Run `.\install.ps1` (builds with `cargo build --release`, copies to `%LOCALAPPDATA%\liftgate\bin` and adds it to the User `PATH`), or download `liftgate-windows-amd64.exe` from the release page and save it as `liftgate.exe` in a directory on your User `PATH`.
2. **Install & start background gateway:**
   ```powershell
   liftgate.exe install
   liftgate.exe install-plugin
   liftgate.exe doctor
   ```
   - `install` writes `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\liftgate.vbs` (runs hidden without a console window) and launches the gateway immediately. The script restarts the gateway if it crashes; it stops on a clean exit (`liftgate stop`, code 0) or when another gateway already holds the port (code 3).
3. **Launch Antigravity Desktop via gateway:**
   - `sync-antigravity` generates `%APPDATA%\liftgate\launch-antigravity.cmd`, which automatically checks:
     - `%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe`
     - `%LOCALAPPDATA%\Antigravity\Antigravity.exe`
     - `%ProgramFiles%\Antigravity\Antigravity.exe`
   - `install --sync` / `sync-antigravity` also write `CLOUD_CODE_URL`, `GOOGLE_GEMINI_BASE_URL`, `AICODE_ENDPOINT_URL` (`http://127.0.0.1:24180`) and a placeholder `GEMINI_API_KEY` to the User environment, so Antigravity Desktop is routed however it is started. A value the user set (anything but a loopback URL or the placeholder key) is left alone; `--remove` and `uninstall` remove only Liftgate's values. `launch-antigravity.cmd` remains for starting Antigravity by hand.
   - The variables follow the gateway's lifetime: `liftgate serve` sets them on start when the launcher exists (that is, Antigravity was synced) and removes them on a clean stop. If the gateway crashes three times within a minute of starting, or `liftgate.exe` is missing, `liftgate.vbs` removes them (and `setx` broadcasts the change), so Antigravity falls back to its own backend.
   - They are written with the registry API (`RegSetValueExW` + `WM_SETTINGCHANGE`), not PowerShell. If that fails, the sync still writes Antigravity's settings and reports a warning (`liftgate doctor`, Studio).
   - Antigravity IDE needs no launcher: `jetski.cloudCodeUrl` and `codeiumDev.languageServerEnv` in its `settings.json` carry the routing.

---

## Clean Uninstall

```bash
# Remove background service, desktop hooks, and Liftgate entries in settings.json:
liftgate uninstall

# Also purge vault config, telemetry metrics, and the installed plugin:
liftgate uninstall --purge
```
