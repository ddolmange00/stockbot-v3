<#
.SYNOPSIS
  Ops buttons "\STOCK\STOCK Ops shadow start" (-Mode start) and "\STOCK\STOCK Ops shadow restart" (-Mode restart):
  the Shadow runner stack (stockctl) of the installed, activated release up again.

.DESCRIPTION
  start   = from a stopped runner (after "shadow stop", or after a reboot whose logon line was held).
  restart = a serving runner stopped (audited) and started again - for a change only a start reads, e.g. execd
            reading an env file again (the paper runbook S5).

  Order: precheck (nothing touched) -> [restart: watchdog off -> audited stop, waited for -> the staged deployment
  promoted (deploy init --stage, all or nothing; stockctl deploy promote)] -> the deploy script's
  steps b,c,g,h (watchdog and desk_sections off, no process - the standalone collector and Toss reader stopped and
  started again at the end, the desk serve stopped -, warm, the runner started until SERVING) -> j (desk) -> k
  (watchdog on) -> m,n,l (runner inputs on, logon runner line, summary - each a no-op when already so) -> settle
  (the execd tape backlog cleared; the paper venue and account read back, reported).

  The desk: the runner's boot refuses a desk serve process (deploy step h; on 09-29 execd's lease health failed
  under the desk's load), so these buttons take the desk down for the boot and bring it back in j - unless the
  desk is held ("desk stop"): then j and k are skipped, the desk stays down and the watchdog stays off.

  Every deploy step runs from the pinned copy of the deploy folder in the admin-only ops folder, with the
  installed release's stamp and commit (from host_deployment.json, never typed), appending to that release's
  deploy log and state. The precheck stops before anything changes: the installed release found, the runner
  serving (restart) or down (start), no repository python (the runtime would refuse to boot), enough physical
  memory for the boot, and for restart no paper holding or working order (REFUSED, no force option - the boot
  leaves them without a protective exit for minutes: kill first; Get-PaperHoldingReason, fail-closed, review F-2
  2026-10-13).

  Memory (lead 46 2026-10-13): the boot needs -BootPeakMB (the measured boot peak: a runner boot took the host down
  by up to 5.6 GB, readiness table 5.1-9, until the release rehearsal measures it) plus -HeadroomMB. start: free
  memory now >= that. restart: judged once, before anything stops - free memory now + what the stop gives back
  (Get-StackReleaseMB: the working sets, read at that instant, of stockctl, the runtime, execd, the processes
  stockctl started and the desk serve step c takes down) >= that; every part is logged. Never judged after the stop:
  a stopped runner that then would not boot stays down with its protective exits. After the stop the free memory
  is measured again and only recorded (an ALARM line when short; the boot goes on - the same binaries ran in that
  memory a moment ago).

  Status C:\stock\state\ops\shadow-<mode>.json (stock_ops_status.v1), log C:\stock\logs\ops\shadow-<mode>-<run_id>.log.
  Exit 0 = OK; 1 = FAILED. With -WhatIf every change is logged and none is made.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [Parameter(Mandatory = $true)][ValidateSet('start', 'restart')][string]$Mode,
    [string]$OpsDir = '',
    [string]$StateRoot = 'C:\stock\state\ops',
    [string]$LogRoot = 'C:\stock\logs\ops',
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    [string]$StockTmp = 'C:\stock\tmp',
    [string]$HostDeployment = 'C:\stock\deploy\host_deployment.json',
    [string]$DeployToml = 'C:\stock\etc\deploy.toml',
    [string]$Ctl = 'C:\stock\bin\stockctl.exe',
    [string]$CtlConfig = 'C:/stock/deploy/stockctl.toml',
    [string]$StateDir = 'C:/stock/state',
    [string]$Python = 'C:\stock\venv-desk\Scripts\python.exe',
    [string]$ShadowConfig = 'C:\stock\deploy\shadow_config.json',
    [string]$Namespace = 'stockbot-shadow',
    [string]$Account = 'KR-PAPER-1',
    [string]$StackLog = 'C:\stock\logs\stack.log',
    [string[]]$CoreNames = @('stockctl', 'stock-runtime', 'stock-execd'),
    [string]$RuntimeName = 'stock-runtime',
    [string]$DeployScript = '',
    [int]$BootPeakMB = 5600,
    [int]$HeadroomMB = 1000,
    [int]$SettleSeconds = 600
)
$ErrorActionPreference = 'Stop'
# $PSScriptRoot is empty in a Windows PowerShell 5.1 parameter default.
if (-not $OpsDir) { $OpsDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
. (Join-Path $OpsDir 'ops-common.ps1')
if (-not $DeployScript) { $DeployScript = Join-Path $OpsDir 'deploy\deploy-20261006.ps1' }
$action = "shadow-$Mode"
$Steps = @('precheck')
if ($Mode -eq 'restart') { $Steps += @('watchdog-off', 'runner-stop', 'promote') }
$Steps += @('runner-start', 'desk-start', 'watchdog-on', 'inputs-and-logon', 'settle')
$run = New-OpsRun $action "\STOCK\STOCK Ops shadow $Mode" $Steps $StateRoot $LogRoot 'stack'
$busy = Enter-OpsLock $run
if ($busy) {
    # The run that holds the lock owns the status file: only this run's log says why it did not start.
    Save-OpsRefusal $run $busy
    exit 1
}
Save-OpsStatus $run
Write-OpsLog $run ("==== {0} run {1} (WhatIf={2})" -f $action, $run.Doc.run_id, [bool]$WhatIfPreference)
$current = 'precheck'
try {
    # ---- precheck: nothing changes before every check holds
    Set-OpsStep $run 'precheck' 'running'
    $rel = Get-InstalledRelease $HostDeployment $StockTmp
    if (-not $rel) { throw "no deploy stamp in $StockTmp names the bundle $HostDeployment serves with a started runner" }
    if (-not (Test-Path -LiteralPath $DeployScript)) { throw "missing $DeployScript (run register-ops-tasks.ps1 as an administrator)" }
    $health = $null
    try { $health = (& $Ctl health $StateDir --config $CtlConfig --json 2>$null | Out-String) | ConvertFrom-Json } catch { }
    $phase = if ($health -and $health.documents.stockctl) { [string]$health.documents.stockctl.phase } else { '' }
    $coreUp = @(Get-Process -Name $CoreNames -ErrorAction SilentlyContinue).Count -gt 0
    if ($Mode -eq 'restart' -and -not ($coreUp -and $phase -eq 'SERVING')) { throw "restart needs a serving runner; stockctl is '$phase' (processes up: $coreUp) - use shadow start" }
    if ($Mode -eq 'start' -and $coreUp) { throw "start needs the runner down; stockctl is '$phase' with its processes up - use shadow restart" }
    $sid = $null
    if ($Mode -eq 'restart') {
        $sid = Get-RuntimeSid $DeployToml
        if (-not $sid) { throw "no [identities] runtime_sid in $DeployToml" }
        # A restart takes the stack down for the whole boot: a paper holding or working order would have no
        # protective exit meanwhile (review F-2). Same check, same refusal as shadow stop.
        $paper = Get-PaperHoldingReason $StateDir.Replace('/', '\') $Python $ShadowConfig
        if ($paper) { throw "REFUSED: $paper" }
    }
    $repoPy = Get-RepoInterpreters $Repo
    if ($repoPy.Count -gt 0) { throw ("repository python running (the runtime would refuse to boot): " + ($repoPy -join '; ')) }
    $free = Get-FreeMB
    $needed = $BootPeakMB + $HeadroomMB
    if ($Mode -eq 'restart') {
        $release = Get-StackReleaseMB $CoreNames
        Write-OpsLog $run ("memory: free now {0} MB + the stop gives back {1} MB ({2}) = {3} MB / needed {4} MB (boot peak {5} + headroom {6})" -f
            $free, $release.TotalMB, ($release.Parts -join ', '), ($free + $release.TotalMB), $needed, $BootPeakMB, $HeadroomMB)
        if (($free + $release.TotalMB) -lt $needed) { throw ("memory: free now {0} MB + the stop gives back {1} MB = {2} MB / needed {3} MB (boot peak {4} + headroom {5}) - nothing was touched; close what can be closed and press again" -f $free, $release.TotalMB, ($free + $release.TotalMB), $needed, $BootPeakMB, $HeadroomMB) }
    } else {
        Write-OpsLog $run ("memory: free now {0} MB / needed {1} MB (boot peak {2} + headroom {3})" -f $free, $needed, $BootPeakMB, $HeadroomMB)
        if ($free -lt $needed) { throw "memory: free now $free MB / needed $needed MB (boot peak $BootPeakMB + headroom $HeadroomMB) - nothing was touched; close what can be closed and press again" }
    }
    $held = Test-Path -LiteralPath (Get-DeskHoldPath $StateRoot)
    Set-OpsStep $run 'precheck' 'done' ("release {0} stamp {1}; stockctl {2}; free {3} MB{4}" -f $rel.Commit.Substring(0, 8), $rel.Stamp, $(if ($phase) { $phase } else { 'down' }), $free, $(if ($held) { '; desk held (stays down)' } else { '' }))
    $deployArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $DeployScript, '-Stamp', $rel.Stamp, '-Commit', $rel.Commit, '-Repo', $Repo, '-StopDesk', '-ShadowStart')
    # The pinned standalone script (register-ops-tasks.ps1), not C:\stock\bin's, which any signed-in user can edit.
    $standalone = Join-Path $OpsDir 'deploy\register-collector-standalone.ps1'
    if (Test-Path -LiteralPath $standalone) { $deployArgs += @('-StandaloneScript', $standalone) }
    if ($WhatIfPreference) { $deployArgs += '-WhatIf' }
    $ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'

    if ($Mode -eq 'restart') {
        # The watchdog leaves a STOPPED runner alone, but nothing is left to chance mid-restart.
        $current = 'watchdog-off'
        Set-OpsStep $run $current 'running'
        if ($PSCmdlet.ShouldProcess('\STOCK\STOCK Stack watchdog', 'disable')) { Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog' | Out-Null }
        Set-OpsStep $run $current 'done'

        $current = 'runner-stop'
        Set-OpsStep $run $current 'running'
        if ($PSCmdlet.ShouldProcess("stockctl stop --account $Account", 'audited stop')) {
            $ok = Stop-ShadowStack $run @{ CoreNames = $CoreNames; RuntimeName = $RuntimeName; Ctl = $Ctl; CtlConfig = $CtlConfig; StateDir = $StateDir; Namespace = $Namespace; RuntimeSid = $sid; Account = $Account }
            if (-not $ok) { throw 'the stack did not stop within twice its stop timeout + 60 s - nothing was started; the watchdog stays off; see the log' }
        }
        # Recorded, never judged (lead 46): the desk serve still up here goes down in step c, before the boot.
        $after = Get-FreeMB
        $deskMB = [int64]0
        foreach ($d in @(Get-DeskServe)) { $deskMB += [int64]([int64]$d.WorkingSetSize / 1MB) }
        $line = "memory after the stop: free {0} MB + the desk serve step c takes down {1} MB = {2} MB / boot needs {3} MB" -f $after, $deskMB, ($after + $deskMB), $needed
        if (($after + $deskMB) -lt $needed) { $line = "ALARM $line - short; the boot goes on (the same binaries ran in this memory a moment ago)" }
        Write-OpsLog $run $line
        Set-OpsStep $run $current 'done' $line

        # The staged deployment (deploy init --stage, the morning universe refresh) promoted all or nothing while the
        # stack is down, by the installed release's own tested command (02: `stockctl deploy promote`, deploy_stage.v1):
        # NO_STAGE, STAGE_MISMATCH and BASE_MISMATCH change nothing; PROMOTE_FAILED restored the backup. Anything but a
        # promotion = the boot runs on the set in place and the runner keeps saying UNIVERSE_REFRESH_PENDING; the boot
        # goes on either way.
        $current = 'promote'
        Set-OpsStep $run $current 'running'
        $outputDir = Split-Path -Parent $HostDeployment
        if ($PSCmdlet.ShouldProcess("stockctl deploy promote $outputDir --run-id $($run.Doc.run_id)", 'promote the staged deployment')) {
            # Its refusals are on stderr: under 'Stop' Windows PowerShell 5.1 would throw them (NativeCommandError) and
            # this run would end with the stack down. Nothing here may keep the boot from going on.
            $previous = $ErrorActionPreference
            $ErrorActionPreference = 'Continue'
            try {
                $promoted = @(& $Ctl deploy promote $outputDir --run-id $run.Doc.run_id 2>&1 | ForEach-Object { "$_" })
                $code = $LASTEXITCODE
            } catch {
                $promoted = @("promote could not run: $($_.Exception.Message)")
                $code = -1
            } finally {
                $ErrorActionPreference = $previous
            }
            foreach ($l in $promoted) { Write-OpsLog $run ("  " + $l) }
            Set-OpsStep $run $current 'done' ("exit {0}: {1} - the boot goes on" -f $code, $(if ($promoted.Count) { $promoted[-1] } else { 'no output' }))
        } else {
            Set-OpsStep $run $current 'done' 'WhatIf: not promoted'
        }
    }
    $offset = if (Test-Path -LiteralPath $StackLog) { (Get-Item -LiteralPath $StackLog).Length } else { 0 }

    $current = 'runner-start'
    Set-OpsStep $run $current 'running'
    $code = Invoke-Logged $run $ps ($deployArgs + @('-Step', 'b,c,g,h'))
    if ($code -ne 0) { throw "deploy steps b,c,g,h exit $code - see the log ('Resume with -Step ...')" }
    Set-OpsStep $run $current 'done'

    $current = 'desk-start'
    Set-OpsStep $run $current 'running'
    if ($held) {
        Set-OpsStep $run $current 'done' 'skipped: the desk is held (desk stop) - desk start brings it back'
    } else {
        $code = Invoke-Logged $run $ps ($deployArgs + @('-Step', 'j'))
        if ($code -ne 0) { throw "deploy step j (desk) exit $code - the runner is serving; see the log" }
        Set-OpsStep $run $current 'done'
    }

    $current = 'watchdog-on'
    Set-OpsStep $run $current 'running'
    if ($held -and -not (Test-WatchdogKnowsHold)) {
        Set-OpsStep $run $current 'done' 'skipped: the desk is held and the installed watchdog would bring 9120 back; desk start enables it'
    } else {
        $code = Invoke-Logged $run $ps ($deployArgs + @('-Step', 'k'))
        if ($code -ne 0) { throw "deploy step k (watchdog) exit $code - the runner is serving; see the log" }
        Set-OpsStep $run $current 'done'
    }

    $current = 'inputs-and-logon'
    Set-OpsStep $run $current 'running'
    $code = Invoke-Logged $run $ps ($deployArgs + @('-Step', 'm,n,l'))
    if ($code -ne 0) { throw "deploy steps m,n,l exit $code - the runner is serving; see the log" }
    Set-OpsStep $run $current 'done'

    # ---- settle: the execd tape backlog cleared, the paper venue and account read back (reported, not judged)
    $current = 'settle'
    Set-OpsStep $run $current 'running'
    if ($WhatIfPreference) {
        Set-OpsStep $run $current 'done' 'WhatIf: not waited'
    } else {
        $t0 = Get-Date
        $cleared = $false
        $lastBacklog = $null
        while (((Get-Date) - $t0).TotalSeconds -lt $SettleSeconds) {
            $states = @(Get-StackEvents $StackLog $offset @('SHADOW_EXECD_STATE'))
            if ($states.Count -gt 0) {
                $last = $states[-1].Doc
                $lastBacklog = $last.tape_backlog
                if ($last.levels -and $last.levels.tape_backlog -eq $false) { $cleared = $true; break }
            }
            Start-Sleep -Seconds 10
        }
        # Every venue from execd's status file (rewritten at every broker read); the PAPER_VENUE_STATUS line is
        # written only when a status changes (FIX-1025 B1(a)), so a quiet start leaves none to read.
        $acct = @(Get-StackEvents $StackLog $offset @('PAPER_ACCOUNT_STATUS') | Select-Object -Last 1)
        $venueFile = Join-Path $StateDir 'paper-execd\paper_venue_status.json'
        $venueDoc = $null; $venueWhy = 'no paper_venue_status.json'
        if (Test-Path -LiteralPath $venueFile) {
            try { $venueDoc = Get-Content -LiteralPath $venueFile -Raw -Encoding UTF8 | ConvertFrom-Json } catch { $venueWhy = "paper_venue_status.json unreadable: $($_.Exception.Message)" }
        }
        $venues = @(if ($venueDoc) { @($venueDoc.venues) | Where-Object { $_ } })
        $pv = if ($venues.Count) { ($venues | ForEach-Object { "venue {0} {1} order_capability={2} degraded=[{3}]" -f $_.account_id, $_.state, $_.order_capability, ((@($_.degraded) | ForEach-Object { "$_" }) -join '; ') }) -join '; ' } else { "venue: $venueWhy" }
        $pa = if ($acct.Count) { $d = $acct[0].Doc; "account {0} {1} {2}" -f $d.account_id, $d.state, $d.reason_code } else { 'account: no PAPER_ACCOUNT_STATUS since the start' }
        Write-OpsLog $run $pv
        Write-OpsLog $run $pa
        if (-not $cleared) {
            Set-OpsStep $run $current 'failed' ("tape backlog not cleared in {0} s (last {1}); {2}; {3}" -f $SettleSeconds, $lastBacklog, $pv, $pa)
            throw "the runner is serving, but the execd tape backlog did not clear within $SettleSeconds s - see SHADOW_EXECD_STATE in $StackLog"
        }
        Set-OpsStep $run $current 'done' ("backlog cleared after {0:N0} s; {1}; {2}" -f ((Get-Date) - $t0).TotalSeconds, $pv, $pa)
    }
    Complete-OpsRun $run 0
    exit 0
} catch {
    $why = "$($_.Exception.Message)"
    try { if ((Get-OpsStep $run $current).state -ne 'failed') { Set-OpsStep $run $current 'failed' $why } } catch { }
    Complete-OpsRun $run 1 $why
    exit 1
}
