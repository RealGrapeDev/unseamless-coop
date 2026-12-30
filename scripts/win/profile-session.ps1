# One profiling session: the owner plays ELDEN RING normally, and a folder full of measurements is left behind. With -Auto
# nobody plays: the DLL's autopilot does, the same way every time, and two sessions can be compared.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\win\profile-session.ps1 -DryRun     everything but the game
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\win\profile-session.ps1             the session
#   ... -Auto                     the session plays itself: about 35 minutes, 45 at most, hands off the PC
#   ... -Auto -Graphics cpu       the same in a 1280x720 window without ray tracing: the processor is the limit
#   ... -Stop                     ends the running automatic session (from another console)
#
# -Auto (crates\render-tune\src\auto.rs): a pad of the DLL's own presses "Continue" on the start screens, travels to six
# kinds of places the save has unlocked, turns the camera and runs there, at 60 fps and again at 120, and closes the game.
# A key, the mouse or a real pad used in the game pauses it; it goes on 20 s after the last of it. session.log gets a line
# for each step, state.json is new every 2 s. This script closes the game when nothing goes on for 3 minutes or after 45.
#
# The real call needs the owner's go-ahead in the current session (AGENTS.md). Tell him to play only after its line "the DLL
# runs the session on its own save copy"; a refused session closes the game, says why and exits with 1. It returns when the
# game has been closed and the report is written.
#
# Build first, into a folder of its own:  cargo build --release --features unseamless-coop/profile-session --target-dir target\profile-session
# Only that build has the session in it. The DLL friends get, and every plain build in target\, has none (cargo feature
# profile-session; docs\plans\2026-12-28\17-render-fixes-in-the-co-op-dll.md).
#
# What runs: the game's own files from C:\ERPT-GameView (hard links, without ERSS and other mod loaders), started by our
# launcher with a copy of that build of unseamless_coop.dll. The environment variable UNSEAMLESS_PROFILE_DIR tells
# that DLL that this is a profiling session (crates\render-tune\src\profile.rs). It then registers no co-op feature: the
# game alone is measured. -WithCoop runs the co-op mod's features too; the difference between two such sessions, and the
# DLL's own line in the report, is what they cost.
#
# Saves: the game reads and writes ER0000.uprof<time> only, a copy of the newest of the owner's saves (the vanilla one,
# Seamless Co-op's or ours) of the signed-in Steam user, made here. The redirect is the one the co-op DLL has. The graphics
# settings go to a copy the same way. The originals are only read; copies of them go into the session folder first, and
# their hashes are compared afterwards.
#
# Nothing in the game folder changes. Everything lands in re-output\profile-sessions\<time>\ and is PRIVATE.
param(
    [switch]$DryRun,
    [switch]$Auto,
    # With -Auto: 'cpu' changes the session's own copy of the graphics settings, 'normal' plays with the owner's.
    [ValidateSet('normal', 'cpu')][string]$Graphics = 'normal',
    [switch]$Stop,
    [switch]$WithCoop,
    [ValidateRange(0, 4)][int]$Snapshots = 4,
    [ValidateRange(1, 120)][double]$FirstPartMinutes = 10,
    [string]$GameView = 'C:\ERPT-GameView',
    [string]$Game = 'C:\Program Files (x86)\Steam\steamapps\common\ELDEN RING\Game',
    [string]$Build = 'target\profile-session\x86_64-pc-windows-msvc\release',
    [string]$Out = 'G:\AI-Projects\Unseamless COop\re-output\profile-sessions',
    # How long the game may run before its DLL has said that the save copy is in place.
    [int]$AnswerSeconds = 60,
    # Leave the dry run's folder (without it, a dry run removes what it made).
    [switch]$Keep
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not [IO.Path]::IsPathRooted($Build)) { $Build = Join-Path $root $Build }
$GameSha = 'f9118fea2cfd8fa3901e8060bfadb1552cb2471771ded8a5b662c4e298ffb328'  # ELDEN RING 2.7.2.0
$utf8 = New-Object Text.UTF8Encoding($false)

