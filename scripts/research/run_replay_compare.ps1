<#
run_replay_compare.ps1 - one replay comparison run (design: docs/research/2026-10-14-replay-compare-design.md section 7)

Windows PowerShell 5.1, a one-off scheduled task or a console. Runs, one at a time and in this order:
  1. preconditions: no cargo/rustc running, the executables and the python present, output roots not under a live root
  2. lake fingerprint before the first arm (replay_compare.py fingerprint)
  3. for each arm (default tag, new, new2): prepare (config pair + state copy, migrated by the arm's
     harness, the accounts the config does not declare purged from the copy; the new arms' lot-memory
     conversion, --at-ns when the stockctl has it), wait for >= StartFreeGB available memory and no cargo, run the harness
     (<exe> --ignored --nocapture --test-threads 1) with the env prepare wrote into run_meta.json,
     watching available memory every 5 s (below StopFreeGB the harness tree is killed) and sampling the
     harness's TCP connections (must be none), then extract (and delete the state copy unless -KeepState)
  4. lake fingerprint after the last arm
  5. compare tag x new (exit 1 = UNEXPLAINED differences), determinism new x new2

-PilotMinutes 30 replays only the first 30 minutes of the window (the step p50 and peak memory are in
each arm's harness.log and wrapper.log); use it with -Arms tag first.

Every process is started with System.Diagnostics.Process (cmd /d /s /c "... > log 2>&1", a working
directory), so exit codes are real. Reads no env file. Writes only under -OutRoot and -WorkRoot.

Example (run P, after the final build):
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\research\run_replay_compare.ps1 `
    -Run P -From 2026-10-12T08:00:00+09:00 -Until 2026-10-13T20:10:00+09:00 `
    -OutRoot C:\Users\ddolm\orca\stockbot-v3\data\research\replay-compare -WorkRoot C:\stock\tmp\replay-compare `
    -TagTree C:\t\replay-tag -NewTree C:\Users\ddolm\orca\stockbot-v3 `
    -TagExe C:\t\replay-tag\target-replay\release\deps\shadow_replay-XXXX.exe `
    -NewExe C:\Users\ddolm\orca\stockbot-v3\rust\target\release\deps\shadow_replay-YYYY.exe `
    -NewStockctl C:\Users\ddolm\orca\stockbot-v3\rust\target\release\stockctl.exe `
    -Base C:\stock\backup\pre-deploy-20261012b -RehearsalLog C:\stock\logs\migrate-rehearsal-<stamp>.log `
    -Retire S04_SWING_BREAKOUT
#>
param(
    [Parameter(Mandatory = $true)][ValidateSet('P', 'L', 'A')][string]$Run,
    [Parameter(Mandatory = $true)][string]$From,
    [Parameter(Mandatory = $true)][string]$Until,
    [Parameter(Mandatory = $true)][string]$OutRoot,
    [Parameter(Mandatory = $true)][string]$WorkRoot,
    [Parameter(Mandatory = $true)][string]$TagTree,
    [Parameter(Mandatory = $true)][string]$NewTree,
    [Parameter(Mandatory = $true)][string]$TagExe,
    [Parameter(Mandatory = $true)][string]$NewExe,
    [string]$NewStockctl = '',
    [string]$DeployConfig = 'C:\stock\deploy\shadow_config.json',
    [string]$Operator = 'C:\stock\etc\deploy.toml',
    [string]$Base = '',
    [string]$LiveState = '',
    [switch]$LiveCopyApproved,
    [string]$RehearsalLog = '',
    [string]$RehearsalTargetDir = '',
    [string[]]$Retire = @(),
    [string]$Boundaries = 'C:\Users\ddolm\orca\stockbot-v3\plan\impl\STAGE-BOUNDARIES.md',
    [string]$Python = 'C:\stock\venv-dev\Scripts\python.exe',
    [string[]]$Arms = @('tag', 'new', 'new2'),
    [int]$PilotMinutes = 0,
    [int]$StepMs = 1000,
    [int]$StartFreeGB = 6,
    [int]$StopFreeGB = 1,
    [int]$MaxWaitMinutes = 120,
    [switch]$KeepState
)

$ErrorActionPreference = 'Stop'
$Tool = Join-Path $PSScriptRoot 'replay_compare.py'
$RunOut = Join-Path $OutRoot $Run
New-Item -ItemType Directory -Force -Path $RunOut | Out-Null
$WrapperLog = Join-Path $RunOut 'wrapper.log'

function Log([string]$Line) {
    $stamped = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Line
    Write-Host $stamped
    $stamped | Out-File -FilePath $WrapperLog -Append -Encoding utf8
}

function Fail([string]$Line) {
    Log "FAILED: $Line"
    exit 2
}

function Q([string]$Text) { return '"' + $Text + '"' }

function AvailableGB {
    $mb = (Get-CimInstance -ClassName Win32_PerfFormattedData_PerfOS_Memory).AvailableMBytes
    return [math]::Round($mb / 1024.0, 2)
}

function CargoRunning {
    return @(Get-Process -Name 'cargo', 'rustc' -ErrorAction SilentlyContinue).Count -gt 0
}

function Children([int]$ParentId) {
    return @(Get-CimInstance -ClassName Win32_Process -Filter "ParentProcessId = $ParentId" -ErrorAction SilentlyContinue)
}

# One process through cmd, its output redirected to $LogFile. -Watch: the memory stop line, the
# harness's peak working set and TCP connections are watched while it runs.
function Invoke-Logged([string]$Exe, [string]$Arguments, [string]$LogFile, [string]$WorkDir, [hashtable]$EnvVars, [switch]$Watch) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $env:ComSpec
    $psi.Arguments = '/d /s /c "' + (Q $Exe) + ' ' + $Arguments + ' > ' + (Q $LogFile) + ' 2>&1"'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = $WorkDir
    foreach ($name in @($psi.EnvironmentVariables.Keys)) {
        if ($name -like 'SHADOW_REPLAY_*') { $psi.EnvironmentVariables.Remove($name) }
    }
    if ($EnvVars) { foreach ($k in $EnvVars.Keys) { $psi.EnvironmentVariables[$k] = [string]$EnvVars[$k] } }
    $p = [System.Diagnostics.Process]::Start($psi)
    $started = Get-Date
    $minFree = AvailableGB
    $peak = [int64]0
    $child = $null
    $nextNet = (Get-Date).AddSeconds(60)
    $killed = $false
    while (-not $p.WaitForExit(5000)) {
        if (-not $Watch) { continue }
        $free = AvailableGB
        if ($free -lt $minFree) { $minFree = $free }
        if (-not $child) {
            $leaf = [System.IO.Path]::GetFileName($Exe)
            $child = @(Children $p.Id | Where-Object { $_.Name -ieq $leaf } | Select-Object -First 1)[0]
        }
        if ($child) {
            $proc = Get-Process -Id $child.ProcessId -ErrorAction SilentlyContinue
            if ($proc -and $proc.PeakWorkingSet64 -gt $peak) { $peak = $proc.PeakWorkingSet64 }
        }
        if ($free -lt $StopFreeGB) {
            Log ("STOP LINE: {0} GB available < {1} GB - killing the process tree {2}" -f $free, $StopFreeGB, $p.Id)
            & taskkill.exe /T /F /PID $p.Id | Out-Null
            $killed = $true
        }
        if ($child -and (Get-Date) -ge $nextNet) {
            $tcp = @(Get-NetTCPConnection -OwningProcess $child.ProcessId -ErrorAction SilentlyContinue)
            if ($tcp.Count -gt 0) {
                Log ("WARNING: the harness holds {0} TCP connection(s): {1}" -f $tcp.Count, (($tcp | ForEach-Object { '{0}:{1}' -f $_.RemoteAddress, $_.RemotePort }) -join ', '))
            }
            $nextNet = (Get-Date).AddMinutes(10)
        }
    }
    $p.WaitForExit()
    $code = $p.ExitCode
    $minutes = [math]::Round(((Get-Date) - $started).TotalMinutes, 1)
    if ($Watch) {
        Log ("  exit {0} after {1} min; lowest available {2} GB; harness peak working set {3} GB{4}" -f $code, $minutes, $minFree, [math]::Round($peak / 1GB, 2), $(if ($killed) { ' (KILLED at the stop line)' } else { '' }))
    } else {
        Log ("  exit {0} after {1} min" -f $code, $minutes)
    }
    if ($killed) { return 99 }
    return $code
}

