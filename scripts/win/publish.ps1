# Publish a new test build to friends, in one go:
#
#   powershell -File scripts\win\publish.ps1 [-Label "what changed"] [-CargoHome <folder>] [-AllowDirty]
#   (or double-click "Publish build.cmd" in the repo)
#
#  1. stops at once if ELDEN RING is running, and if a launcher is still open after 90 s (a launcher
#     outlives its game by some seconds while it sends that session's logs: that is waited for);
#     and stops when what the build is made of has uncommitted changes (`git status --porcelain
#     --untracked-files=all` over crates\, scripts\, the workspace's Cargo files, rust-toolchain.toml,
#     .cargo\ and "Publish build.cmd" not empty; docs\ and other notes do not count), naming the
#     files: a published build is always a committed one (docs/plans/2026-12-07b/
#     04-session-side-fixes.md item 5; build 22 was published from a "-dirty" tree). -AllowDirty
#     publishes anyway and says so in the release description's label;
#  2. takes the next build number (dist\last-serial.txt + 1);
#  3. builds the release with that number stamped into the mod (UNSEAMLESS_RELEASE_SERIAL, set only
#     around this one build), from a cargo home OUTSIDE the user profile and into its own target
#     folder (target\publish). A built file names the source files of every crate in it (panic
#     messages, C++ asserts), so a build from %USERPROFILE%\.cargo carries the builder's Windows
#     user name: the registry and git checkouts are mirrored to target\publish-cargo-home (or to
#     -CargoHome) first, nothing is downloaded, and the plain build in target\ is left alone
#     (docs/plans/2026-12-04/03-log-privacy.md). The mirror folder's path may have at most 110
#     characters (the git checkouts in it lie deep; a longer one is refused before anything is
#     copied). The published files therefore exist only in target\publish and dist\release-<N>:
#     the plain target folder is NOT the published build, and a bare stage-run.ps1 afterwards takes
#     run\ off it (stage-run.ps1 says so when it does);
#  4. runs the tests and checks every game address against the installed ELDEN RING
#     (scripts/port/check-source.cjs); any failure stops here, nothing is published;
#  5. signs it (target\publish\...\unseamless_release.exe pack: the release key in this PC's key
#     store; it refuses a mod file that is not stamped with this build number, refuses a file that
#     still holds a user profile path (the release gate), builds THIRD-PARTY-NOTICES.txt and checks
#     the settings friends get);
#  6. saves run\'s current build files to %TEMP%;
#  7. puts run\ on the signed build (stage-run.ps1 -Manifest: every file hash-checked, the launcher
#     run with --check), then pushes the release files to the fork's `updates` branch as a single
#     fresh commit (force-pushed: the branch only ever holds the latest build, so the repo does not
#     grow), after checking that git stored exactly the signed bytes. If anything fails before the
#     push is confirmed, or the script is stopped there with Ctrl+C, run\ is put back on what it had,
#     hash-checked, and nothing is published. A confirmed push writes the build number to
#     dist\last-published.txt (dist\last-serial.txt also counts a build that was signed but not
#     published; stage-run.ps1 names the published one);
#  8. says which build run\ is on;
#  9. checks what GitHub now serves;
# 10. updates a copy of the previous friend install from GitHub, as a friend's launcher would, and
#     checks the result (every published file, and a launcher that still starts). Skipped, not
#     failed, when the game was started meanwhile.
#
# Friends' launchers install it at their next start. dist\friend-<N>.zip is the first install for a
# new friend (it holds the co-op password: send it privately, never publish it).