if ($Stop) {
    # The DLL looks for this file twice a second.
    $running = Get-ChildItem -LiteralPath $Out -Directory | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'auto.log') } | Sort-Object Name -Descending | Select-Object -First 1
    if (-not $running) { throw 'no automatic session was found' }
    [IO.File]::WriteAllText((Join-Path $running.FullName 'stop'), '')
    Write-Host "asked to stop: $($running.Name)"
    exit 0
}
if ($Graphics -ne 'normal' -and -not $Auto) { throw '-Graphics is for -Auto: a person plays with their own settings' }

$script:refusals = @()
$script:logFile = $null
$script:early = @()
function Say([string]$text) {
    Write-Host $text
    $line = "[$(Get-Date -Format 'HH:mm:ss')] $text"
    if ($script:logFile) { [IO.File]::AppendAllText($script:logFile, "$line`r`n", $utf8) } else { $script:early += $line }
}
# A reason not to start. A dry run goes on and lists them all.
function Refuse([string]$why) { $script:refusals += $why; Say "NOT READY: $why" }
function Sha([string]$path) { (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLower() }
function GB([double]$bytes) { '{0:N1} GB' -f ($bytes / 1GB) }
function Holds([string]$file, [string]$text) {
    [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($file)).Contains($text)
}
function NewProcess([string]$file, [string]$arguments, [string]$folder, [hashtable]$environment) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $file
    $info.Arguments = $arguments
    $info.WorkingDirectory = $folder
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    foreach ($k in $environment.Keys) { $info.EnvironmentVariables[$k] = $environment[$k] }
    [Diagnostics.Process]::Start($info)
}

function EndOwn($process) {
    # Only our own: the process this script started, and what that started.
    & taskkill.exe /PID $process.Id /T /F | Out-Null
    [void]$process.WaitForExit(20000)
}
# Waits for the DLL's word (dll.txt, crates\render-tune\src\profile.rs) that the game uses the session's own save copy, then
# for the end of the game. $begin gets the game's process id and starts the snapshot program. Returns why there was no
# session, or nothing. A game whose DLL says nothing is ended: it could open the owner's real save.
# $follow, when given, waits for the end of the game instead (FollowAuto).
function PlaySession($launcher, [string]$folder, [int]$seconds, [scriptblock]$begin, [scriptblock]$follow) {
    $file = Join-Path $folder 'dll.txt'
    $until = (Get-Date).AddSeconds($seconds)
    while (-not (Test-Path -LiteralPath $file) -and -not $launcher.HasExited -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 200 }
    $answer = if (Test-Path -LiteralPath $file) { [IO.File]::ReadAllText($file).Trim() } else { '' }
    if ($answer -notmatch '^ok (\d+)$') {
        $ended = $launcher.HasExited
        # The launcher ends by itself when the game has; a message box of its own is not waited for.
        if (-not $ended -and ($answer -eq '' -or -not $launcher.WaitForExit(10000))) { EndOwn $launcher }
        if ($answer -match '^REFUSED \d+ (.+)$') { return "the DLL refused it and closed the game: $($Matches[1])" }
        if ($ended) { return "the launcher ended before the DLL ran (exit code $($launcher.ExitCode); its log is in run\unseamless-coop)" }
        return "the DLL gave no word within $seconds s, so the game was closed: it might have used the real save (the launcher's log is in run\unseamless-coop)"
    }
    $game = [int]$Matches[1]
    $helper = & $begin $game
    if ($follow) { & $follow $game } else { $launcher.WaitForExit() }
    # It ends with the game, or when the copy it is writing is done.
    if ($helper -and -not $helper.WaitForExit(15 * 60 * 1000)) {
        EndOwn $helper
        Say 'WARNING: the snapshot program did not end and was closed'
    }
}

