# Dot-sourced by notify*.ps1 — reads umbr's own settings.json so the
# Notifications setting in umbr-dev's Settings screen actually controls
# these hook scripts too. Missing file or missing key both default to
# "toast", matching Settings' Rust-side NotifyMode::default().
function Get-NotifySettings {
    # Where umbr keeps its data: .umbr, or the folder it was kept in before the rename.
    $root = $null
    foreach ($name in '.umbr', '.tayson', '.claude-cockpit', '.claude-multi-cockpit') {
        $candidate = Join-Path $env:USERPROFILE $name
        if (Test-Path $candidate) { $root = $candidate; break }
    }
    if (-not $root) { $root = Join-Path $env:USERPROFILE '.umbr' }
    $path = Join-Path $root 'settings.json'
    $mode = 'toast'
    try {
        $s = Get-Content $path -Raw | ConvertFrom-Json
        if ($s.notify_mode) { $mode = $s.notify_mode }
    } catch {}
    [PSCustomObject]@{ Toast = ($mode -eq 'toast'); Terminal = ($mode -eq 'terminal') }
}
