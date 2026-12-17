$ErrorActionPreference = "Stop"

# Installs liftgate on Windows from this source checkout (requires Rust).
# `liftgate install --sync` points Antigravity at the gateway through the User
# environment (CLOUD_CODE_URL, GOOGLE_GEMINI_BASE_URL, AICODE_ENDPOINT_URL and a
# placeholder GEMINI_API_KEY), so Antigravity started from anywhere uses
# Liftgate. Values you set yourself are left alone.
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

# A running gateway locks its executable. Stop it cleanly (this also hands
# Antigravity its own backend back until the new one starts), then move the
# old file aside: Antigravity's `liftgate mcp` processes may still hold it.
function Stop-LiftgateGateway([string]$Exe) {
    if (-not (Test-Path $Exe)) { return }
    # Builds before 2.0.2 reject `stop` on stderr; never let that abort the install.
    try { & $Exe stop *> $null } catch { }
    # Builds before 2.0.2 have no `stop`: end only their `serve` processes.
    Get-CimInstance Win32_Process -Filter "Name = 'liftgate.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.ExecutablePath -eq $Exe -and $_.CommandLine -match '\sserve(\s|$)' } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 300
    Get-ChildItem -Path "$Exe.old-*" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
    Move-Item -Force $Exe "$Exe.old-$([DateTime]::Now.Ticks)"
}

New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
Stop-LiftgateGateway $BinPath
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

Write-Host ""
Write-Host "Ready!"
Write-Host "  1. Restart Antigravity (from the taskbar, desktop or Start Menu as usual)."
Write-Host "  2. Open the Liftgate Studio panel, add a provider (API key, OpenRouter, Bedrock, local runtime or ChatGPT sign-in) and click Save & Apply."
exit 0