param([string]$Label = '', [string]$CargoHome = '', [switch]$AllowDirty)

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
# The files a release description lists: one object per [[file]] table, with its name and sha256.
# (Repeated in stage-run.ps1: the two scripts stay usable on their own.)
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
# The SHA-256 of a file, or 'absent'.
function StateOf($path) { if (Test-Path $path -PathType Leaf) { Sha256Of $path } else { 'absent' } }
# A launcher outlives its game by some seconds: it sends that session's logs, with no window to close.
# So a launcher without a game is waited for (up to 90 s) before it counts as "still open".
function Stop-IfRunning($tail) {
    if (Get-Process eldenring -ErrorAction SilentlyContinue) { throw "ELDEN RING is running: close it first; $tail" }
    $told = $false
    foreach ($second in 1..90) {
        if (-not (Get-Process unseamless_launcher -ErrorAction SilentlyContinue)) { break }
        if (-not $told) {
            Write-Host 'a launcher is still running (it may be sending the last session''s logs): waiting up to 90 s for it to end' -ForegroundColor Yellow
            $told = $true
        }
        Start-Sleep -Seconds 1
    }
    # The game may have been started from that launcher meanwhile.
    if (Get-Process eldenring -ErrorAction SilentlyContinue) { throw "ELDEN RING is running: close it first; $tail" }
    if (Get-Process unseamless_launcher -ErrorAction SilentlyContinue) {
        throw "a launcher is still open after 90 s (its window or message box, or it is still sending the last session's logs): close it, or wait until it is gone; $tail"
    }
}

# 1. Nothing is built next to a running game or an open launcher.
Step 'guards'
Stop-IfRunning 'nothing was built or published'
#    Only a committed tree is published (the build id would read "-dirty" and no commit would hold its sources).
#    The check covers what the build is made of (every crate cargo builds here, the scripts it runs and includes, the
#    workspace files): a change under docs\ cannot change a published file and does not stop a publish.
$buildInputs = @('crates', 'scripts', 'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', '.cargo', 'Publish build.cmd')
$changed = @(& git -C $root status --porcelain --untracked-files=all -- @buildInputs)
if ($LASTEXITCODE -ne 0) { throw 'git status failed; nothing was built or published' }
if ($changed.Count -gt 0) {
    $names = ($changed | ForEach-Object { $_.Substring([Math]::Min(3, $_.Length)) }) -join ', '
    if (-not $AllowDirty) {
        throw "publish.ps1: the working tree has uncommitted changes: $names; commit first or pass -AllowDirty"
    }
    Write-Host "publish.ps1: publishing with uncommitted changes (-AllowDirty): $names" -ForegroundColor Yellow
    $Label = if ($Label) { "$Label (built from uncommitted changes)" } else { 'built from uncommitted changes' }
}

# 2. The build number this publish makes.
$serialFile = Join-Path $root 'dist\last-serial.txt'
$last = 0L
if (Test-Path $serialFile) { $last = [long](Get-Content $serialFile -Raw).Trim() }
$serial = $last + 1
#    The last build whose push was confirmed (written in step 7). last-serial.txt is not that: signing
#    raises it, and a publish that fails after signing leaves it on a build no friend can get. Before
#    this file existed every signed build was also pushed, so a first run takes the number of before.
$publishedFile = Join-Path $root 'dist\last-published.txt'
if (-not (Test-Path $publishedFile) -and $last -gt 0) { [IO.File]::WriteAllText($publishedFile, "$last`n", $utf8) }

