$ErrorActionPreference = "SilentlyContinue"

# Removes MoonAGY completely: gateway, Startup launcher, Antigravity settings
# entries, plugin, IDE extension, shortcuts and vault/telemetry (--purge).

$BinDir = Join-Path $env:LOCALAPPDATA "moonagy\bin"
$BinPath = Join-Path $BinDir "moonagy.exe"
$StartMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$IdeCli = Join-Path $env:LOCALAPPDATA "Programs\Antigravity IDE\bin\antigravity-ide.cmd"

Write-Host "==> Stopping the gateway..."
Get-Process -Name moonagy | Where-Object { -not $_.Path -or $_.Path -eq $BinPath } | Stop-Process -Force
Start-Sleep -Milliseconds 300

Write-Host "==> Removing service, Antigravity entries, plugin and vault..."
if (Test-Path $BinPath) {
    & $BinPath uninstall --purge
}

if (Test-Path $IdeCli) {
    & $IdeCli --uninstall-extension moonagy.moonagy-ide
}

Remove-Item -Force (Join-Path $StartMenu "Antigravity (MoonAGY).lnk"), (Join-Path $StartMenu "MoonAGY Gateway.lnk")
Remove-Item -Recurse -Force (Join-Path $env:LOCALAPPDATA "moonagy")

# Variables written globally by older versions: remove only MoonAGY's values.
foreach ($k in @("CLOUD_CODE_URL", "GOOGLE_GEMINI_BASE_URL", "AICODE_ENDPOINT_URL")) {
    $v = [Environment]::GetEnvironmentVariable($k, "User")
    if ($v -and $v -match '^http://(127\.0\.0\.1|localhost):\d+/?$') {
        [Environment]::SetEnvironmentVariable($k, $null, "User")
    }
}
if ([Environment]::GetEnvironmentVariable("GEMINI_API_KEY", "User") -eq "moonagy-local") {
    [Environment]::SetEnvironmentVariable("GEMINI_API_KEY", $null, "User")
}

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$Cleaned = (($UserPath -split ";") | Where-Object { $_ -and ($_ -ne $BinDir) }) -join ";"
[Environment]::SetEnvironmentVariable("Path", $Cleaned, "User")

Write-Host "Uninstalled MoonAGY completely."
