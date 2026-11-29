# Builds the desktop app's installer, installs it for this user, and opens the
# app again. Tayson is closed while it installs: its panes stop, and on
# opening it offers to restore them, each agent continuing its session.
#
#   powershell -ExecutionPolicy Bypass -File scripts\install-desktop.ps1
#   ... -SkipBuild    to install the installer built last time
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$gui = Join-Path $PSScriptRoot '..\gui' | Resolve-Path

if (-not $SkipBuild) {
    Push-Location $gui
    try {
        cargo tauri build
        if ($LASTEXITCODE) { throw "The build failed (exit $LASTEXITCODE)." }
    } finally { Pop-Location }
}

$setup = Get-ChildItem (Join-Path $gui 'src-tauri\target\release\bundle\nsis') -Filter '*-setup.exe' |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $setup) { throw 'No installer found: build it first (run without -SkipBuild).' }

# Silent: it closes a running Tayson itself, then installs over it.
Write-Host "Installing $($setup.Name)..."
$run = Start-Process -FilePath $setup.FullName -ArgumentList '/S' -PassThru -Wait
if ($run.ExitCode) { throw "The installer failed (exit $($run.ExitCode))." }

# Opened through Explorer, so the app gets the person's own environment and
# not this shell's (a NO_COLOR here would take the colour out of every pane).
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Tayson.lnk'
if (Test-Path $shortcut) {
    & explorer.exe $shortcut
    Write-Host 'Installed and opened Tayson.'
} else {
    Write-Host "Installed. Open Tayson from the Start menu."
}