# 3. A cargo home outside the user profile for the published build. rustc and the C++ compiler put the
#    source paths of every crate into the built files, so a build from %USERPROFILE%\.cargo names the
#    builder. The crates are the same: the registry and the git checkouts are mirrored, nothing is
#    downloaded; bin, credentials.toml and config.toml are not copied.
Step 'neutral cargo home'
if (-not $env:USERPROFILE) { throw 'USERPROFILE is not set; nothing was built or published' }
# A full path with a trailing backslash, so "lies under" is a plain prefix test.
function Get-FolderPath($path) {
    if (-not [IO.Path]::IsPathRooted($path)) { $path = Join-Path $root $path }
    $full = [IO.Path]::GetFullPath($path)
    if (-not $full.EndsWith('\')) { $full += '\' }
    return $full
}
function Test-Under($path, $folder) {
    return (Get-FolderPath $path).StartsWith((Get-FolderPath $folder), [StringComparison]::OrdinalIgnoreCase)
}
$homeSrc = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
if (-not (Test-Under $homeSrc $env:USERPROFILE)) {
    $neutral = $homeSrc
    Write-Host 'the cargo home already lies outside the user profile: no mirror is needed'
} else {
    $neutral = if ($CargoHome) { $CargoHome } else { Join-Path $root 'target\publish-cargo-home' }
    $neutral = (Get-FolderPath $neutral).TrimEnd('\')
    if (Test-Under $neutral $env:USERPROFILE) {
        throw 'the publish cargo home must be outside your user profile: pass -CargoHome <folder>; nothing was built or published'
    }
    # cargo opens and walks the mirrored git checkouts, whose files lie deep. Measured on 2026-12-04 with
    # scratch mirrors: a mirror folder path of about 117 characters is the longest that still builds;
    # past that the build stops with "failed to load source for dependency ... path too long", which
    # reads like a crate missing from the offline cache. So a path that long is refused here, before
    # about 650 MB are copied (the default, <repo>\target\publish-cargo-home, grows with the repo's path).
    $neutralMax = 110
    if ($neutral.Length -gt $neutralMax) {
        throw "the publish cargo home path is too long for the git checkouts ($($neutral.Length) characters, at most $neutralMax): pass a shorter -CargoHome; nothing was built or published"
    }
    # The mirror folder is this script's alone: robocopy /MIR deletes whatever the source does not have.
    $marker = Join-Path $neutral '.unseamless-publish-mirror'
    if ((Test-Path -LiteralPath $neutral) -and @(Get-ChildItem -LiteralPath $neutral -Force).Count -gt 0 -and -not (Test-Path -LiteralPath $marker -PathType Leaf)) {
        throw "$neutral holds other files and is not a publish mirror: pass a new or empty folder to -CargoHome; nothing was built or published"
    }
    New-Item -ItemType Directory -Force $neutral | Out-Null
    [IO.File]::WriteAllText($marker, "unseamless-coop publish mirror of the cargo registry and git checkouts (scripts\win\publish.ps1); safe to delete`n", $utf8)
    foreach ($part in 'registry', 'git') {
        $source = Join-Path $homeSrc $part
        if (-not (Test-Path -LiteralPath $source -PathType Container)) { continue }
        robocopy $source (Join-Path $neutral $part) /MIR /R:1 /W:1 /NFL /NDL /NJH /NJS /NP | Out-Null
        # robocopy answers 1-7 for success (files copied, extra files removed); 8 and up is a failure.
        if ($LASTEXITCODE -ge 8) { throw "mirroring $part failed (robocopy exit code $LASTEXITCODE); nothing was built or published" }
        $global:LASTEXITCODE = 0
    }
    Write-Host "the cargo registry and git checkouts are mirrored to $neutral"
}

#    The release build, stamped with that number, from that cargo home, into its own target folder
#    (so a publish and a plain build do not rebuild each other's files). Both variables are set only
#    here: the tests and everything after run without them, with the usual cargo home and target\.
Step "build (release $serial)"
$env:UNSEAMLESS_RELEASE_SERIAL = "$serial"
$hadCargoHome = Test-Path Env:CARGO_HOME
$oldCargoHome = $env:CARGO_HOME
$env:CARGO_HOME = $neutral
try {
    Run 'the release build' { cargo build --offline --release --target-dir target\publish }
} finally {
    Remove-Item Env:UNSEAMLESS_RELEASE_SERIAL -ErrorAction SilentlyContinue
    if ($hadCargoHome) { $env:CARGO_HOME = $oldCargoHome } else { Remove-Item Env:CARGO_HOME -ErrorAction SilentlyContinue }
}

# 4.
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

# 5.
Step 'sign'
$tool = Join-Path $root 'target\publish\x86_64-pc-windows-msvc\release\unseamless_release.exe'
$packArgs = @('pack')
if ($Label) { $packArgs += @('--label', $Label) }
Run 'signing' { & $tool @packArgs }
$signed = (Get-Content $serialFile -Raw).Trim()
if ($signed -ne "$serial") { throw "signing made build $signed, not build $serial (dist\last-serial.txt changed meanwhile); nothing was published" }
$release = Join-Path $root "dist\release-$serial"
$files = @(Read-ManifestFiles (Join-Path $release 'update.toml'))

# 6. Save what run\ holds now (the build files and the update state only: no config, no log channel),
#    so it can be put back if the publish fails.
Step 'save run\'
$run = Join-Path $root 'run'
$backup = Join-Path $env:TEMP "unseamless-run-backup-$serial"
if (Test-Path $backup) { Remove-Item $backup -Recurse -Force -Confirm:$false }
New-Item -ItemType Directory $backup | Out-Null
$stateName = 'unseamless-coop\update-state.toml'
$savedNames = @($files | ForEach-Object { $_.name -replace '/', '\' }) + @($stateName)
$saved = @{}
foreach ($name in $savedNames) {
    $source = Join-Path $run $name
    $saved[$name] = StateOf $source
    if ($saved[$name] -ne 'absent') {
        $target = Join-Path $backup $name
        New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
        Copy-Item $source $target -Force
    }
}
$oldLabel = 'no earlier build'
if ($saved[$stateName] -ne 'absent' -and (Get-Content (Join-Path $backup $stateName) -Raw) -match '(?m)^label = "(.*)"\r?$') { $oldLabel = $Matches[1] }

# 7. Stage run\ on the signed build, then push. One try: whatever fails before the push is confirmed
#    puts run\ back. The put-back is in the finally block, not in a catch: Ctrl+C runs no catch block,
#    and a run stopped between the staging and the push would leave run\ on a build that is not
#    published, without a word.
$branchDir = Join-Path $root 'dist\updates-branch'
$inBranch = $false
$pushConfirmed = $false
try {
    Stop-IfRunning "build $serial was signed but NOT published"
    Step "stage run\ on build $serial"
    & (Join-Path $PSScriptRoot 'stage-run.ps1') -From "dist\release-$serial" -Manifest "dist\release-$serial\update.toml" -Label "build $serial"

    Step "publish build $serial"
    if (-not (Test-Path $branchDir)) {
        Run 'making the updates work folder' { git worktree add --detach $branchDir HEAD --quiet }
    }
    Push-Location $branchDir
    $inBranch = $true
    # A fresh single-commit branch each time: only the latest build is kept.
    Run 'preparing the branch' { git checkout --quiet --orphan "updates-$serial" }
    Run 'clearing the branch' { git rm -r -q -f --cached . }
    Get-ChildItem -Force | Where-Object { $_.Name -ne '.git' } | Remove-Item -Recurse -Force
    Copy-Item (Join-Path $release '*') . -Recurse
    # No line-ending conversion on this branch: a text file must be stored, and served, with exactly
    # the bytes the release description signs.
    [IO.File]::WriteAllText((Join-Path $branchDir '.gitattributes'), "* -text`n", $utf8)
    [IO.File]::WriteAllText((Join-Path $branchDir 'README.md'), "# Unseamless Co-op test builds`n`nThe signed build the standalone launcher installs (``update.toml`` lists the files; ``update.toml.sig`` is the release key's signature). This branch is overwritten by every publish. Source: the ``port-2.7.2.0`` branch.`n", $utf8)
    Run 'adding the files' { git add -A }
    $message = "Test build $serial`n`nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`n"
    $messageFile = Join-Path $env:TEMP "unseamless-publish-$serial.txt"
    [IO.File]::WriteAllText($messageFile, $message, $utf8)
    Run 'the commit' { git commit --quiet -F $messageFile }
    Remove-Item $messageFile
    # What git stored must be the signed bytes, file by file.
    foreach ($name in (@($files | ForEach-Object { $_.name }) + @('update.toml', 'update.toml.sig'))) {
        $stored = (& git rev-parse "HEAD:$name")
        if ($LASTEXITCODE -ne 0) { throw "$name is not in the commit that would be pushed" }
        $wanted = (& git hash-object --no-filters -- (Join-Path $release ($name -replace '/', '\')))
        if ($LASTEXITCODE -ne 0 -or "$stored".Trim() -ne "$wanted".Trim()) { throw "$name would be served with other bytes than the signed ones" }
    }
    Run 'the push' { git push --force --quiet origin "HEAD:refs/heads/updates" }
    $pushConfirmed = $true
    # Best effort: a note that cannot be written must not look like a failed publish.
    try { [IO.File]::WriteAllText($publishedFile, "$serial`n", $utf8) } catch {
        Write-Host "could not write dist\last-published.txt (stage-run.ps1 will name an older build as the last release)" -ForegroundColor Yellow
    }
} finally {
    if (-not $pushConfirmed) {
        # A failure (it is thrown on after this block) or Ctrl+C before the push was confirmed.
        # Put run\ back: copy only what differs from what was saved (a guard that stopped the staging before
        # anything was copied must not try to overwrite a file the game holds open), then check every file.
        try {
            $copied = 0
            $stuck = @()
            foreach ($name in $savedNames) {
                $path = Join-Path $run $name
                if ((StateOf $path) -eq $saved[$name]) { continue }
                try {
                    if ($saved[$name] -eq 'absent') { Remove-Item $path -Force } else { Copy-Item (Join-Path $backup $name) $path -Force }
                    $copied++
                } catch {
                    $stuck += $name
                }
            }
            foreach ($name in $savedNames) {
                if ((StateOf (Join-Path $run $name)) -ne $saved[$name] -and $stuck -notcontains $name) { $stuck += $name }
            }
            if ($stuck) {
                Write-Host "run\ could NOT be put back: it holds build $serial, which is not published. Close the game and publish again." -ForegroundColor Red
                Write-Host "(not put back: $($stuck -join ', '); the saved files are kept in $backup)" -ForegroundColor Red
            } else {
                if ($copied -eq 0) {
                    Write-Host "run\ was not changed (still on $oldLabel); build $serial was signed but NOT published" -ForegroundColor Yellow
                } else {
                    Write-Host "run\ was put back on $oldLabel (verified); build $serial was signed but NOT published" -ForegroundColor Yellow
                }
                Remove-Item $backup -Recurse -Force -Confirm:$false -ErrorAction SilentlyContinue
            }
        } catch {
            # The put-back itself broke (a file that cannot be read): say so, and let the first failure be the one reported.
            Write-Host "run\ could NOT be checked or put back ($($_.Exception.Message)): it may hold build $serial, which is not published. The saved files are kept in $backup; publish again." -ForegroundColor Red
        }
    }
    if ($inBranch) { Pop-Location }
    # Leave the work folder detached so the temporary branch can go. Best effort: a tidy-up error after a
    # confirmed push must not look like a failed publish.
    try { & git -C $branchDir checkout --quiet --detach 2>$null | Out-Null } catch { }
    try { & git -C $branchDir branch -D "updates-$serial" --quiet 2>$null | Out-Null } catch { }
}

# 8. The push is confirmed: nothing is put back from here on.
$dllWanted = ($files | Where-Object { $_.name -eq 'unseamless_coop.dll' } | Select-Object -First 1).sha256
$dllNow = StateOf (Join-Path $run 'unseamless_coop.dll')
if ($dllNow -ne $dllWanted) {
    throw "build $serial is published, but run\unseamless_coop.dll is no longer the published file: close the game and run scripts\win\stage-run.ps1 -From dist\release-$serial -Manifest dist\release-$serial\update.toml -Label `"build $serial`""
}
$runLine = "run\ is on build $serial (dll sha256 $($dllNow.Substring(0, 16)), the published file). Starting the game now only skips the friend check below."
Write-Host $runLine -ForegroundColor Green
Remove-Item $backup -Recurse -Force -Confirm:$false -ErrorAction SilentlyContinue

# 9.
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
    Write-Host $runLine -ForegroundColor Green
    Write-Host "First install for a new friend: $(Join-Path $root "dist\friend-$serial.zip")"
    exit 0
}
Write-Host "GitHub serves build $serial." -ForegroundColor Green

# 10. Install it the way a friend's launcher will: from the previous first-install zip (an older
#     launcher taking the update), with no log channel (nothing is posted). The update must land,
#     and the launcher that results must still pass its own start checks.
Step "friend check: update an existing install to build $serial"
$notRun = 'friend check not run: the game is running (a launcher will not update next to a running game)'
if (Get-Process eldenring -ErrorAction SilentlyContinue) {
    Write-Host $notRun -ForegroundColor Yellow
} else {
    $prior = Get-ChildItem (Join-Path $root 'dist') -Filter 'friend-*.zip' |
        Where-Object { $_.BaseName -match '^friend-(\d+)$' -and [long]$matches[1] -lt $serial } |
        Sort-Object { [long]($_.BaseName -replace '\D', '') } | Select-Object -Last 1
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
            [IO.File]::WriteAllText((Join-Path $friend 'unseamless-coop\update-state.toml'), "serial = $($serial - 1)`nlabel = `"check`"`n", $utf8)
        }
        $exe = Join-Path $friend 'unseamless_launcher.exe'
        # At most 3 minutes: a launcher that ends in a message box must not hold the publish for ever.
        $updater = Start-Process $exe -ArgumentList '--update-only' -PassThru
        $finished = $updater.WaitForExit(180000)
        if (-not $finished) { try { $updater.Kill() } catch { } }
        # A launcher that replaced itself hands over to the new one: let that finish too.
        foreach ($i in 1..60) {
            if (-not (Get-Process unseamless_launcher -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$check*" })) { break }
            Start-Sleep -Milliseconds 500
        }
        if (Get-Process eldenring -ErrorAction SilentlyContinue) {
            # The game was started meanwhile: the launcher refused to update, which says nothing about the build.
            Write-Host $notRun -ForegroundColor Yellow
        } else {
            $problems = @()
            if (-not $finished) {
                $problems += 'the launcher did not finish updating within 3 minutes'
            } else {
                $state = Get-Content (Join-Path $friend 'unseamless-coop\update-state.toml') -Raw
                if ($state -notmatch "(?m)^serial = $serial\r?$") { $problems += "the install did not reach build $serial" }
                foreach ($entry in $files) {
                    $installed = Join-Path $friend ($entry.name -replace '/', '\')
                    if ((StateOf $installed) -ne $entry.sha256) { $problems += "$($entry.name) is not the published one" }
                }
                $p = Start-Process $exe -ArgumentList '--check' -Wait -PassThru
                if ($p.ExitCode -ne 0) { $problems += "the updated launcher fails its own start check" }
            }
            if ($problems) {
                Write-Host "FRIEND CHECK FAILED for build ${serial}:" -ForegroundColor Red
                $problems | ForEach-Object { Write-Host "  - $_" -ForegroundColor Red }
                Write-Host "Launcher log of the check:" -ForegroundColor Red
                Get-Content (Join-Path $friend 'unseamless-coop\launcher.log') -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "    $_" }
                throw "build $serial is published but a friend's launcher would not take it properly: fix it and publish again (a newer build replaces it)"
            }
            Write-Host "friend check passed: an install from $(Split-Path $from -Leaf) updated itself to build $serial and starts." -ForegroundColor Green
        }
    } finally {
        # The check copy holds the co-op password: never leave it behind. A launcher still open in it
        # (a message box) would keep its files locked, so it is stopped first.
        Get-Process unseamless_launcher -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$check*" } |
            Stop-Process -Force -ErrorAction SilentlyContinue
        Remove-Item $check -Recurse -Force -Confirm:$false -ErrorAction SilentlyContinue
    }
}

# 11.
Write-Host $runLine -ForegroundColor Green
Write-Host "Friends get build $serial at their next launcher start." -ForegroundColor Green
Write-Host "First install for a new friend: $(Join-Path $root "dist\friend-$serial.zip")"
