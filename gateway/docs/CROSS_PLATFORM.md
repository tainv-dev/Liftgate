# Cross-Platform Guide (Linux / macOS / Windows)

## Default Paths by OS

| Component | Linux | macOS | Windows |
|---|---|---|---|
| Config Vault | `~/.config/moonagy/config.json` | `~/Library/Application Support/moonagy/config.json` | `%AppData%\moonagy\config.json` |
| Telemetry Store | `~/.config/moonagy/data/metrics.json` | `~/Library/Application Support/moonagy/data/metrics.json` | `%AppData%\moonagy\data\metrics.json` |
| Antigravity CLI Settings | `~/.gemini/antigravity-cli/settings.json` | `~/.gemini/antigravity-cli/settings.json` | `%USERPROFILE%\.gemini\antigravity-cli\settings.json` |
| Antigravity Plugin | `~/.gemini/config/plugins/moonagy` | `~/.gemini/config/plugins/moonagy` | `%USERPROFILE%\.gemini\config\plugins\moonagy` |
| Background Service | `~/.config/systemd/user/moonagy.service` | `~/Library/LaunchAgents/io.agy.moonagy.plist` | `%AppData%\Microsoft\Windows\Start Menu\Programs\Startup\moonagy.vbs` |
| Desktop Hook / Launcher | `~/.config/moonagy/env.sh` + Shell RC | `~/Library/Application Support/moonagy/env.sh` + Shell RC | `%AppData%\moonagy\launch-antigravity.cmd` |

> Set `MOONAGY_CONFIG_DIR` to override the config & telemetry directory on any OS.

---

## Linux

1. **Install binary:**
   ```bash
   make install-local
   ```
   Ensure `~/.local/bin` is in your `PATH`.
2. **Install background daemon & plugin:**
   ```bash
   moonagy install
   moonagy install-plugin
   ```
   Then open **MoonAGY Studio** in Antigravity (or use `moonagy add-provider`, `moonagy detect-local`, or `moonagy chatgpt login`) to connect your models.
3. **Inspect service & logs:**
   ```bash
   systemctl --user status moonagy.service
   journalctl --user -u moonagy.service -n 50 --no-pager
   ```

---

## macOS (Apple Silicon & Intel)

1. **Build & install binary:**
   ```bash
   cargo build --release --locked
   mkdir -p ~/.local/bin
   install -m 755 target/release/moonagy ~/.local/bin/moonagy
   ```
2. **Install LaunchAgent & plugin:**
   ```bash
   moonagy install
   moonagy install-plugin
   ```
   - `moonagy install` writes `~/Library/LaunchAgents/io.agy.moonagy.plist` (XML-escaped for special characters in paths) and loads it via `launchctl bootstrap` (with `launchctl load` fallback).
   - Gateway logs are written to `~/Library/Logs/moonagy.log`.
3. **Zsh / `$ZDOTDIR` handling:**
   - `sync-antigravity` honors `$ZDOTDIR` when set, backs up existing RC files to `.moonagy.bak`, writes atomically while preserving file permissions, and restores `MOONAGY_ORIG_*` variables in child terminals.

---

## Windows

1. **Prepare binary:**
   Run `.\install.ps1` (builds with `cargo build --release`, copies to `%LOCALAPPDATA%\moonagy\bin` and adds it to the User `PATH`), or download `moonagy-windows-amd64.exe` from the release page and save it as `moonagy.exe` in a directory on your User `PATH`.
2. **Install & start background gateway:**
   ```powershell
   moonagy.exe install
   moonagy.exe install-plugin
   moonagy.exe doctor
   ```
   - `install` writes `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\moonagy.vbs` (runs hidden without a console window) and launches the gateway immediately.
3. **Launch Antigravity Desktop via gateway:**
   - `sync-antigravity` generates `%APPDATA%\moonagy\launch-antigravity.cmd`, which automatically checks:
     - `%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe`
     - `%LOCALAPPDATA%\Antigravity\Antigravity.exe`
     - `%ProgramFiles%\Antigravity\Antigravity.exe`
   - Create a shortcut to `launch-antigravity.cmd` (`scripts\build-and-install.ps1` adds **Antigravity (MoonAGY)** to the Start Menu) to start Antigravity Desktop pre-routed through `http://127.0.0.1:24180`. The routing variables are set for that process only; MoonAGY never writes them to the User or system environment, and the installers remove the global copies older versions wrote.
   - Antigravity IDE needs no launcher: `jetski.cloudCodeUrl` and `codeiumDev.languageServerEnv` in its `settings.json` carry the routing.

---

## Clean Uninstall

```bash
# Remove background service, desktop hooks, and MoonAGY entries in settings.json:
moonagy uninstall

# Also purge vault config, telemetry metrics, and the installed plugin:
moonagy uninstall --purge
```