# An automatic session: its lines go to the console and session.log, and a game that hangs, stands still or takes too long is
# closed (only the one this script started). Returns how it ended: done, stopped, failed, closed or crashed, and why.
function FollowAuto($launcher, [string]$folder, [int]$game, [double]$stillMinutes = 3.5, [double]$minutes = 45, [int]$wait = 2000) {
    $log = Join-Path $folder 'auto.log'
    $file = Join-Path $folder 'state.json'
    $began = Get-Date
    $moved = $began
    $told = 0
    $progress = -1
    $state = $null
    $over = $null
    $ended = $false
    while ($true) {
        if (-not $ended) { $ended = $launcher.WaitForExit($wait) }
        if (Test-Path -LiteralPath $log) {
            $stream = New-Object IO.FileStream($log, 'Open', 'Read', 'ReadWrite')
            $reader = New-Object IO.StreamReader($stream)
            $lines = @($reader.ReadToEnd() -split "`n")
            $reader.Dispose()
            # The last piece is empty, or a line that is still being written.
            for (; $told -lt $lines.Count - 1; $told++) { Say "auto: $($lines[$told])" }
        }
        try { $state = [IO.File]::ReadAllText($file) | ConvertFrom-Json } catch { }
        if ($ended) { break }
        $now = Get-Date
        if ($state -and ($state.progress -ne $progress -or $state.paused)) { $progress = $state.progress; $moved = $now }
        if ($state -and $state.over -and -not $over) { $over = $now }
        $why = if (($now - $began).TotalMinutes -gt $minutes) { "$minutes minutes are over" }
        elseif ($over -and ($now - $over).TotalSeconds -gt 60) { 'the game does not close by itself' }
        elseif (($now - $moved).TotalMinutes -gt $stillMinutes) { 'nothing goes on any more' }
        elseif ((Test-Path -LiteralPath $file) -and ($now - (Get-Item -LiteralPath $file).LastWriteTime).TotalSeconds -gt 120) { 'the game does not answer any more' }
        if ($why) {
            Say "CLOSING THE GAME: $why"
            [IO.File]::WriteAllText((Join-Path $folder 'stop'), '')
            $process = Get-Process -Id $game -ErrorAction SilentlyContinue
            if ($process) { [void]$process.CloseMainWindow() }
            if (-not $launcher.WaitForExit(40000)) { EndOwn $launcher }
            return @{ how = 'closed'; why = $why; state = $state }
        }
    }
    if ($state -and $state.over) { return @{ how = $state.over; why = $state.why; state = $state } }
    @{ how = 'crashed'; why = "the game ended in the middle of it (launcher exit code $($launcher.ExitCode))"; state = $state }
}

# The session's own copy of the graphics settings, for a run in which the processor is the limit. The names and values are
# the game's (its reader 0x140E97BA1): anything else would be ignored without a word, so each must be found exactly once.
function SetCpuGraphics([string]$file) {
    $text = [Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($file))
    $values = [ordered]@{
        'ScreenMode' = 'WINDOW'; 'Resolution-WindowScreenWidth' = '1280'; 'Resolution-WindowScreenHeight' = '720'
        'Auto-detectBestRenderingSettings' = 'OFF'; 'RaytracingQuality' = 'DISABLE'
    }
    foreach ($name in $values.Keys) {
        $pattern = "(<$name>)[^<]*(</$name>)"
        if ([regex]::Matches($text, $pattern).Count -ne 1) { throw "the graphics settings have no single $name" }
        $text = [regex]::Replace($text, $pattern, "`${1}$($values[$name])`${2}")
    }
    [IO.File]::WriteAllBytes($file, [Text.Encoding]::Unicode.GetBytes($text))
    ($values.Keys | ForEach-Object { "$_ $($values[$_])" }) -join ', '
}

Say $(if ($DryRun) { 'profiling session: DRY RUN, the game is not started' } elseif ($Auto) { "profiling session that plays itself, graphics: $Graphics" } else { 'profiling session' })

