# Publish a new test build to friends, in one go:
#
#   powershell -File scripts\win\publish.ps1 [-Label "what changed"]
#   (or double-click "Publish build.cmd" in the repo)
#
# 1. builds the release, runs the tests, and checks every game address against the installed
#    ELDEN RING (scripts/port/check-source.cjs); any failure stops here, nothing is published;
# 2. signs it (target\...\unseamless_release.exe pack: the release key in this PC's key store);
# 3. pushes the four release files to the fork's `updates` branch as a single fresh commit
#    (force-pushed: the branch only ever holds the latest build, so the repo does not grow);
# 4. checks what GitHub now serves;
# 5. updates a copy of the previous friend install from GitHub, as a friend's launcher would, and
#    checks the result (the right build, and a launcher that still starts).
#
# Friends' launchers install it at their next start. dist\friend-<N>.zip is the first install for a
# new friend (it holds the co-op password: send it privately, never publish it).

param([string]$Label = '')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CARGO_CACHE_AUTO_CLEAN_FREQUENCY = 'never'
$utf8 = New-Object Text.UTF8Encoding($false)

function Step($text) { Write-Host "== $text" -ForegroundColor Cyan }
function Run($what, [scriptblock]$block) {
    & $block
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE); nothing was published" }
}

Step 'build'
Run 'the release build' { cargo build --offline --release }
Step 'tests'
Run 'the tests' { cargo test --offline --workspace --quiet }