function Python([string]$Arguments, [string]$LogFile) {
    Log "python replay_compare.py $Arguments"
    return Invoke-Logged $Python ('-X utf8 ' + (Q $Tool) + ' ' + $Arguments) $LogFile $RunOut $null
}

function Wait-Window {
    $deadline = (Get-Date).AddMinutes($MaxWaitMinutes)
    while ($true) {
        $free = AvailableGB
        $cargo = CargoRunning
        if ($free -ge $StartFreeGB -and -not $cargo) { Log ("window open: {0} GB available, no cargo" -f $free); return }
        if ((Get-Date) -ge $deadline) { Fail ("no window in {0} min: {1} GB available (need {2}), cargo running {3}" -f $MaxWaitMinutes, $free, $StartFreeGB, $cargo) }
        Start-Sleep -Seconds 30
    }
}

# ---- 1. preconditions
foreach ($root in @($OutRoot, $WorkRoot)) {
    $spelled = ([System.IO.Path]::GetFullPath($root)).TrimEnd('\').ToLowerInvariant()
    foreach ($live in @('c:\stock\state', 'c:\stock\backup', 'c:\stock\deploy', 'c:\stock\etc')) {
        if ($spelled -eq $live -or $spelled.StartsWith($live + '\')) { Fail ("{0} lies under {1}: a replay writes only into its own copies" -f $root, $live) }
    }
}
foreach ($f in @($Python, $Tool, $TagExe, $NewExe, $DeployConfig, $Operator, $Boundaries)) {
    if (-not (Test-Path -LiteralPath $f)) { Fail "missing $f" }
}
if (CargoRunning) { Fail 'cargo or rustc is running: the replay runs alone' }
Log ("==== replay compare run {0}: {1} -> {2} (pilot {3} min), arms {4}" -f $Run, $From, $Until, $PilotMinutes, ($Arms -join ' '))

# ---- 2. fingerprint before
$before = Join-Path $RunOut 'fingerprint-before.json'
if (-not (Test-Path -LiteralPath $before)) {
    $code = Python ('fingerprint --config ' + (Q $DeployConfig) + ' --out ' + (Q $before)) (Join-Path $RunOut 'fingerprint-before.log')
    if ($code -ne 0) { Fail "fingerprint before: exit $code" }
} else {
    Log "fingerprint before: kept $before"
}

# ---- 3. the arms, one at a time
foreach ($arm in $Arms) {
    $armOut = Join-Path $RunOut $arm
    $meta = Join-Path $armOut 'run_meta.json'
    if (Test-Path -LiteralPath (Join-Path $armOut 'decisions.parquet')) { Log "arm ${arm}: extracted already, skipped"; continue }
    if (Test-Path -LiteralPath $meta) { Fail "arm ${arm} was prepared but not extracted: move $armOut and its state copy aside to run it again" }
    $isNew = $arm -like 'new*'
    $tree = if ($isNew) { $NewTree } else { $TagTree }
    $exe = if ($isNew) { $NewExe } else { $TagExe }
    $a = @('prepare', '--run', $Run, '--arm', $arm, '--repo', (Q $tree), '--deploy-config', (Q $DeployConfig),
           '--operator', (Q $Operator), '--from', $From, '--until', $Until, '--step-ms', $StepMs,
           '--out-root', (Q $OutRoot), '--work-root', (Q $WorkRoot))
    if ($PilotMinutes -gt 0) { $a += @('--pilot-minutes', $PilotMinutes) }
    if ($Base) { $a += @('--base', (Q $Base)) }
    if ($LiveState) { $a += @('--live-state', (Q $LiveState)) }
    if ($LiveCopyApproved) { $a += '--live-copy-approved' }
    if ($RehearsalLog) { $a += @('--rehearsal-log', (Q $RehearsalLog)) }
    elseif ($RehearsalTargetDir) { $a += @('--rehearsal-target-dir', (Q $RehearsalTargetDir)) }
    # Every arm's own harness migrates its copy before the undeclared accounts are purged.
    $a += @('--harness-exe', (Q $exe))
    if ($isNew) {
        if ($NewStockctl) { $a += @('--stockctl', (Q $NewStockctl)) }
        if ($Retire.Count -gt 0) { $a += @('--retire') + $Retire }
    }
    New-Item -ItemType Directory -Force -Path $armOut | Out-Null
    $code = Python ($a -join ' ') (Join-Path $RunOut "prepare-$arm.log")
    if ($code -ne 0) { Fail "prepare ${arm}: exit $code (see prepare-$arm.log)" }

    $envVars = @{}
    $doc = Get-Content -Raw -LiteralPath $meta | ConvertFrom-Json
    foreach ($prop in $doc.harness_env.PSObject.Properties) { $envVars[$prop.Name] = [string]$prop.Value }
    Log ("arm {0}: {1} with {2}" -f $arm, $exe, (($envVars.Keys | Sort-Object | ForEach-Object { '{0}={1}' -f $_, $envVars[$_] }) -join ' '))
    Wait-Window
    $code = Invoke-Logged $exe '--ignored --nocapture --test-threads 1' (Join-Path $armOut 'harness.log') $armOut $envVars -Watch
    if ($code -ne 0) { Fail "arm ${arm}: the harness exit $code (see $armOut\harness.log)" }
    $steps = @(Select-String -LiteralPath (Join-Path $armOut 'harness.log') -Pattern '^(booted in|replayed in|runner step ms|venue step ms|pump step ms)' | ForEach-Object { $_.Line })
    foreach ($line in $steps) { Log "  $line" }

    $x = 'extract --run-dir ' + (Q $armOut)
    if (-not $KeepState) { $x += ' --delete-state' }
    $code = Python $x (Join-Path $RunOut "extract-$arm.log")
    if ($code -ne 0) { Fail "extract ${arm}: exit $code" }
}

# ---- 4. fingerprint after
$after = Join-Path $RunOut ('fingerprint-after-{0}.json' -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
$code = Python ('fingerprint --config ' + (Q $DeployConfig) + ' --out ' + (Q $after)) (Join-Path $RunOut 'fingerprint-after.log')
if ($code -ne 0) { Fail "fingerprint after: exit $code" }

# ---- 5. compare and determinism
$final = 0
if (($Arms -contains 'tag') -and ($Arms -contains 'new')) {
    $c = 'compare --tag ' + (Q (Join-Path $RunOut 'tag')) + ' --new ' + (Q (Join-Path $RunOut 'new')) +
         ' --boundaries ' + (Q $Boundaries) + ' --fingerprint-before ' + (Q $before) + ' --fingerprint-after ' + (Q $after) +
         ' --out ' + (Q (Join-Path $RunOut 'compare'))
    $code = Python $c (Join-Path $RunOut 'compare.log')
    if ($code -eq 1) { Log 'compare: UNEXPLAINED differences (compare\summary.json, compare\diff.parquet)' }
    elseif ($code -ne 0) { Log "compare refused or failed: exit $code (compare.log)" }
    if ($code -ne 0) { $final = 10 + $code }
}
if (($Arms -contains 'new') -and ($Arms -contains 'new2')) {
    $d = 'determinism --a ' + (Q (Join-Path $RunOut 'new')) + ' --b ' + (Q (Join-Path $RunOut 'new2')) + ' --out ' + (Q (Join-Path $RunOut 'determinism.json'))
    $code = Python $d (Join-Path $RunOut 'determinism.log')
    if ($code -ne 0) { Log "determinism: new x new2 differ (determinism.json) - run tag x tag2 to tell an old defect from a new one"; if ($final -eq 0) { $final = 20 + $code } }
}
Log "==== done, exit $final"
exit $final
