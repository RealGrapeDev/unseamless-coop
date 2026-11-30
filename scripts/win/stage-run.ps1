# Stage this fork's local test folder (run\) from the release build, without touching the game.
#
#   powershell -File scripts\win\stage-run.ps1
#
# run\ gets unseamless_coop.dll and unseamless_launcher.exe. A first-run config is written only if
# none exists (own save extension, generated co-op password, full logging, overlay off). The config
# is then checked with the mod's own parser, and the launcher is run with --check, which finds the
# game and checks its version but starts nothing. run\ is git-ignored: it holds the co-op password
# and logs.
#
# Build first:  cargo build --release
# Start a test: run\unseamless_launcher.exe   (only with the PC owner's go-ahead; see AGENTS.md)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
# No toolchain installs and no cleaning of the shared cargo cache as a side effect of this script.
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CARGO_CACHE_AUTO_CLEAN_FREQUENCY = 'never'

$release = Join-Path $root 'target\x86_64-pc-windows-msvc\release'
$run = Join-Path $root 'run'
foreach ($f in 'unseamless_coop.dll', 'unseamless_launcher.exe') {
    if (-not (Test-Path (Join-Path $release $f))) { throw "$f is not built: run 'cargo build --release' first" }
}
if (Get-Process eldenring -ErrorAction SilentlyContinue) { throw 'ELDEN RING is running: close it before restaging' }
if (Get-Process unseamless_launcher -ErrorAction SilentlyContinue) { throw 'a launcher from an earlier start is still open (its window or message box): close it before restaging' }

New-Item -ItemType Directory -Force (Join-Path $run 'unseamless-coop') | Out-Null
Copy-Item (Join-Path $release 'unseamless_coop.dll'), (Join-Path $release 'unseamless_launcher.exe') $run -Force
# This folder runs local builds: mark it as newer than any release, so its launcher never replaces
# them with a published build (the largest serial a TOML integer holds).
[IO.File]::WriteAllText((Join-Path $run 'unseamless-coop\update-state.toml'), "serial = 9223372036854775807`nlabel = `"local test build`"`n", (New-Object Text.UTF8Encoding($false)))
# The log channel (dist\discord-webhook.txt, private): this folder's sessions are sent too, as "Host".
$webhook = Join-Path $root 'dist\discord-webhook.txt'
if (Test-Path $webhook) {
    $link = (Get-Content $webhook | Where-Object { $_.Trim() } | Select-Object -First 1).Trim()
    [IO.File]::WriteAllText((Join-Path $run 'unseamless-coop\log_webhook.txt'), "$link`nHost`n", (New-Object Text.UTF8Encoding($false)))
}

$config = Join-Path $run 'unseamless-coop\unseamless_coop.toml'
if (-not (Test-Path $config)) {
    # The mod's own password alphabet (no look-alike characters).
    $alphabet = 'ABCDEFGHJKMNPQRSTUVWXYZ23456789'
    $bytes = New-Object byte[] 12
    [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $password = -join ($bytes | ForEach-Object { $alphabet[$_ % $alphabet.Length] })
    $text = @"
# First-run config of this fork's local test folder. Everything not listed keeps the mod's defaults.

[session]
# Generated for this test folder. Everyone in a co-op group uses the same one.
password = "$password"

[save]
# The mod's own save file (ER0000.uco). Never the normal save (sl2) or Seamless Co-op's (co2).
file_extension = "uco"

[debug]
# Full logging, so a test run leaves a complete record.
enabled = true
level = "debug"
# First check: without the in-game overlay.
overlay = false
"@
    # No BOM: the mod reads this as plain UTF-8 TOML.
    [IO.File]::WriteAllText($config, ($text -replace "`r`n", "`n"), (New-Object Text.UTF8Encoding($false)))
    Write-Host 'wrote a first-run config (password generated, not shown)'
} else {
    Write-Host 'kept the existing config'
}

& cargo run -q -p unseamless-core --example check_config -- $config
if ($LASTEXITCODE -ne 0) { throw 'the config would not be accepted by the mod' }

$check = Start-Process -FilePath (Join-Path $run 'unseamless_launcher.exe') -ArgumentList '--check' -Wait -PassThru
Get-Content (Join-Path $run 'unseamless-coop\launcher.log') -Tail 3
if ($check.ExitCode -ne 0) { throw 'the launcher check failed (see the log lines above)' }
Write-Host 'staged: run\ is ready. Nothing was started.'
