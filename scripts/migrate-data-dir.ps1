# One-time move of umbr's data folder to ~/.umbr. The folder it was kept in
# before the app was renamed (~/.tayson, ~/.claude-cockpit or
# ~/.claude-multi-cockpit, the newest that exists) is moved there, and a
# junction is left at the old name so absolute paths stored inside the data
# keep working. umbr reads the old folder as it is if this is never run.
# Run from a plain PowerShell window with every claude and umbr process closed.
$ErrorActionPreference = 'Stop'
$new = Join-Path $env:USERPROFILE '.umbr'
$old = $null
foreach ($name in '.tayson', '.claude-cockpit', '.claude-multi-cockpit') {
    $candidate = Join-Path $env:USERPROFILE $name
    if ((Test-Path $candidate) -and -not (Get-Item $candidate -Force).LinkType) { $old = $candidate; break }
}

$running = Get-Process claude, umbr, umbr-dev, ub, umbr-gui -ErrorAction SilentlyContinue
if ($running) {
    $running | Format-Table Id, ProcessName | Out-String | Write-Host
    throw 'Close the processes above, then run this script again.'
}
if (-not $old) { throw 'Nothing to move: no folder from before the rename (or it is already a link).' }
if (Test-Path $new) { throw "$new already exists; merge or remove it first." }

# A same-volume rename: it either moves everything or fails without changes.
[System.IO.Directory]::Move($old, $new)
New-Item -ItemType Junction -Path $old -Target $new | Out-Null
Write-Host "Moved to $new (junction left at $old)."
