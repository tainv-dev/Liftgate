$ErrorActionPreference = "Stop"

# Full Windows developer install from this checkout:
#   1. gateway\install.ps1 (cargo build, Startup launcher, Antigravity sync, plugin)
#   2. Start Menu shortcut for the Antigravity launcher (routing is scoped to it)
#   3. Package and install the MoonAGY IDE extension
# Nothing is written to the global environment.

$Root = Split-Path -Parent $PSScriptRoot
$GatewayDir = Join-Path $Root "gateway"
$ExtRoot = Join-Path $Root "ide-extension"
$ExtDist = Join-Path $ExtRoot "dist"
$IdeCli = Join-Path $env:LOCALAPPDATA "Programs\Antigravity IDE\bin\antigravity-ide.cmd"
$ConfigDir = if ($env:MOONAGY_CONFIG_DIR) { $env:MOONAGY_CONFIG_DIR } else { Join-Path $env:APPDATA "moonagy" }
$Launcher = Join-Path $ConfigDir "launch-antigravity.cmd"
$StartMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"

Write-Host "==> 1. Building and installing the gateway..."
& (Join-Path $GatewayDir "install.ps1")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 2. Creating Start Menu shortcut for the Antigravity launcher..."
# Replaced by the launcher shortcut; the Startup entry already runs the gateway.
Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $StartMenu "MoonAGY Gateway.lnk")
if (Test-Path $Launcher) {
    $Ws = New-Object -ComObject WScript.Shell
    $Sc = $Ws.CreateShortcut((Join-Path $StartMenu "Antigravity (MoonAGY).lnk"))
    $Sc.TargetPath = $Launcher
    $Sc.WorkingDirectory = $ConfigDir
    $Sc.WindowStyle = 7
    $Sc.Description = "Start Antigravity routed through the local MoonAGY gateway"
    $Sc.Save()
    Write-Host "Shortcut: Start Menu > Antigravity (MoonAGY)"
} else {
    Write-Warning "Launcher not found at $Launcher (run 'moonagy sync-antigravity')."
}

Write-Host "==> 3. Checking and packaging the MoonAGY IDE extension..."
node --check (Join-Path $ExtRoot "extension\extension.js")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$Version = (Get-Content -Raw (Join-Path $ExtRoot "extension\package.json") | ConvertFrom-Json).version
New-Item -ItemType Directory -Force -Path $ExtDist | Out-Null
$VsixPath = Join-Path $ExtDist "moonagy-$Version.vsix"
if (Test-Path $VsixPath) { Remove-Item -Force $VsixPath }
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$Zip = [System.IO.Compression.ZipFile]::Open($VsixPath, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    Get-ChildItem -Path $ExtRoot -Recurse -File |
        Where-Object { $_.Extension -ne ".vsix" -and -not $_.FullName.StartsWith($ExtDist + [IO.Path]::DirectorySeparatorChar) } |
        ForEach-Object {
            $Rel = $_.FullName.Substring($ExtRoot.Length + 1).Replace('\', '/')
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($Zip, $_.FullName, $Rel) | Out-Null
        }
} finally {
    $Zip.Dispose()
}
Write-Host "Packaged: $VsixPath"

Write-Host "==> 4. Installing the extension into Antigravity IDE..."
if (Test-Path $IdeCli) {
    & $IdeCli --install-extension $VsixPath --force
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} else {
    Write-Warning "Antigravity IDE CLI not found at $IdeCli"
}

Write-Host "==> Done!"
Write-Host "  Antigravity: start it from Start Menu > Antigravity (MoonAGY)."
Write-Host "  Antigravity IDE: reload the window (Ctrl+Shift+P -> Developer: Reload Window) to open MoonAGY."
