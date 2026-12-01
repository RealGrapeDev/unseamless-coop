# Stage the second player's local test folder (run-p2\) for a two-player test on ONE PC:
#
#   powershell -File scripts\win\stage-run-p2.ps1
#
# The second Steam account runs in the Sandboxie-Plus box "UcoP2" (G:\AI-Projects\Tools\Sandboxie-Plus,
# see TOOLS.md), so its Steam, its game process and its saves are separate from the first player's.
# run-p2\ gets the same DLL and launcher as run\ (stage run\ first), a config with run\'s co-op
# password and auto_session = "join", and "Start P2.cmd", which starts the launcher inside the box
# with --second-copy. The box writes run-p2\ straight through (OpenFilePath), so the logs land here.
# Nothing is started. run-p2\ is git-ignored: it holds the co-op password and logs.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CARGO_CACHE_AUTO_CLEAN_FREQUENCY = 'never'
$utf8 = New-Object Text.UTF8Encoding($false)

$sandboxie = 'G:\AI-Projects\Tools\Sandboxie-Plus'
$box = 'UcoP2'
$run = Join-Path $root 'run'
$p2 = Join-Path $root 'run-p2'
foreach ($f in 'unseamless_coop.dll', 'unseamless_launcher.exe', 'unseamless-coop\unseamless_coop.toml') {
    if (-not (Test-Path (Join-Path $run $f))) { throw "run\$f is missing: stage run\ first (scripts\win\stage-run.ps1)" }
}
if (-not (Test-Path (Join-Path $sandboxie 'Start.exe'))) { throw "Sandboxie-Plus is not installed at $sandboxie" }
if (Get-Process unseamless_launcher -ErrorAction SilentlyContinue) { throw 'a launcher is still open: close it before restaging' }

New-Item -ItemType Directory -Force (Join-Path $p2 'unseamless-coop') | Out-Null
Copy-Item (Join-Path $run 'unseamless_coop.dll'), (Join-Path $run 'unseamless_launcher.exe') $p2 -Force
[IO.File]::WriteAllText((Join-Path $p2 'unseamless-coop\update-state.toml'), "serial = 9223372036854775807`nlabel = `"local test build`"`n", $utf8)

# The same group password as run\ (the two must match to find each other); not shown.
$hostConfig = Get-Content (Join-Path $run 'unseamless-coop\unseamless_coop.toml') -Raw
if ($hostConfig -notmatch '(?m)^\s*password\s*=\s*"([^"]+)"') { throw 'run\ has no co-op password' }
$password = $matches[1]
$config = Join-Path $p2 'unseamless-coop\unseamless_coop.toml'
$text = @"
# The second player's local test folder (staged by scripts\win\stage-run-p2.ps1; rewritten each time).

[session]
password = "$password"

[save]
# The mod's own save file (ER0000.uco), in the second account's own save folder inside the box.
file_extension = "uco"

[debug]
enabled = true
level = "debug"
overlay = false
# On here: the sandboxed second game has ended in heap corruption (0xc0000374) at quit twice.
heap_check = true
auto_session = "join"
forward_to_host = true

[debug.probes]
snapshot_secs = 30
"@
[IO.File]::WriteAllText($config, ($text -replace "`r`n", "`n"), $utf8)
& cargo run -q -p unseamless-core --example check_config -- $config
if ($LASTEXITCODE -ne 0) { throw 'the config would not be accepted by the mod' }

# Box settings: writes to run-p2\ go to the real folder (logs readable from outside the box).
& (Join-Path $sandboxie 'SbieIni.exe') set $box OpenFilePath "$p2\*"
& (Join-Path $sandboxie 'Start.exe') /reload

$start = @"
@echo off
rem Start the second player's game inside the Sandboxie box $box (its Steam must be running there).
"$sandboxie\Start.exe" /box:$box "%~dp0unseamless_launcher.exe" --second-copy
"@
[IO.File]::WriteAllText((Join-Path $p2 'Start P2.cmd'), ($start -replace "`n", "`r`n"), $utf8)

$check = Start-Process -FilePath (Join-Path $p2 'unseamless_launcher.exe') -ArgumentList '--check' -Wait -PassThru
Get-Content (Join-Path $p2 'unseamless-coop\launcher.log') -Tail 2
if ($check.ExitCode -ne 0) { throw 'the launcher check failed (see the log lines above)' }
Write-Host 'staged: run-p2\ is ready. Nothing was started.'
