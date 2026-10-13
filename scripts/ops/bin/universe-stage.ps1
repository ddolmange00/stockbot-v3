# Universe stage: the morning universe refresh (C1-4) taken to the deployment without a runner restart
# (lead 46 2026-10-13 option (B), staged by lead 46 and 33; this producer: lead 6e 2026-10-14).
#
#   1. stage   - stockctl deploy init <deploy.toml> --stage: the whole deployment resolved again from today's lake
#                (the KR board the morning chain ingested, the US version deploy.toml names) into <output>\staged,
#                loaded and rehearsed there. The live files are never touched, so it runs with the stack up. A
#                refusal leaves the live set and any earlier stage as they were.
#   2. check   - <output>\staged\stage_manifest.json (deploy_stage.v1) present and readable, and the universe diff
#                deploy init writes beside the live set (<output>\universe_diff.json): every instrument added to or
#                removed from each market's universe with its cause, logged.
#   3. promote - only with the stack down (no stockctl.exe, no stock-runtime.exe running): stockctl deploy promote
#                <output> --run-id universe-stage-<time> swaps the staged set in (all or nothing, the live set
#                backed up), so the next start boots on it. With the stack up nothing is swapped: the runner says
#                UNIVERSE_REFRESH_PENDING until the next restart, whose step 'promote' (ops-shadow-up.ps1 -Mode
#                restart) swaps it in.
#   This script never starts, stops or restarts a process and holds no trading authority.
#
# Called by kr-morning-chain.cmd step 8 (after the KR board, setup facts and analysis universe) and by
# us-universe-refresh.ps1 (the US daily additions, the last step of us-daily-final.cmd). Run by hand the same way.
# Memory: deploy init rehearses a runner boot in its own process. With the stack up, free physical memory below
# -NeedMB (default 6600 = the measured runner boot peak 5600 + 1000 headroom, ops-shadow-up.ps1's rule, until the
# rehearsal's own peak is measured) skips the stage: nothing is written and the deployment keeps its universe.
# Exit: 0 staged (and promoted when the stack was down) / 3 deploy init --stage refused, or no passed rehearsal /
# 4 the stage check failed / 6 promote refused (the staged set stays for the restart) / 7 skipped for memory.
# Log: C:\stock\logs\universe-stage.log. Windows PowerShell 5.1; this file is ASCII only (5.1 reads a BOM-less file
# in the ANSI code page).
#
# Install (lead's install list): copy to C:\stock\bin\universe-stage.ps1 together with kr-morning-chain.cmd,
# us-daily-final.cmd and us-universe-refresh.ps1, while none of their tasks runs (a .cmd replaced while it runs
# executes the wrong line). No new scheduled task: the two existing ones call it. Check after the next morning
# chain: a 'staged' line in the log, C:\stock\deploy\staged\stage_manifest.json, and the runner's
# UNIVERSE_REFRESH_PENDING until the restart promotes it.
param(
    [string]$Toml = 'C:/stock/etc/deploy.toml',
    [string]$OutputDir = 'C:\stock\deploy',
    [string]$Ctl = 'C:\stock\bin\stockctl.exe',
    [string]$Log = 'C:\stock\logs\universe-stage.log',
    [string]$Caller = 'manual',
    [int]$NeedMB = 6600
)
$ErrorActionPreference = 'Stop'

function Log([string]$m) {
    Add-Content -LiteralPath $Log -Value ('{0} [{1}] {2}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Caller, $m)
}

# A native command's stderr under 'Stop' is a terminating NativeCommandError in Windows PowerShell 5.1: run natives
# under 'Continue' (us-universe-refresh.ps1 learned it on 10-06).
function Invoke-Native([string]$FilePath, [string[]]$ArgumentList = @()) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = @(& $FilePath @ArgumentList 2>&1 | ForEach-Object { "$_" })
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    return [pscustomobject]@{ ExitCode = $code; Lines = $lines; Text = ($lines -join "`n") }
}

