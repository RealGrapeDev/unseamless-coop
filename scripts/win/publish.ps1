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
# 4. checks what GitHub now serves.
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
foreach ($try in 1..12) {
    try {
        $bytes = (Invoke-WebRequest -UseBasicParsing -Uri "$url" -Headers @{ 'Cache-Control' = 'no-cache' }).Content
        if ($bytes -is [string]) { $bytes = $utf8.GetBytes($bytes) }
        $sha = [Security.Cryptography.SHA256]::Create()
        $served = -join ($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('X2') })
        if ($served -eq $want) { break }
    } catch { }
    Start-Sleep -Seconds 10
}
if ($served -eq $want) {
    Write-Host "GitHub serves build $serial. Friends get it at their next launcher start." -ForegroundColor Green
} else {
    Write-Host "Pushed build $serial; GitHub's cache still serves the previous one (it catches up within a few minutes)." -ForegroundColor Yellow
}
Write-Host "First install for a new friend: $(Join-Path $root "dist\friend-$serial.zip")"
