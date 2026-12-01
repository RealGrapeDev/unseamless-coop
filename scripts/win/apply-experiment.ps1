# Write an experiment's settings into the two local test folders (run\ = host, run-p2\ = joiner):
#
#   powershell -File scripts\win\apply-experiment.ps1 -Name join
#   powershell -File scripts\win\apply-experiment.ps1 -Name none     (back to the plain session test)
#
# Each folder's config is rebuilt from: its own [session] password and [save] extension (kept, not
# shown), full logging, the overlay off, and scripts\win\experiments\<Name>-host.toml / -client.toml.
# The previous config is kept next to it as unseamless_coop.before-<Name>.toml. Both configs are
# checked with the mod's own parser. Nothing is started.

param([Parameter(Mandatory)][string]$Name)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
$env:RUSTUP_AUTO_INSTALL = '0'
$env:CARGO_CACHE_AUTO_CLEAN_FREQUENCY = 'never'
$utf8 = New-Object Text.UTF8Encoding($false)
if (Get-Process eldenring -ErrorAction SilentlyContinue) { throw 'ELDEN RING is running: close both games first' }

foreach ($side in @(@{ Dir = 'run'; Role = 'host' }, @{ Dir = 'run-p2'; Role = 'client' })) {
    $config = Join-Path $root "$($side.Dir)\unseamless-coop\unseamless_coop.toml"
    if (-not (Test-Path $config)) { throw "$config is missing: stage the folder first" }
    $old = Get-Content $config -Raw
    if ($old -notmatch '(?m)^\s*password\s*=\s*"([^"]+)"') { throw "$($side.Dir) has no co-op password" }
    $password = $matches[1]
    $ext = if ($old -match '(?m)^\s*file_extension\s*=\s*"([^"]+)"') { $matches[1] } else { 'uco' }
    if ($ext -in 'sl2', 'co2') { throw "refusing save extension $ext" }

    if ($Name -eq 'none') {
        $role = if ($side.Role -eq 'host') { 'host' } else { 'join' }
        $extra = "[debug]`nauto_session = `"$role`"`n`n[debug.probes]`nsnapshot_secs = 30`n"
    } else {
        $fragment = Join-Path $PSScriptRoot "experiments\$Name-$($side.Role).toml"
        if (-not (Test-Path $fragment)) { throw "no experiment file $fragment" }
        $extra = Get-Content $fragment -Raw
    }
    # The fragment's [debug] table is merged into the base one: the base keys go first in it.
    $base = "[session]`npassword = `"$password`"`n`n[save]`nfile_extension = `"$ext`"`n"
    $debugBase = "enabled = true`nlevel = `"debug`"`noverlay = false`nheap_check = false`nforward_to_host = true`n"
    if ($extra -match '(?m)^\[debug\]\s*$') {
        $extra = [regex]::Replace($extra, '(?m)^\[debug\]\s*$', "[debug]`n$debugBase", 1)
    } else {
        $extra += "`n[debug]`n$debugBase"
    }
    $text = "# Written by scripts\win\apply-experiment.ps1 -Name $Name ($($side.Role) side).`n`n$base`n$extra"
    Copy-Item $config (Join-Path (Split-Path $config) "unseamless_coop.before-$Name.toml") -Force
    [IO.File]::WriteAllText($config, ($text -replace "`r`n", "`n"), $utf8)
    & cargo run -q -p unseamless-core --example check_config -- $config
    if ($LASTEXITCODE -ne 0) { throw "the $($side.Dir) config would not be accepted by the mod" }
    Write-Host "$($side.Dir): experiment '$Name' ($($side.Role)) written"
}
