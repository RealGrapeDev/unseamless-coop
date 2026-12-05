# Stage this fork's local test folder (run\) from a build, without touching the game.
#
#   powershell -File scripts\win\stage-run.ps1
#   powershell -File scripts\win\stage-run.ps1 -From dist\release-18 -Manifest dist\release-18\update.toml -Label "build 18"
#
# Without arguments run\ gets unseamless_coop.dll and unseamless_launcher.exe of the local release
# build (-From, default target\x86_64-pc-windows-msvc\release). With -Manifest it gets every file a
# signed release description (update.toml) lists, taken from -From, and each file in run\ must then
# have the SHA-256 the description names: this is how publish.ps1 puts run\ on exactly the published
# build. Relative paths are taken from the repo root. -Label is the name written into run\'s update
# state and printed at the end.
#
# The local release build is NOT the published build, not even right after a publish: publish.ps1
# builds the release into its own folder (target\publish, from a cargo home outside the user profile)
# and leaves the plain target folder as the last plain build left it (no build number stamped, maybe
# older sources). So the call without arguments takes run\ off the published build, and a host on
# such a run\ plays friends on another build than theirs. When the DLL about to be staged is another
# file than the one the last published release lists (dist\last-published.txt, written by publish.ps1
# once its push is confirmed; dist\release-<N>\update.toml), this script says so in one line. A build
# that was signed but not published (dist\last-serial.txt counts it) is never named: no friend has it.
# To put run\ back on a release:
#   powershell -File scripts\win\stage-run.ps1 -From dist\release-<N> -Manifest dist\release-<N>\update.toml -Label "build <N>"
#
# A first-run config is written only if none exists (own save extension, generated co-op password,
# full logging, overlay off). The config is then checked with the mod's own parser, and the launcher
# is run with --check, which finds the game and checks its version but starts nothing. run\ is
# git-ignored: it holds the co-op password and logs.
#
# Build first:  cargo build --release
# Start a test: run\unseamless_launcher.exe   (only with the PC owner's go-ahead; see AGENTS.md)

