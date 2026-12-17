# liftgate one-liner installer (Windows PowerShell).
#
#   irm https://raw.githubusercontent.com/tainguyenwork9/Liftgate/main/gateway/get.ps1 | iex
#
# Downloads the latest release binary (no Rust needed), installs the background
# service + Antigravity integration and the Liftgate Studio plugin. Antigravity
# is pointed at the gateway through the User environment, so it uses Liftgate
# however it is started; values you set yourself are left alone.
#
# Env overrides:
#   $env:LIFTGATE_VERSION         pin a tag (default: latest)
#   $env:LIFTGATE_SKIP_CHECKSUM=1 skip SHA-256 verification (NOT recommended)

$ErrorActionPreference = "Stop"
$Repo = "tainguyenwork9/Liftgate"
$BinDir = Join-Path $env:LOCALAPPDATA "liftgate\bin"
$BinPath = Join-Path $BinDir "liftgate.exe"

$Arch = if ([Environment]::Is64BitOperatingSystem) {
    if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64" }
} else { throw "32-bit Windows is not supported." }

if ($env:LIFTGATE_VERSION) {
    $BaseUrl = "https://github.com/$Repo/releases/download/$($env:LIFTGATE_VERSION)"
    $Tag = $env:LIFTGATE_VERSION
} else {
    $BaseUrl = "https://github.com/$Repo/releases/latest/download"
    $Tag = "latest"
}
$Asset = "liftgate-windows-$Arch.exe"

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

Write-Host "==> Installing liftgate ($Tag, windows/$Arch)..."
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
$Tmp = Join-Path $env:TEMP "liftgate-download.exe"

try {
    Invoke-WebRequest -Uri "$BaseUrl/$Asset" -OutFile $Tmp -UseBasicParsing
} catch {
    Remove-Item -Force $Tmp -ErrorAction SilentlyContinue
    throw "Could not download $Asset. If no release exists yet, clone the repo and run gateway\install.ps1 (requires Rust from https://rustup.rs). Original error: $_"
}

# Verify SHA-256 checksum. Fail closed: a missing/unreadable SHA256SUMS.txt or
# a missing entry for this asset aborts the install, unless the user explicitly
# opts out with $env:LIFTGATE_SKIP_CHECKSUM = "1".
try {
    if ($env:LIFTGATE_SKIP_CHECKSUM -eq "1") {
        Write-Warning "LIFTGATE_SKIP_CHECKSUM=1 - skipping SHA-256 verification."
        Write-Warning "The downloaded binary will be installed WITHOUT integrity checks."
    } else {
        try {
            $Sums = (Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS.txt" -UseBasicParsing).Content
        } catch {
            throw "Could not download $BaseUrl/SHA256SUMS.txt - refusing to install an unverified binary. Set `$env:LIFTGATE_SKIP_CHECKSUM = '1' to skip verification (not recommended). Original error: $_"
        }
        # Match the exact asset name in field 2 (same semantics as get.sh).
        $Line = ($Sums -split "`n") |
            ForEach-Object { $_.Trim() } |
            Where-Object {
                $Fields = $_ -split "\s+", 2
                if ($Fields.Count -lt 2) { return $false }
                $Name = $Fields[1].TrimStart("*").Trim()
                ($Name -eq $Asset) -or ($Name -eq "*$Asset")
            } | Select-Object -First 1
        if (-not $Line) {
            throw "No checksum entry for $Asset in SHA256SUMS.txt - refusing to install an unverified binary. Set `$env:LIFTGATE_SKIP_CHECKSUM = '1' to skip verification (not recommended)."
        }
        $Expected = ($Line -split "\s+")[0].Trim().ToLower()
        $Actual = (Get-FileHash $Tmp -Algorithm SHA256).Hash.ToLower()
        if ($Actual -ne $Expected) { throw "Checksum mismatch for $Asset - aborting." }
        Write-Host "Checksum verified"
    }
    Stop-LiftgateGateway $BinPath
    Move-Item -Force $Tmp $BinPath
    Write-Host "Downloaded release binary: $BinPath"
} catch {
    Remove-Item -Force $Tmp -ErrorAction SilentlyContinue
    throw
}

# Add BinDir to User PATH if missing
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (($UserPath -split ";") -notcontains $BinDir) {
    [Environment]::SetEnvironmentVariable("Path", "$UserPath;$BinDir", "User")
    $env:Path = "$env:Path;$BinDir"
    Write-Host "Added $BinDir to user PATH (restart terminals to pick it up)"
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

Write-Host "==> Installing background service & Antigravity integration..."
& $BinPath install --sync
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Installing Liftgate Studio plugin..."
& $BinPath install-plugin
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> Running diagnostics..."
& $BinPath doctor

Write-Host ""
Write-Host "Ready!"
Write-Host "  1. Restart Antigravity as usual, then open Liftgate Studio"
Write-Host "  2. Pick a provider preset, click Detect Local (Ollama/LM Studio), or Sign in with ChatGPT."
Write-Host "  3. Save & Apply and restart Antigravity once - your models appear in the picker, Orchestrator, and Executor."