function Read-Json([string]$Path) {
    return ([System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8) | ConvertFrom-Json)
}

Log '==== universe stage'

$stack = @(Get-CimInstance Win32_Process -Filter "Name='stockctl.exe' OR Name='stock-runtime.exe'" |
    ForEach-Object { "$($_.Name)#$($_.ProcessId)" })
$freeMB = [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1KB)
if ($stack.Count -gt 0 -and $freeMB -lt $NeedMB) {
    Log "SKIPPED memory: free $freeMB MB < $NeedMB MB with the stack up ($($stack -join ', ')) - nothing staged, the deployment keeps its universe"
    exit 7
}
Log "memory: free $freeMB MB (need $NeedMB MB with the stack up; stack: $(if ($stack.Count) { $stack -join ', ' } else { 'down' }))"

# 1. stage
$r = Invoke-Native $Ctl @('deploy', 'init', $Toml, '--stage')
foreach ($l in $r.Lines) {
    if ($l -match 'WARNING|refus|rehearsal|stage|universe|shadow config sha256') { Log "  $l" }
}
Log "deploy init --stage exit $($r.ExitCode)"
if ($r.ExitCode -ne 0 -or $r.Text -notmatch 'rehearsal: Runner::boot passed') {
    Log 'stage refused - the live set and any earlier stage are as they were'
    exit 3
}

# 2. check
$manifestPath = Join-Path (Join-Path $OutputDir 'staged') 'stage_manifest.json'
$diffPath = Join-Path $OutputDir 'universe_diff.json'
try {
    $manifest = Read-Json $manifestPath
} catch {
    Log "stage check: $manifestPath unreadable ($($_.Exception.Message))"
    exit 4
}
if ($manifest.schema -ne 'deploy_stage.v1') {
    Log "stage check: $manifestPath is not a deploy_stage.v1 manifest (schema '$($manifest.schema)')"
    exit 4
}
$files = @($manifest.files).Count
$removes = @($manifest.removes).Count
try {
    $diff = Read-Json $diffPath
} catch {
    Log "stage check: $diffPath unreadable ($($_.Exception.Message))"
    exit 4
}
if ($diff.previous_unreadable) {
    Log "stage check: the previous shadow config was unreadable ($($diff.previous_unreadable)) - every instrument counts as added"
}
foreach ($market in @('KR', 'US')) {
    $added = @($diff.added | Where-Object { $_.market -eq $market })
    $removed = @($diff.removed | Where-Object { $_.market -eq $market })
    $asOf = $diff.universe_as_of.$market
    Log ("{0} universe as of {1}: +{2} -{3}" -f $market, $asOf, $added.Count, $removed.Count)
    foreach ($c in ($added | Select-Object -First 50)) { Log "  + $($c.instrument_id) $($c.cause)" }
    foreach ($c in ($removed | Select-Object -First 50)) { Log "  - $($c.instrument_id) $($c.cause)" }
}
Log "staged: $files file(s), $removes live document(s) to remove, shadow config $($diff.shadow_config_sha256)"

# 3. promote, only with the stack down (read again: it may have started during the stage)
$stack = @(Get-CimInstance Win32_Process -Filter "Name='stockctl.exe' OR Name='stock-runtime.exe'" |
    ForEach-Object { "$($_.Name)#$($_.ProcessId)" })
if ($stack.Count -gt 0) {
    Log "stack running ($($stack -join ', ')) - not promoted; the runner reports UNIVERSE_REFRESH_PENDING until the next restart promotes it"
    exit 0
}
$runId = 'universe-stage-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
$p = Invoke-Native $Ctl @('deploy', 'promote', $OutputDir, '--run-id', $runId)
foreach ($l in $p.Lines) { Log "  $l" }
Log "deploy promote exit $($p.ExitCode)"
if ($p.ExitCode -ne 0) {
    Log 'promote refused - the staged set stays for the next restart'
    exit 6
}
Log 'promoted: the next start boots on the refreshed universe'
exit 0