# ---- 1. what is running ---------------------------------------------------------------------------------------------
$names = @(Get-Process | Select-Object -ExpandProperty ProcessName -Unique)
foreach ($n in $names) {
    if ($n -match '^(eldenring|start_protected_game|unseamless_launcher|me3-launcher|ersc_launcher)$') { Refuse "$n is running: close ELDEN RING and its launchers first" }
    elseif ($n -match '^(VALORANT|LeagueClient|League of Legends|EasyAntiCheat|BEService|BattlEye)') { Refuse "$n is running: close that game first (its anti-cheat must not run beside this)" }
}
foreach ($s in @(Get-Service -Name 'EasyAntiCheat', 'EasyAntiCheat_EOS', 'BEService' -ErrorAction SilentlyContinue)) {
    if ($s.Status -eq 'Running') { Refuse "the anti-cheat service $($s.Name) is running: a protected game is open" }
}
foreach ($p in @(Get-Process snapshot -ErrorAction SilentlyContinue)) {
    if (-not $p.Path -or $p.Path -like '*\profile-sessions\*') { Refuse 'the snapshot program of an earlier session is still at work: wait until it has ended' }
}
if ($names -contains 'RiotClientServices') { Say 'note: the Riot Client is open. It takes memory the snapshots need: better close it (right-click its icon beside the clock, Exit).' }
if ((Get-Service vgc -ErrorAction SilentlyContinue).Status -eq 'Running') { Say 'note: the Vanguard service runs in the background (no game of its own is needed for that).' }

# ---- 2. the game's files --------------------------------------------------------------------------------------------
$exe = Join-Path $GameView 'eldenring.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "no game at $GameView" }
if ((Sha $exe) -ne $GameSha) { Refuse "the game in $GameView is not ELDEN RING 2.7.2.0" }
elseif ((Sha (Join-Path $Game 'eldenring.exe')) -ne $GameSha) { Refuse 'Steam has updated the game: this build is for 2.7.2.0' }
else { Say 'game: ELDEN RING 2.7.2.0, the same file as in the Steam folder' }
$own = 'steam_api64.dll', 'oo2core_6_win64.dll', 'bink2w64.dll', 'amd_ags_x64.dll', 'dxcompiler.dll', 'dxil.dll', 'eossdk-win64-shipping.dll'
foreach ($f in Get-ChildItem -LiteralPath $GameView -Force) {
    if ($f.Name -match '^(ERSS|erpt|mods|reshade|SeamlessCoop)' -or ($f.Extension -match '^\.(dll|asi)$' -and $own -notcontains $f.Name)) { Refuse "$($f.Name) lies in ${GameView}: it would be loaded into the game" }
}
# Hard links go stale when Steam replaces a file: size and time tell.
foreach ($f in 'regulation.bin', 'Data0.bdt', 'Data1.bdt', 'Data2.bdt', 'Data3.bdt', 'DLC.bdt') {
    $a = Get-Item -LiteralPath (Join-Path $GameView $f); $b = Get-Item -LiteralPath (Join-Path $Game $f)
    if ($a.Length -ne $b.Length -or $a.LastWriteTimeUtc -ne $b.LastWriteTimeUtc) { Refuse "$f in $GameView is older than the game's own" }
}

# ---- 3. our files ---------------------------------------------------------------------------------------------------
$dll = Join-Path $Build 'unseamless_coop.dll'
$buildCommand = 'cargo build --release --features unseamless-coop/profile-session --target-dir target\profile-session'
foreach ($f in 'unseamless_coop.dll', 'unseamless_launcher.exe', 'snapshot.exe', 'replay.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $Build $f))) { throw "$f is not built in ${Build}: $buildCommand" }
}
if (-not (Holds $dll 'UNSEAMLESS_PROFILE_DIR')) { throw "this unseamless_coop.dll has no profiling session in it: $buildCommand" }
if ($Auto -and -not (Holds $dll 'the autopilot waits for the start screens')) { throw "this unseamless_coop.dll has no autopilot in it: $buildCommand" }
$node = (Get-Command node -ErrorAction SilentlyContinue).Source
$tool = Join-Path $root 'crates\cpu-sampler\tool\session.cjs'
if (-not $node -or -not (Test-Path -LiteralPath $tool)) { Say 'note: no node or no report tool, the report has to be made later' }
Say "build: unseamless_coop.dll sha256 $((Sha $dll).Substring(0, 16)) of $((Get-Item -LiteralPath $dll).LastWriteTime.ToString('yyyy-MM-dd HH:mm'))"

