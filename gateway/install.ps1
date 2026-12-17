$ErrorActionPreference = "Stop"

# Installs liftgate on Windows from this source checkout (requires Rust).
# Nothing is written to the global environment: Antigravity is routed through
# the gateway by the launcher `liftgate install` generates
# (%APPDATA%\liftgate\launch-antigravity.cmd), which sets the variables for that
# launch only.
$RepoDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$BinDir = Join-Path $env:LOCALAPPDATA "liftgate\bin"
$BinPath = Join-Path $BinDir "liftgate.exe"

# rustup adds ~\.cargo\bin to PATH only for terminals opened after it ran.
$CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path (Join-Path $CargoBin "cargo.exe"))) {
    $env:Path = "$CargoBin;$env:Path"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error "Rust is required to build liftgate from source: install it from https://rustup.rs and re-run."
    exit 1
}

Write-Host "==> Building liftgate.exe (cargo build --release)..."
& cargo build --release --locked --manifest-path (Join-Path $RepoDir "Cargo.toml")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$Built = Join-Path $RepoDir "target\release\liftgate.exe"

New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
# A running gateway locks its executable; stop only the installed copy.
Get-Process -Name liftgate -ErrorAction SilentlyContinue |
    Where-Object { -not $_.Path -or $_.Path -eq $BinPath } |
    Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300
Copy-Item -Force $Built $BinPath
Write-Host "Installed binary: $BinPath"

# Add BinDir to User PATH if missing (so `liftgate` works in new terminals).
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not ($UserPath -split ";" | Where-Object { $_ -eq $BinDir })) {
    $NewPath = if ([string]::IsNullOrWhiteSpace($UserPath)) { $BinDir } else { "$UserPath;$BinDir" }
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    $env:Path = "$env:Path;$BinDir"
    Write-Host "Added $BinDir to User PATH."
}

# Older versions set these globally for every program; remove them, but only
# when they still hold the values Liftgate wrote.
foreach ($k in @("CLOUD_CODE_URL", "GOOGLE_GEMINI_BASE_URL", "AICODE_ENDPOINT_URL")) {
    $v = [Environment]::GetEnvironmentVariable($k, "User")
    if ($v -and $v -match '^http://(127\.0\.0\.1|localhost):\d+/?$') {
        [Environment]::SetEnvironmentVariable($k, $null, "User")
        Write-Host "Removed legacy global $k (the Antigravity launcher sets it per launch)."
    }
}
if ([Environment]::GetEnvironmentVariable("GEMINI_API_KEY", "User") -in @("moonagy-local", "liftgate-local")) {
    [Environment]::SetEnvironmentVariable("GEMINI_API_KEY", $null, "User")
    Write-Host "Removed legacy global GEMINI_API_KEY placeholder."
}

# Remove the pre-rename MoonAGY binary. `liftgate install` below removes its
# service and Antigravity entries, and the first run moves its settings.
$LegacyDir = Join-Path $env:LOCALAPPDATA "moonagy"
$LegacyBinDir = Join-Path $LegacyDir "bin"
if (Test-Path $LegacyDir) {
    Get-Process -Name moonagy -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300
    Remove-Item -Recurse -Force $LegacyDir -ErrorAction SilentlyContinue
    $p = [Environment]::GetEnvironmentVariable("Path", "User")
    [Environment]::SetEnvironmentVariable("Path", ((($p -split ";") | Where-Object { $_ -and $_ -ne $LegacyBinDir }) -join ";"), "User")
    Write-Host "Removed the old MoonAGY binary: $LegacyDir"
}

Write-Host "==> Installing Startup launcher & Antigravity integration..."
& $BinPath install --sync
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Installing Antigravity plugin (Liftgate Studio, MCP, rules, skill)..."
& $BinPath install-plugin --source (Join-Path $RepoDir "plugin")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Running diagnostics..."
& $BinPath doctor

$ConfigDir = if ($env:LIFTGATE_CONFIG_DIR) { $env:LIFTGATE_CONFIG_DIR } else { Join-Path $env:APPDATA "liftgate" }
Write-Host ""
Write-Host "Ready!"
Write-Host "  1. Start Antigravity with: $(Join-Path $ConfigDir 'launch-antigravity.cmd')"
Write-Host "     (Antigravity IDE needs no launcher: its settings were synced.)"
Write-Host "  2. Open the Liftgate Studio panel, add a provider (API key, OpenRouter, Bedrock, local runtime or ChatGPT sign-in) and click Save & Apply."
exit 0
