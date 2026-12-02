# Builds ptest and puts umbr's bundled console next to it, so the test uses the
# same pseudo-console as umbr's panes.
$ErrorActionPreference = 'Stop'
cargo build --release --manifest-path "$PSScriptRoot\Cargo.toml"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$out = "$PSScriptRoot\target\release"
Copy-Item "$PSScriptRoot\..\..\rust\vendor\conpty\conpty.dll", "$PSScriptRoot\..\..\rust\vendor\conpty\OpenConsole.exe" $out -Force
Write-Output "Built $out\ptest.exe"