# ---- 4. room --------------------------------------------------------------------------------------------------------
$os = Get-CimInstance Win32_OperatingSystem
$promise = $os.FreeVirtualMemory * 1KB
$free = (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($Out))).AvailableFreeSpace
Say "memory: $(GB ($os.FreePhysicalMemory * 1KB)) free, Windows can promise $(GB $promise) more; disk: $(GB $free) free for the session"
if ($promise -lt 12GB) { Refuse 'too little memory for the game: close other programs' }
elseif ($promise -lt 22GB) { Say 'note: too little memory to clone the game (about 10 GB). Snapshots then hold it still for 10 to 30 s each.' }
if ($free -lt 5GB) { Refuse 'under 5 GB of free disk space' }
$fit = [Math]::Max(0, [Math]::Floor(($free - 60GB) / 15GB) + 1)
if ($free -lt 60GB) { $fit = 0 }
if ($fit -lt $Snapshots) { Say "note: there is room for $fit snapshot(s) instead of $Snapshots"; $Snapshots = [int]$fit }

# ---- 5. the save ----------------------------------------------------------------------------------------------------
$saves = Join-Path $env:APPDATA 'EldenRing'
$active = [int64](Get-ItemProperty 'HKCU:\Software\Valve\Steam\ActiveProcess' -ErrorAction SilentlyContinue).ActiveUser
if (-not ($names -contains 'steam') -or $active -eq 0) { Refuse 'Steam is not running or nobody is signed in' }
$folders = @(Get-ChildItem -LiteralPath $saves -Directory | Where-Object Name -match '^\d{17}$')
if ($active -ne 0) { $folders = @($folders | Where-Object Name -eq ([string](76561197960265728 + $active))) }
$kinds = @{ '.sl2' = "the game's own save"; '.co2' = "Seamless Co-op's save"; '.uco' = "this mod's co-op save" }
$found = @($folders | ForEach-Object { Get-ChildItem -LiteralPath $_.FullName -File -Filter 'ER0000.*' } | Where-Object { $kinds.ContainsKey($_.Extension) -and $_.Length -gt 20MB })
if ($found.Count -eq 0) { throw 'no save of the signed-in Steam user was found' }
$from = $found | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$folder = $from.DirectoryName
Say "save: a copy of $($kinds[$from.Extension]) (ER0000$($from.Extension), last played $($from.LastWriteTime.ToString('yyyy-MM-dd HH:mm'))), the newest of $($found.Count)"

if ($script:refusals.Count -gt 0 -and -not $DryRun) { Say "NOT STARTED: $($script:refusals.Count) thing(s) in the way, see above"; exit 1 }