Step 'game addresses'
$steam = (Get-ItemProperty 'HKCU:\Software\Valve\Steam').SteamPath -replace '/', '\'
$libraries = @($steam) + @(Select-String -Path (Join-Path $steam 'steamapps\libraryfolders.vdf') -Pattern '"path"\s+"([^"]+)"' |
    ForEach-Object { $_.Matches[0].Groups[1].Value -replace '\\\\', '\' })
$game = $libraries | ForEach-Object { Join-Path $_ 'steamapps\common\ELDEN RING\Game\eldenring.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $game) { throw 'ELDEN RING was not found in the Steam libraries' }
Run 'the address check' { node scripts\port\check-source.cjs $game | Out-Null }
Write-Host "every address checks out against $game"

Step 'sign'
$tool = Join-Path $root 'target\x86_64-pc-windows-msvc\release\unseamless_release.exe'
$packArgs = @('pack')
if ($Label) { $packArgs += @('--label', $Label) }
Run 'signing' { & $tool @packArgs }
$serial = (Get-Content (Join-Path $root 'dist\last-serial.txt')).Trim()
$release = Join-Path $root "dist\release-$serial"

Step "publish build $serial"
$branchDir = Join-Path $root 'dist\updates-branch'
if (-not (Test-Path $branchDir)) {
    Run 'making the updates work folder' { git worktree add --detach $branchDir HEAD --quiet }
}
Push-Location $branchDir
try {
    # A fresh single-commit branch each time: only the latest build is kept.
    Run 'preparing the branch' { git checkout --quiet --orphan "updates-$serial" }
    Run 'clearing the branch' { git rm -r -q -f --cached . }
    Get-ChildItem -Force | Where-Object { $_.Name -ne '.git' } | Remove-Item -Recurse -Force
    Copy-Item (Join-Path $release '*') .
    [IO.File]::WriteAllText((Join-Path $branchDir 'README.md'), "# Unseamless Co-op test builds`n`nThe signed build the standalone launcher installs (``update.toml`` lists the files; ``update.toml.sig`` is the release key's signature). This branch is overwritten by every publish. Source: the ``port-2.7.2.0`` branch.`n", $utf8)
    Run 'adding the files' { git add -A }
    $message = "Test build $serial`n`nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`n"
    $messageFile = Join-Path $env:TEMP "unseamless-publish-$serial.txt"
    [IO.File]::WriteAllText($messageFile, $message, $utf8)
    Run 'the commit' { git commit --quiet -F $messageFile }
    Remove-Item $messageFile
    Run 'the push' { git push --force --quiet origin "HEAD:refs/heads/updates" }
    # Leave the work folder detached so the temporary branch can go.
    Run 'tidying' { git checkout --quiet --detach }
    git branch -D "updates-$serial" --quiet 2>$null | Out-Null
} finally {
    Pop-Location
}

Step 'check what GitHub serves'
$want = (Get-FileHash (Join-Path $release 'update.toml') -Algorithm SHA256).Hash
$url = 'https://raw.githubusercontent.com/RealGrapeDev/unseamless-coop/updates/update.toml'
$served = $null
foreach ($try in 1..36) {
    try {
        $bytes = (Invoke-WebRequest -UseBasicParsing -Uri "$url" -Headers @{ 'Cache-Control' = 'no-cache' }).Content
        if ($bytes -is [string]) { $bytes = $utf8.GetBytes($bytes) }
        $sha = [Security.Cryptography.SHA256]::Create()
        $served = -join ($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('X2') })
        if ($served -eq $want) { break }
    } catch { }
    Start-Sleep -Seconds 10
}
if ($served -ne $want) {
    Write-Host "Pushed build $serial, but GitHub's cache still serves the previous one after 6 minutes." -ForegroundColor Yellow
    Write-Host "Friends get it once the cache catches up. The friend check below was skipped: run publish again later to re-check." -ForegroundColor Yellow
    Write-Host "First install for a new friend: $(Join-Path $root "dist\friend-$serial.zip")"
    exit 0
}
Write-Host "GitHub serves build $serial." -ForegroundColor Green

# 5. Install it the way a friend's launcher will: from the previous first-install zip (an older
#    launcher taking the update), with no log channel (nothing is posted). The update must land,
#    and the launcher that results must still pass its own start checks.
Step "friend check: update an existing install to build $serial"
$prior = Get-ChildItem (Join-Path $root 'dist') -Filter 'friend-*.zip' |
    Where-Object { $_.BaseName -match '^friend-(\d+)$' -and [int]$matches[1] -lt [int]$serial } |
    Sort-Object { [int]($_.BaseName -replace '\D', '') } | Select-Object -Last 1
$from = if ($prior) { $prior.FullName } else { Join-Path $root "dist\friend-$serial.zip" }
$check = Join-Path $env:TEMP "unseamless-friend-check-$serial"
if (Test-Path $check) { Remove-Item $check -Recurse -Force -Confirm:$false }
New-Item -ItemType Directory $check | Out-Null
try {
    & 'C:\Windows\System32\tar.exe' -x -f $from -C $check
    $friend = Join-Path $check 'Unseamless Co-op'
    Remove-Item (Join-Path $friend 'unseamless-coop\log_webhook.txt') -ErrorAction SilentlyContinue
    if (-not $prior) {
        # No older zip: make this one look older (a stale mod file, the previous serial).
        [IO.File]::WriteAllBytes((Join-Path $friend 'unseamless_coop.dll'), [byte[]](1..64))
        [IO.File]::WriteAllText((Join-Path $friend 'unseamless-coop\update-state.toml'), "serial = $([int]$serial - 1)`nlabel = `"check`"`n", $utf8)
    }
    $exe = Join-Path $friend 'unseamless_launcher.exe'
    Start-Process $exe -ArgumentList '--update-only' -Wait | Out-Null
    # A launcher that replaced itself hands over to the new one: let that finish too.
    foreach ($i in 1..60) {
        if (-not (Get-Process unseamless_launcher -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$check*" })) { break }
        Start-Sleep -Milliseconds 500
    }
    $state = Get-Content (Join-Path $friend 'unseamless-coop\update-state.toml') -Raw
    $problems = @()
    if ($state -notmatch "(?m)^serial = $serial\r?$") { $problems += "the install did not reach build $serial" }
    foreach ($name in 'unseamless_coop.dll', 'unseamless_launcher.exe') {
        if ((Get-FileHash (Join-Path $friend $name)).Hash -ne (Get-FileHash (Join-Path $release $name)).Hash) { $problems += "$name is not the published one" }
    }
    $p = Start-Process $exe -ArgumentList '--check' -Wait -PassThru
    if ($p.ExitCode -ne 0) { $problems += "the updated launcher fails its own start check" }
    if ($problems) {
        Write-Host "FRIEND CHECK FAILED for build ${serial}:" -ForegroundColor Red
        $problems | ForEach-Object { Write-Host "  - $_" -ForegroundColor Red }
        Write-Host "Launcher log of the check:" -ForegroundColor Red
        Get-Content (Join-Path $friend 'unseamless-coop\launcher.log') | ForEach-Object { Write-Host "    $_" }
        throw "build $serial is published but a friend's launcher would not take it properly: fix it and publish again (a newer build replaces it)"
    }
    Write-Host "friend check passed: an install from $(Split-Path $from -Leaf) updated itself to build $serial and starts." -ForegroundColor Green
} finally {
    # The check copy holds the co-op password: never leave it behind.
    Remove-Item $check -Recurse -Force -Confirm:$false -ErrorAction SilentlyContinue
}
Write-Host "Friends get build $serial at their next launcher start." -ForegroundColor Green
Write-Host "First install for a new friend: $(Join-Path $root "dist\friend-$serial.zip")"
