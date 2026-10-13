# Shared by the commander-center ops buttons (scripts\ops\opsbuttons; installed to C:\stock\bin\ops by
# register-ops-tasks.ps1, which an administrator runs once). Each button is a fixed script run by a Highest
# scheduled task "\STOCK\STOCK Ops <name>" that the commander center only wakes (schtasks /run); no argument
# reaches it from the page.
#
# Status: C:\stock\state\ops\<action>.json, schema stock_ops_status.v1 (2a + lead 46, 2026-10-12): written whole
# to a temp file in the same folder and renamed over the old one at every step change. Log:
# C:\stock\logs\ops\<action>-<run_id>.log (the page shows its last 40 lines). No env file is read here, and no
# secret is written to the status or the log.
#
# Windows PowerShell 5.1, ASCII only.

$PSDefaultParameterValues['Out-File:Encoding'] = 'utf8'
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Get-IsoNow { (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz') }

# One run of one action: the status document, its steps, the log and the lock.
function New-OpsRun([string]$Action, [string]$Task, [string[]]$Steps, [string]$StateRoot, [string]$LogRoot, [string]$LockName) {
    New-Item -ItemType Directory -Force -Path $StateRoot -WhatIf:$false | Out-Null
    New-Item -ItemType Directory -Force -Path $LogRoot -WhatIf:$false | Out-Null
    $runId = Get-Date -Format 'yyyyMMddTHHmmss'
    $run = [pscustomobject]@{
        Action    = $Action
        StatePath = (Join-Path $StateRoot "$Action.json")
        LockPath  = (Join-Path $StateRoot "$LockName.lock")
        Lock      = $null
        Doc       = [ordered]@{
            schema      = 'stock_ops_status.v1'
            action      = $Action
            task        = $Task
            run_id      = $runId
            state       = 'RUNNING'
            started_at  = (Get-IsoNow)
            finished_at = $null
            exit_code   = $null
            steps       = @($Steps | ForEach-Object { [ordered]@{ name = $_; state = 'pending'; at = $null; detail = '' } })
            reason      = ''
            log         = (Join-Path $LogRoot ("{0}-{1}.log" -f $Action, $runId))
        }
    }
    return $run
}

function Write-OpsLog($Run, [string]$Text) {
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Text
    [System.IO.File]::AppendAllText($Run.Doc.log, $line + "`r`n", $Utf8NoBom)
}

# The whole status document to a temp file beside it, then renamed over the old one.
function Save-OpsStatus($Run) {
    $json = $Run.Doc | ConvertTo-Json -Depth 6
    $tmp = '{0}.{1}.tmp' -f $Run.StatePath, $PID
    [System.IO.File]::WriteAllText($tmp, $json, $Utf8NoBom)
    # The status is written under -WhatIf too: it is the run's own record, not a change to the stack.
    Move-Item -LiteralPath $tmp -Destination $Run.StatePath -Force -WhatIf:$false
}

function Get-OpsStep($Run, [string]$Name) {
    $s = @($Run.Doc.steps | Where-Object { $_.name -eq $Name })
    if ($s.Count -ne 1) { throw "no step named $Name" }
    return $s[0]
}

function Set-OpsStep($Run, [string]$Name, [string]$State, [string]$Detail = '') {
    $s = Get-OpsStep $Run $Name
    $s.state = $State
    $s.at = (Get-IsoNow)
    if ($Detail) { $s.detail = $Detail }
    Write-OpsLog $Run ("[{0}] {1}{2}" -f $Name, $State, $(if ($Detail) { " - $Detail" } else { '' }))
    Save-OpsStatus $Run
}

# Only one stack action at a time: the lock is an open handle (released by the process's exit, so a crash leaves
# no stale lock); the pid inside is for the log of whoever finds it busy.
function Enter-OpsLock($Run) {
    try {
        $fs = [System.IO.File]::Open($Run.LockPath, 'OpenOrCreate', 'ReadWrite', 'None')
    } catch {
        # The lock itself is unreadable while held (no sharing): who holds it is in the .holder note beside it.
        $holder = ''
        try { $holder = [System.IO.File]::ReadAllText($Run.LockPath + '.holder').Trim() } catch { }
        return "another ops action is running ($(if ($holder) { $holder } else { 'holder unknown' }); lock $($Run.LockPath))"
    }
    $Run.Lock = $fs
    try { [System.IO.File]::WriteAllText($Run.LockPath + '.holder', "$($Run.Action) run $($Run.Doc.run_id) pid $PID since $(Get-IsoNow)", $Utf8NoBom) } catch { }
    return $null
}

# A press turned away by the lock: the status file stays the running action's, so the reason goes to its own file
# C:\stock\state\ops\<action>.refused.json (schema stock_ops_refused.v1) beside the run's log line.
function Save-OpsRefusal($Run, [string]$Reason) {
    Write-OpsLog $Run "not started: $Reason"
    $doc = [ordered]@{ schema = 'stock_ops_refused.v1'; action = $Run.Doc.action; task = $Run.Doc.task; run_id = $Run.Doc.run_id; refused_at = (Get-IsoNow); reason = $Reason; log = $Run.Doc.log }
    $path = Join-Path (Split-Path -Parent $Run.StatePath) ("{0}.refused.json" -f $Run.Doc.action)
    $tmp = '{0}.{1}.tmp' -f $path, $PID
    [System.IO.File]::WriteAllText($tmp, ($doc | ConvertTo-Json), $Utf8NoBom)
    Move-Item -LiteralPath $tmp -Destination $path -Force -WhatIf:$false
}

function Exit-OpsLock($Run) {
    if ($Run.Lock) { $Run.Lock.Dispose(); $Run.Lock = $null }
}

# The end of a run: OK or FAILED with its reason, the pending steps left as they are.
function Complete-OpsRun($Run, [int]$ExitCode, [string]$Reason = '') {
    $Run.Doc.state = $(if ($ExitCode -eq 0) { 'OK' } else { 'FAILED' })
    $Run.Doc.finished_at = (Get-IsoNow)
    $Run.Doc.exit_code = $ExitCode
    $Run.Doc.reason = $Reason
    Write-OpsLog $Run ("==== {0} exit {1}{2}" -f $Run.Doc.state, $ExitCode, $(if ($Reason) { " - $Reason" } else { '' }))
    Save-OpsStatus $Run
    Exit-OpsLock $Run
}

function Get-FreeMB { [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1KB) }

# What a restart's stop gives back, read at this instant (lead 46 2026-10-13: never a fixed number): the working set
# of the stack's own processes (stockctl, the runtime, execd) and of every process stockctl started (its collector
# and Toss reader), plus the desk serve that deploy step c takes down (-StopDesk; none when the desk is held). Each
# part is named with its pid and MB so the log shows the arithmetic.
function Get-StackReleaseMB([string[]]$CoreNames) {
    $all = @(Get-CimInstance Win32_Process)
    $core = @($all | Where-Object { $CoreNames -contains ([System.IO.Path]::GetFileNameWithoutExtension($_.Name)) })
    $coreIds = @($core | ForEach-Object { [int]$_.ProcessId })
    $ctlIds = @($core | Where-Object { $_.Name -eq 'stockctl.exe' } | ForEach-Object { [int]$_.ProcessId })
    $kids = @($all | Where-Object { $ctlIds -contains [int]$_.ParentProcessId -and $coreIds -notcontains [int]$_.ProcessId })
    $desk = @(Get-DeskServe | Where-Object { $coreIds -notcontains [int]$_.ProcessId })
    $parts = @()
    $total = [int64]0
    foreach ($p in @($core + $kids + $desk)) {
        $mb = [int64]([int64]$p.WorkingSetSize / 1MB)
        $total += $mb
        $parts += ("{0}#{1} {2} MB" -f $p.Name, $p.ProcessId, $mb)
    }
    return [pscustomobject]@{ TotalMB = $total; Parts = $parts }
}

# A native command, its output appended to the run's log line by line; the exit code back.
function Invoke-Logged($Run, [string]$Exe, [string[]]$ArgList) {
    Write-OpsLog $Run ("> {0} {1}" -f $Exe, ($ArgList -join ' '))
    & $Exe @ArgList 2>&1 | ForEach-Object { Write-OpsLog $Run ("  " + "$_") }
    return $LASTEXITCODE
}

# The installed release: the deploy stamp whose deploy-state.json names the bundle host_deployment.json serves and
# whose step h started a runner (the Shadow phase), newest first. Its commit is the release.
function Get-InstalledRelease([string]$HostDeployment, [string]$StockTmp) {
    $hd = Get-Content -LiteralPath $HostDeployment -Raw | ConvertFrom-Json
    $bundle = ([string]$hd.release_bundle).Replace('\', '/')
    $hits = @(Get-ChildItem -LiteralPath $StockTmp -Directory -Filter 'deploy-*' -ErrorAction SilentlyContinue |
        ForEach-Object {
            $f = Join-Path $_.FullName 'deploy-state.json'
            if (Test-Path -LiteralPath $f) {
                $st = Get-Content -LiteralPath $f -Raw | ConvertFrom-Json
                if (([string]$st.bundle).Replace('\', '/') -eq $bundle -and $st.runner_started -eq $true -and $st.commit) {
                    [pscustomobject]@{ Stamp = $_.Name.Substring(7); Commit = [string]$st.commit; Dir = $_.FullName; At = (Get-Item $f).LastWriteTime; State = $st }
                }
            }
        } | Sort-Object At -Descending)
    if ($hits.Count -eq 0) { return $null }
    return $hits[0]
}

# deploy.toml [identities] runtime_sid: who the audited human pipe accepts (not a secret).
function Get-RuntimeSid([string]$DeployToml) {
    $m = [regex]::Match([System.IO.File]::ReadAllText($DeployToml), '(?m)^\s*runtime_sid\s*=\s*"([^"]+)"')
    if (-not $m.Success) { return $null }
    return $m.Groups[1].Value
}

function Get-StopTimeoutMs([string]$CtlConfig) {
    $m = [regex]::Match([System.IO.File]::ReadAllText($CtlConfig.Replace('/', '\')), '(?m)^stop_timeout_ms\s*=\s*(\d+)')
    if ($m.Success) { return [int64]$m.Groups[1].Value }
    return 120000
}

# A python interpreter whose image lies under the repository (or cannot be read) is what the runtime's cutover
# inventory counts as an old trading daemon: a boot refused, READY withdrawn (rust/stock-host/src/cutover.rs).
function Get-RepoInterpreters([string]$RepoRoot) {
    $root = $RepoRoot.TrimEnd('\') + '\'
    return @(Get-CimInstance Win32_Process |
        Where-Object { $_.Name -match '^(python|pythonw|python3|pythonw3|py)\.exe$' } |
        Where-Object { -not $_.ExecutablePath -or $_.ExecutablePath.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { "{0}#{1} {2}" -f $_.Name, $_.ProcessId, $_.ExecutablePath })
}

# The audited stop of the Shadow stack (the readiness table 5.3 (A)), waited for: one STOP, sent again every
# 15 s while the runtime (the human pipe's server) is still up, until stockctl, the runtime and execd are gone -
# at most twice stop_timeout_ms + 60 s (execd held on a broker reconcile is terminated by stockctl's own exit
# path after twice the stop timeout: deploy-20261006.ps1 Stop-FirstBoot). True when they are gone.
function Stop-ShadowStack($Run, [hashtable]$P) {
    $names = $P.CoreNames
    if (@(Get-Process -Name $names -ErrorAction SilentlyContinue).Count -eq 0) { Write-OpsLog $Run 'no stack process'; return $true }
    $budget = 2 * (Get-StopTimeoutMs $P.CtlConfig) / 1000 + 60
    $stopArgs = @('stop', $P.StateDir, '--namespace', $P.Namespace, '--runtime-sid', $P.RuntimeSid, '--account', $P.Account, '--config', $P.CtlConfig)
    $t0 = Get-Date
    $last = [datetime]::MinValue
    while (((Get-Date) - $t0).TotalSeconds -lt $budget) {
        $alive = @(Get-Process -Name $names -ErrorAction SilentlyContinue)
        if ($alive.Count -eq 0) {
            Write-OpsLog $Run ("stack down after {0:N0} s" -f ((Get-Date) - $t0).TotalSeconds)
            return $true
        }
        $runtimeUp = @($alive | Where-Object { $_.ProcessName -eq $P.RuntimeName }).Count -gt 0
        if ($runtimeUp -and ((Get-Date) - $last).TotalSeconds -ge 15) {
            $last = Get-Date
            $code = Invoke-Logged $Run $P.Ctl $stopArgs
            Write-OpsLog $Run "stockctl stop exit $code"
        }
        Start-Sleep -Seconds 2
    }
    $left = @(Get-Process -Name $names -ErrorAction SilentlyContinue | ForEach-Object { "$($_.ProcessName)#$($_.Id)" })
    Write-OpsLog $Run ("still up after {0} s: {1}" -f $budget, ($left -join ', '))
    return $false
}

# The \STOCK\ tasks the runner's inputs run under (step m of the deploy): one per --phase.
function Get-ShadowInputTaskNames {
    $out = @()
    foreach ($phase in @('kr_status_hot', 'disclosures_kr', 'disclosures_us')) {
        $hits = @(Get-ScheduledTask -TaskPath '\STOCK\' -ErrorAction SilentlyContinue |
            Where-Object { (@($_.Actions | ForEach-Object { [string]$_.Arguments }) -join ' ') -match "--phase $phase(\s|$)" })
        if ($hits.Count -ne 1) { throw "--phase ${phase}: $($hits.Count) task(s) under \STOCK\" }
        $out += $hits[0].TaskName
    }
    return $out
}

# ---- the staged deployment's promotion (lead 46 2026-10-13: the morning universe refresh)
#
# `deploy init --stage` (02) writes the documents init would write into output_dir - byte for byte, the live paths
# embedded - into <output_dir>\staged\ with stage_manifest.json (deploy_stage.v1): `files` (name, sha256 of the staged
# bytes), `base` (name, the live file's sha256 when staged, null = absent) and `removes` (live files the new set no
# longer has). Promoted after the restart's stop and before its boot, all or nothing:
#   no manifest -> nothing to promote; a staged file off its sha or a live file off its base (an install or an edit
#   since) -> not promoted, the stage left as it is; else every live file is backed up to promote-backup\<run_id>\,
#   each staged file copied beside its target and moved over it (MoveFileEx REPLACE_EXISTING), the removed ones moved
#   into the backup, and every live file checked against `files` - any failure restores the whole backup and the
#   runner boots on the old set (it keeps saying UNIVERSE_REFRESH_PENDING). A promoted stage is renamed
#   promoted-<run_id>, so it cannot be promoted twice.
# Returns @{ State = 'NONE' | 'PROMOTED' | 'SKIPPED' | 'FAILED'; Detail = '...' }; never throws.
# .NET directly, not Get-FileHash: that cmdlet's module does not load in a Windows PowerShell 5.1 started from a
# PowerShell 7 environment (its PSModulePath), and the hash must not depend on who started the task.
function Get-FileSha([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try { return (($sha.ComputeHash($stream) | ForEach-Object { $_.ToString('x2') }) -join '') } finally { $stream.Dispose(); $sha.Dispose() }
}
function Invoke-StagePromotion($Run, [string]$OutputDir, [switch]$WhatIfOnly) {
    $staged = Join-Path $OutputDir 'staged'
    $manifestPath = Join-Path $staged 'stage_manifest.json'
    if (-not (Test-Path -LiteralPath $manifestPath)) { return @{ State = 'NONE'; Detail = "no staged deployment ($manifestPath)" } }
    try {
        $m = [System.IO.File]::ReadAllText($manifestPath) | ConvertFrom-Json
    } catch {
        return @{ State = 'SKIPPED'; Detail = "stage_manifest.json unreadable: $($_.Exception.Message)" }
    }
    if ($m.schema -ne 'deploy_stage.v1') { return @{ State = 'SKIPPED'; Detail = "stage_manifest.json schema '$($m.schema)' is not deploy_stage.v1" } }
    $files = @($m.files)
    if ($files.Count -eq 0) { return @{ State = 'SKIPPED'; Detail = 'stage_manifest.json names no file' } }
    $names = @($files | ForEach-Object { [string]$_.name })
    foreach ($n in @($names + @($m.removes | Where-Object { $_ }))) {
        if ($n -notmatch '^[A-Za-z0-9_.-]+$' -or $n -eq 'stage_manifest.json') { return @{ State = 'SKIPPED'; Detail = "stage_manifest.json names '$n', not a plain document name" } }
    }
    foreach ($f in $files) {
        $sha = Get-FileSha (Join-Path $staged $f.name)
        if ($sha -ne ([string]$f.sha256).ToLowerInvariant()) { return @{ State = 'SKIPPED'; Detail = "staged $($f.name) is $sha, the manifest says $($f.sha256)" } }
    }
    foreach ($b in @($m.base)) {
        $live = Get-FileSha (Join-Path $OutputDir $b.name)
        $want = if ($null -eq $b.sha256) { $null } else { ([string]$b.sha256).ToLowerInvariant() }
        if ($live -ne $want) { return @{ State = 'SKIPPED'; Detail = "live $($b.name) is $live, staged against $want (changed since the stage)" } }
    }
    $removes = @($m.removes | Where-Object { $_ })
    if ($WhatIfOnly) { return @{ State = 'SKIPPED'; Detail = ("WhatIf: would promote {0}{1}" -f ($names -join ', '), $(if ($removes.Count) { '; remove ' + ($removes -join ', ') } else { '' })) } }
    $backup = Join-Path $OutputDir ('promote-backup\' + $Run.Doc.run_id)
    $touched = @()
    try {
        New-Item -ItemType Directory -Force $backup | Out-Null
        foreach ($n in @($names + $removes | Sort-Object -Unique)) {
            $live = Join-Path $OutputDir $n
            if (Test-Path -LiteralPath $live) { Copy-Item -LiteralPath $live -Destination (Join-Path $backup $n) -Force }
        }
        foreach ($n in $names) {
            $tmp = Join-Path $OutputDir ($n + '.promote-tmp')
            Copy-Item -LiteralPath (Join-Path $staged $n) -Destination $tmp -Force
            $touched += $n
            Move-Item -LiteralPath $tmp -Destination (Join-Path $OutputDir $n) -Force
        }
        foreach ($n in $removes) {
            $live = Join-Path $OutputDir $n
            if (Test-Path -LiteralPath $live) { $touched += $n; Remove-Item -LiteralPath $live -Force }
        }
        foreach ($f in $files) {
            $sha = Get-FileSha (Join-Path $OutputDir $f.name)
            if ($sha -ne ([string]$f.sha256).ToLowerInvariant()) { throw "after the move $($f.name) is $sha, not $($f.sha256)" }
        }
        Rename-Item -LiteralPath $staged -NewName ('promoted-' + $Run.Doc.run_id)
        return @{ State = 'PROMOTED'; Detail = ("promoted {0}{1}; backup {2}" -f ($names -join ', '), $(if ($removes.Count) { '; removed ' + ($removes -join ', ') } else { '' }), $backup) }
    } catch {
        $why = $_.Exception.Message
        $restored = @()
        foreach ($n in $touched) {
            $saved = Join-Path $backup $n
            $live = Join-Path $OutputDir $n
            try {
                if (Test-Path -LiteralPath $saved) { Copy-Item -LiteralPath $saved -Destination $live -Force } elseif (Test-Path -LiteralPath $live) { Remove-Item -LiteralPath $live -Force }
                $restored += $n
            } catch { $why += "; restore of $n failed: $($_.Exception.Message)" }
            Remove-Item -LiteralPath ($live + '.promote-tmp') -Force -ErrorAction SilentlyContinue
        }
        return @{ State = 'FAILED'; Detail = ("PROMOTE_FAILED {0}; restored {1} from {2}" -f $why, ($restored -join ', '), $backup) }
    }
}

# ---- the desk (stock-surface serve on 127.0.0.1:9120; its own copy C:\stock\bin\desk\stock-surface.exe)

# The serve process by its command line, and the process listening on 9120 - the command line of an elevated
# desk is unreadable from an unelevated process (both are found from the elevated task).
function Get-DeskServe {
    $byCmd = @(Get-CimInstance Win32_Process -Filter "Name='stock-surface.exe'" | Where-Object { $_.CommandLine -and $_.CommandLine -match ' serve ' })
    $ids = @($byCmd | ForEach-Object { $_.ProcessId })
    $listen = @(Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort 9120 -State Listen -ErrorAction SilentlyContinue | ForEach-Object { [int]$_.OwningProcess })
    foreach ($id in $listen) {
        if ($ids -notcontains $id) {
            $p = Get-CimInstance Win32_Process -Filter "ProcessId=$id"
            if ($p -and $p.Name -eq 'stock-surface.exe') { $byCmd += $p; $ids += $id }
        }
    }
    return @($byCmd)
}

function Test-DeskHealth([string]$Url = 'http://127.0.0.1:9120/api/v1/health') {
    try { return ((Invoke-WebRequest $Url -UseBasicParsing -TimeoutSec 10).StatusCode -eq 200) } catch { return $false }
}

# Started as the watchdog starts it: headless, not a child of this run (desk-serve.cmd, as installed).
function Start-DeskServe($Run, [string]$DeskCmd, [int]$WaitSeconds = 180) {
    Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\conhost.exe') -ArgumentList '--headless', 'cmd.exe', '/c', $DeskCmd -WindowStyle Hidden
    $t0 = Get-Date
    while (((Get-Date) - $t0).TotalSeconds -lt $WaitSeconds) {
        Start-Sleep -Seconds 5
        if (Test-DeskHealth) { Write-OpsLog $Run ("desk 9120 healthy after {0:N0} s" -f ((Get-Date) - $t0).TotalSeconds); return $true }
    }
    return $false
}

# The desk hold (ops desk-stop): the watchdog revives 9120 whenever it is unreachable (stack-watchdog.ps1), and the
# installed watchdog knows no hold, so desk-stop disables the watchdog and leaves this marker; desk-start and
# desk-restart clear it and enable the watchdog again, and shadow-start/restart leave the desk down while it is held.
function Get-DeskHoldPath([string]$StateRoot) { return (Join-Path $StateRoot 'desk-hold.json') }

# Whether the installed watchdog honours the hold (SB-39: it names desk-hold.json). Then a held desk needs no
# watchdog off - the runner stays guarded; before that release the hold has to turn the watchdog off.
function Test-WatchdogKnowsHold([string]$Watchdog = 'C:\stock\bin\stack-watchdog.ps1') {
    if (-not (Test-Path -LiteralPath $Watchdog)) { return $false }
    return ([System.IO.File]::ReadAllText($Watchdog)).Contains('desk-hold.json')
}

# ---- the paper accounts: a holding or a working order there means a stop could leave a protective exit undone

# Get-PaperHoldingReason (fail-closed, review F-2) lives in deploy\paper-holding.ps1, shared with the deploy
# script's -Rollback: beside this file in the pinned copy (C:\stock\bin\ops\deploy\), one folder up in the
# repository (scripts\ops\deploy\). Neither found = every call refuses.
$PaperHoldingScript = @((Join-Path $PSScriptRoot 'deploy\paper-holding.ps1'), (Join-Path $PSScriptRoot '..\deploy\paper-holding.ps1')) |
    Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if ($PaperHoldingScript) {
    . $PaperHoldingScript
} else {
    function Get-PaperHoldingReason([string]$StateDirWin, [string]$Python, [string]$ShadowConfig) {
        return ("deploy\paper-holding.ps1 is missing beside {0} - the paper holdings cannot be read; not stopping blind" -f $PSScriptRoot)
    }
}

# ---- the standalone collector and Toss reader take over once stockctl is gone (collector_standalone.py: within
# 30 s while their tasks are enabled). True when a stock-stream.exe and a stock-broker-view.exe run whose parent is
# a collector_standalone.py supervisor.
function Wait-StandaloneTakeover($Run, [int]$WaitSeconds = 180) {
    $t0 = Get-Date
    while (((Get-Date) - $t0).TotalSeconds -lt $WaitSeconds) {
        $sup = @(Get-CimInstance Win32_Process -Filter "Name='python.exe'" | Where-Object { $_.CommandLine -match 'collector_standalone\.py' } | ForEach-Object { $_.ProcessId })
        $kids = @(Get-CimInstance Win32_Process | Where-Object { $_.Name -in @('stock-stream.exe', 'stock-broker-view.exe') -and $sup -contains $_.ParentProcessId })
        $names = @($kids | ForEach-Object { $_.Name } | Sort-Object -Unique)
        if ($names -contains 'stock-stream.exe' -and $names -contains 'stock-broker-view.exe') {
            Write-OpsLog $Run ("standalone took over after {0:N0} s: {1}" -f ((Get-Date) - $t0).TotalSeconds, (($kids | ForEach-Object { "$($_.Name)#$($_.ProcessId)" }) -join ', '))
            return $true
        }
        Start-Sleep -Seconds 5
    }
    return $false
}

# The last JSON line of `event` in the stack log from byte `offset` on (a rotated log is read from its start).
function Get-StackEvents([string]$StackLog, [long]$Offset, [string[]]$Events) {
    if (-not (Test-Path -LiteralPath $StackLog)) { return @() }
    $len = (Get-Item -LiteralPath $StackLog).Length
    $from = $(if ($len -lt $Offset) { 0 } else { $Offset })
    $fs = [System.IO.File]::Open($StackLog, 'Open', 'Read', 'ReadWrite')
    try { [void]$fs.Seek($from, 'Begin'); $text = (New-Object System.IO.StreamReader($fs)).ReadToEnd() } finally { $fs.Dispose() }
    $out = @()
    foreach ($line in ($text -split "`r?`n")) {
        if (-not $line.StartsWith('{')) { continue }
        foreach ($e in $Events) {
            if ($line.Contains('"event":"' + $e + '"')) {
                try { $out += [pscustomobject]@{ Event = $e; Doc = ($line | ConvertFrom-Json) } } catch { }
            }
        }
    }
    return $out
}