# ---- 6. the session's folder ----------------------------------------------------------------------------------------
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$dir = Join-Path $Out $(if ($DryRun) { "$stamp-dry-run" } else { $stamp })
if (Test-Path -LiteralPath $dir) { throw "$dir exists already" }
foreach ($d in 'run\unseamless-coop', 'tools', 'snapshots', 'originals') { New-Item -ItemType Directory -Force (Join-Path $dir $d) | Out-Null }
$script:logFile = Join-Path $dir 'session.log'
[IO.File]::WriteAllLines($script:logFile, [string[]]$script:early, $utf8)
[IO.File]::WriteAllText((Join-Path $dir 'README - PRIVATE, DO NOT SHARE.txt'), @"
A profiling session of ELDEN RING on this PC, $stamp. PRIVATE: never share, upload or send anything of it.

snapshots\  copies of the game's whole memory: account name, Steam ID, names of players
originals\  copies of the saves and the graphics settings as they were before the session
after\      the session's own save and settings, as the game left them
run\        the DLL that ran, its settings (with a password made up for this session) and its logs
parts.bin   one record per frame: times, waits, steps, settings; frames.okf the same frames by place (replay frames)
cpu-N.csp   what the processor was doing (cpu-sampler)
dll.txt     the DLL's word that the game used the session's save copy, or why it closed the game
auto.log, state.json, stops.csv   only of a session that played itself: its steps, its last state, one line for each stop
report.txt  what it all adds up to; made again with: node crates\cpu-sampler\tool\session.cjs <this folder>

The folder can be deleted when the work on it is done.
"@, $utf8)
Copy-Item -LiteralPath $dll, (Join-Path $Build 'unseamless_launcher.exe') -Destination (Join-Path $dir 'run')
Copy-Item -LiteralPath (Join-Path $Build 'snapshot.exe'), (Join-Path $Build 'replay.exe') -Destination (Join-Path $dir 'tools')
$ext = "uprof$($stamp -replace '-', '')"
$alphabet = 'ABCDEFGHJKMNPQRSTUVWXYZ23456789'
$bytes = New-Object byte[] 16
$random = [Security.Cryptography.RandomNumberGenerator]::Create(); $random.GetBytes($bytes); $random.Dispose()
$secret = -join ($bytes | ForEach-Object { $alphabet[$_ % $alphabet.Length] })
$settings = Join-Path $root 'run\unseamless-coop\unseamless_coop.toml'
if ($WithCoop -and (Test-Path -LiteralPath $settings)) {
    # The co-op modules only exist with the settings the friends' build ships with (the bare defaults leave them out: seen
    # 2026-12-29). The same file, but this session's own password (never the owner's) and its own save copy.
    $text = [IO.File]::ReadAllText($settings)
    $text = $text -replace '(?m)^(\s*)password\s*=.*$', "`$1password = `"$secret`""
    $text = $text -replace '(?m)^(\s*)file_extension\s*=.*$', "`$1file_extension = `"$ext`""
    $text = $text -replace '(?m)^(\s*)forward_to_host\s*=.*$', '$1forward_to_host = false'
    if ($text -notmatch [regex]::Escape("password = `"$secret`"") -or $text -notmatch [regex]::Escape("file_extension = `"$ext`"")) { throw 'the co-op settings could not be copied with a password and a save of their own' }
    [IO.File]::WriteAllText((Join-Path $dir 'run\unseamless-coop\unseamless_coop.toml'), $text, $utf8)
} else {
    [IO.File]::WriteAllText((Join-Path $dir 'run\unseamless-coop\unseamless_coop.toml'), "[session]`npassword = `"$secret`"`n`n[save]`nfile_extension = `"$ext`"`n`n[debug]`nenabled = true`nlevel = `"info`"`noverlay = false`n", $utf8)
}
$minutes = $FirstPartMinutes.ToString([Globalization.CultureInfo]::InvariantCulture)
if ($minutes -notmatch '\.') { $minutes += '.0' }
[IO.File]::WriteAllText((Join-Path $dir 'session.toml'), "save_extension = `"$ext`"`nwith_coop = $("$WithCoop".ToLower())`nsnapshots = $Snapshots`nfirst_part_minutes = $minutes`n$(if ($Auto) { "auto = true`n" })", $utf8)

# ---- 7. copies of the originals, and the session's own ----------------------------------------------------------------
$settings = Join-Path $saves 'GraphicsConfig.xml'
$ownSettings = Join-Path $saves "GraphicsConfig.$ext.xml"
$ownSave = Join-Path $folder "ER0000.$ext"
$originals = @{}
foreach ($f in @(Get-ChildItem -LiteralPath $folder -File -Filter 'ER0000.*' | Where-Object Name -match '^ER0000\.(sl2|co2|uco)(\.bak)?$') + @(Get-Item -LiteralPath $settings -ErrorAction SilentlyContinue)) {
    $originals[$f.FullName] = Sha $f.FullName
    $copy = Join-Path $dir "originals\$($f.Name)"
    Copy-Item -LiteralPath $f.FullName -Destination $copy
    if ((Sha $copy) -ne $originals[$f.FullName]) { throw "the copy of $($f.Name) differs from it" }
}
Say "originals: $($originals.Count) files noted and copied into the session's folder"
$made = @()
foreach ($pair in @(@($from.FullName, $ownSave), @($settings, $ownSettings))) {
    if (-not (Test-Path -LiteralPath $pair[0])) { continue }
    if (Test-Path -LiteralPath $pair[1]) { throw 'a file with this session''s name exists already' }
    $made += $pair[1]
    Copy-Item -LiteralPath $pair[0] -Destination $pair[1]
    if ((Sha $pair[1]) -ne $originals[$pair[0]]) { throw 'the session''s own copy differs from its original' }
}
Say "session copies: ER0000.$ext and GraphicsConfig.$ext.xml"
if ($Graphics -eq 'cpu') {
    if (-not (Test-Path -LiteralPath $ownSettings)) { throw 'there are no graphics settings to copy: start the game once' }
    Say "graphics, in the session's copy only: $(SetCpuGraphics $ownSettings)"
}

# Moves what this session made in the save folder into the session's folder, and checks the originals.
function Finish {
    $after = Join-Path $dir 'after'
    New-Item -ItemType Directory -Force $after | Out-Null
    foreach ($f in @(Get-ChildItem -LiteralPath $folder -File -Filter "ER0000.$ext*") + @(Get-Item -LiteralPath $ownSettings -ErrorAction SilentlyContinue)) {
        Move-Item -LiteralPath $f.FullName -Destination (Join-Path $after $f.Name)
    }
    $changed = @($originals.Keys | Where-Object { -not (Test-Path -LiteralPath $_) -or (Sha $_) -ne $originals[$_] })
    if ($changed.Count -eq 0) { Say "originals: all $($originals.Count) unchanged"; return }
    foreach ($f in $changed) {
        $name = Split-Path $f -Leaf
        if ($f -eq $settings) {
            Copy-Item -LiteralPath $f -Destination (Join-Path $after 'GraphicsConfig.as-written.xml')
            Copy-Item -LiteralPath (Join-Path $dir "originals\$name") -Destination $f -Force
            Say 'WARNING: the game wrote the real GraphicsConfig.xml; it is back as it was before'
        } else { Say "WARNING: $name is not what it was before the session. The copy from before is in the session's folder (originals\). Nothing was put back: ask the owner." }
    }
}

# When Windows refuses to clone the game, it stands still while its memory goes to a disk: the fast one, for that time only.
$staging = Join-Path $env:LOCALAPPDATA 'offline-kit-staging'
$snapshotArguments = "/d /c `"`"$(Join-Path $dir 'tools\snapshot.exe')`" --verify --staging `"$staging`" --max $Snapshots --pid {0} --dir `"$(Join-Path $dir 'snapshots')`" > `"$(Join-Path $dir 'snapshot.log')`" 2>&1 < NUL`""
$launcher = Join-Path $dir 'run\unseamless_launcher.exe'
$launcherArguments = "--no-update --game `"$exe`""

if ($DryRun) {
    if ($node -and (Test-Path -LiteralPath $tool)) {
        & $node $tool --check
        if ($LASTEXITCODE -ne 0) { throw 'the report tool does not work' }
        Say 'report tool: works'
    }
    Say "would start: unseamless_launcher.exe --no-update --game $exe"
    if ($Auto) { Say 'would play itself: start screens, then up to 7 stops at 60 fps and the same at 120, about 35 minutes; closed after 45 at the latest' }
    if ($Snapshots -gt 0) { Say "would start (hidden) once the DLL has said that the save copy is in place: snapshot.exe, up to $Snapshots snapshots" }
    Finish
    if ($Keep) { Say "kept: $dir" } else {
        $script:logFile = $null
        # Only this run's own folder, made above.
        Remove-Item -LiteralPath $dir -Recurse -Force -Confirm:$false
        Say 'the dry run''s folder and copies are gone again (-Keep leaves them)'
    }
    if ($script:refusals.Count -eq 0) { Say 'DRY RUN OK: the real session would start now' }
    else { Say "DRY RUN OK, but the real session would NOT start now: $($script:refusals -join '; ')" }
    exit 0
}

# ---- 8. the session -------------------------------------------------------------------------------------------------
$process = $null
$script:played = $null
$follow = if ($Auto) { { param($game) $script:played = FollowAuto $process $dir $game } } else { $null }
try {
    $started = Get-Date
    $process = NewProcess $launcher $launcherArguments (Join-Path $dir 'run') @{ UNSEAMLESS_PROFILE_DIR = $dir }
    Say $(if ($Auto) { 'the game is starting. Hands off: it plays itself.' } else { 'the game is starting. Wait for the next line before playing.' })
    $result = PlaySession $process $dir $AnswerSeconds {
        param($game)
        if ($Auto) {
            Say "the DLL runs the session on its own save copy. State, every 2 s: $dir\state.json"
            Say 'to stop it: profile-session.ps1 -Stop. A key, the mouse or a pad used in the game only pauses it'
        } else { Say 'the DLL runs the session on its own save copy. Play normally; close the game as always.' }
        # Only now, and only for this one game: a snapshot program without a game would wait for the next one.
        if ($Snapshots -gt 0) { NewProcess $env:ComSpec ($snapshotArguments -f $game) $dir @{} }
    } $follow
    Say "the game has ended after $([int]((Get-Date) - $started).TotalMinutes) minutes (launcher exit code $($process.ExitCode))"
} finally {
    if (@(Get-Process eldenring -ErrorAction SilentlyContinue).Count -eq 0) { Finish } else { Say 'WARNING: the game still runs: the session''s save copy stays where it is' }
}
if ($result) { Say "THE SESSION DID NOT RUN: $result. Nothing was measured: $dir (private)"; exit 1 }
$complete = $true
if ($Auto) {
    $a = $script:played
    $complete = $a.how -eq 'done'
    $where = if ($a.state -and $a.state.stop) { "stop $($a.state.stop) of $($a.state.of), $($a.state.name), part $($a.state.part), $($a.state.step)" } elseif ($a.state) { $a.state.step } else { 'before the autopilot said anything' }
    Say $(if ($complete) { "THE ROUTE WAS PLAYED TO THE END: $($a.why)" } else { "THE ROUTE WAS NOT PLAYED TO THE END ($($a.how)): $($a.why). Last: $where" })
    if ($a.how -eq 'crashed' -or $a.how -eq 'closed') {
        # The last words of both logs (they hold no names: every line passed the privacy scrub).
        foreach ($l in @(Get-ChildItem -LiteralPath (Join-Path $dir 'run\unseamless-coop\logs') -Filter '*.log' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 2)) {
            Say "last lines of $($l.Name):"
            foreach ($line in @(Get-Content -LiteralPath $l.FullName -Tail 12 -Encoding utf8)) { Say "    $line" }
        }
    }
}
if ($node -and (Test-Path -LiteralPath $tool)) {
    $report = Join-Path $dir 'report.txt'
    $text = & $node $tool $dir
    [IO.File]::WriteAllLines($report, [string[]]@($text), $utf8)
    Say $(if ($LASTEXITCODE -eq 0) { "report: $report" } else { "the report tool stopped with an error: node $tool $dir" })
}
Say "done: $dir (private)"
if ($Auto) { Say "compare two sessions: node `"$tool`" --compare `"<the folder before>`" `"$dir`"" }
if (-not $complete) { exit 1 }