param(
    [string]$From = 'target\x86_64-pc-windows-msvc\release',
    [string]$Manifest = '',
    [string]$Label = 'local test build'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
# No toolchain installs and no cleaning of the shared cargo cache as a side effect of this script.
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CARGO_CACHE_AUTO_CLEAN_FREQUENCY = 'never'

# The files a release description lists: one object per [[file]] table, with its name and sha256.
function Read-ManifestFiles($path) {
    $entries = @()
    $current = $null
    foreach ($line in [IO.File]::ReadAllLines($path)) {
        if ($line -eq '[[file]]') {
            if ($current) { $entries += $current }
            $current = [pscustomobject]@{ name = $null; sha256 = $null }
        } elseif ($line.StartsWith('[')) {
            if ($current) { $entries += $current }
            $current = $null
        } elseif ($current) {
            if ($line -match '^name = "(.+)"$') { $current.name = $Matches[1] }
            elseif ($line -match '^sha256 = "([0-9a-f]{64})"$') { $current.sha256 = $Matches[1] }
        }
    }
    if ($current) { $entries += $current }
    $file = Split-Path $path -Leaf
    if ($entries.Count -eq 0) { throw "$file lists no files" }
    foreach ($entry in $entries) {
        if (-not $entry.name -or -not $entry.sha256) { throw "$file has a [[file]] entry without a name and a sha256" }
    }
    return $entries
}
function Sha256Of($path) { (Get-FileHash $path -Algorithm SHA256).Hash.ToLower() }
# The number of the last published release under $repo when $dll is another file than the
# unseamless_coop.dll that release's description lists; $null when it is the same file, when there is
# no release, or when anything about it cannot be read (this only decides whether a note is printed:
# it must never stop a staging). Reads only. The number is dist\last-published.txt (publish.ps1 writes
# it once the push is confirmed). dist\last-serial.txt is read only while that file does not exist
# yet (no publish since it was introduced): it also counts a build that was signed but not published,
# and "go back to" such a build would put run\ on one no friend can get.
function Get-ReleaseLeftBehind($repo, $dll) {
    try {
        $serialFile = Join-Path $repo 'dist\last-published.txt'
        if (-not (Test-Path $serialFile -PathType Leaf)) { $serialFile = Join-Path $repo 'dist\last-serial.txt' }
        if (-not (Test-Path $serialFile -PathType Leaf)) { return $null }
        $number = "$(Get-Content $serialFile -Raw)".Trim()
        if ($number -notmatch '^[0-9]+$') { return $null }
        $description = Join-Path $repo "dist\release-$number\update.toml"
        if (-not (Test-Path $description -PathType Leaf)) { return $null }
        $listed = @(Read-ManifestFiles $description | Where-Object { $_.name -eq 'unseamless_coop.dll' })
        if ($listed.Count -eq 0) { return $null }
        if ((Sha256Of $dll) -eq $listed[0].sha256) { return $null }
        return $number
    } catch {
        return $null
    }
}

$release =if ([IO.Path]::IsPathRooted($From)) { $From } else { Join-Path $root $From }
$run = Join-Path $root 'run'
$listed = @()
if ($Manifest) {
    $manifestPath = if ([IO.Path]::IsPathRooted($Manifest)) { $Manifest } else { Join-Path $root $Manifest }
    if (-not (Test-Path $manifestPath -PathType Leaf)) { throw "the release description $Manifest was not found" }
    $listed = @(Read-ManifestFiles $manifestPath)
    $names = @($listed | ForEach-Object { $_.name -replace '/', '\' })
    foreach ($name in $names) {
        if (-not (Test-Path (Join-Path $release $name) -PathType Leaf)) { throw "$name is listed in $(Split-Path $manifestPath -Leaf) but is not in $From" }
    }
} else {
    $names = @('unseamless_coop.dll', 'unseamless_launcher.exe')
    foreach ($name in $names) {
        if (-not (Test-Path (Join-Path $release $name) -PathType Leaf)) { throw "$name is not built in ${From}: run 'cargo build --release' first" }
    }
}
if (Get-Process eldenring -ErrorAction SilentlyContinue) { throw 'ELDEN RING is running: close it before restaging' }
if (Get-Process unseamless_launcher -ErrorAction SilentlyContinue) { throw 'a launcher from an earlier start is still open (its window or message box): close it before restaging' }

New-Item -ItemType Directory -Force (Join-Path $run 'unseamless-coop') | Out-Null
foreach ($name in $names) {
    $target = Join-Path $run $name
    New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
    Copy-Item (Join-Path $release $name) $target -Force
}
# Staged without a release description: say so when this is not the build friends have (see the header).
$leftBehind = $null
if (-not $Manifest) {
    $leftBehind = Get-ReleaseLeftBehind $root (Join-Path $run 'unseamless_coop.dll')
    if ($leftBehind) {
        Write-Host "note: run\ now holds another build than the last published release, build $leftBehind (not the unseamless_coop.dll that dist\release-$leftBehind\update.toml lists; publish.ps1 builds into target\publish, the plain target folder is a separate build). A host on it plays friends on a different build. To go back: scripts\win\stage-run.ps1 -From dist\release-$leftBehind -Manifest dist\release-$leftBehind\update.toml -Label `"build $leftBehind`"" -ForegroundColor Yellow
    }
}
# What landed in run\ must be what the release description signs, byte for byte.
foreach ($entry in $listed) {
    $name = $entry.name -replace '/', '\'
    if ((Sha256Of (Join-Path $run $name)) -ne $entry.sha256) { throw "run\$name is not the file $(Split-Path $manifestPath -Leaf) lists (another SHA-256)" }
}
# This folder runs local builds: mark it as newer than any release, so its launcher never replaces
# them with a published build (the largest serial a TOML integer holds). An update there would also
# put the friends' join settings into the host's config.
$labelText = $Label -replace '\\', '\\' -replace '"', '\"'
[IO.File]::WriteAllText((Join-Path $run 'unseamless-coop\update-state.toml'), "serial = 9223372036854775807`nlabel = `"$labelText`"`n", (New-Object Text.UTF8Encoding($false)))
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

& cargo run -q --offline -p unseamless-core --example check_config -- $config
if ($LASTEXITCODE -ne 0) { throw 'the config would not be accepted by the mod' }

$check = Start-Process -FilePath (Join-Path $run 'unseamless_launcher.exe') -ArgumentList '--check' -Wait -PassThru
Get-Content (Join-Path $run 'unseamless-coop\launcher.log') -Tail 3
if ($check.ExitCode -ne 0) { throw 'the launcher check failed (see the log lines above)' }
# The same 16 characters the DLL prints in its log as dll_sha256=.
$dll16 = (Sha256Of (Join-Path $run 'unseamless_coop.dll')).Substring(0, 16)
if ($Manifest) {
    Write-Host "staged: run\ is on $Label (dll sha256 $dll16, verified against $(Split-Path $manifestPath -Leaf)). Nothing was started."
} elseif ($leftBehind) {
    Write-Host "staged: run\ is on $Label (dll sha256 $dll16; NOT the last published release, build ${leftBehind}: see the note above). Nothing was started."
} else {
    Write-Host "staged: run\ is on $Label (dll sha256 $dll16). Nothing was started."
}
