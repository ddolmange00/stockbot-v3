<#
.SYNOPSIS
  Ops button "\STOCK\STOCK Ops shadow stop": the readiness table's 5.3 (A) - the Shadow runner stack down, data,
  release and desk kept, the data collection carried on by the standalone collector and Toss reader.

.DESCRIPTION
  For an operations problem (bad data, overload, a judgement on hold). The databases stay at the release's
  generation; the next start is "\STOCK\STOCK Ops shadow start". Order:
    precheck     the installed release, the runner serving, the held logon line of its stamp, the runner-input
                 tasks; REFUSED (no force option) while a paper account holds a position or a working order - a
                 stop would halt its protective exits: kill first (the desk's kill command)
    watchdog-off the watchdog off while the stack comes down
    runner-stop  the audited stop, waited for (at most twice the stop timeout + 60 s)
    inputs-off   kr_status_hot, disclosures_kr, disclosures_us off (they feed only the runner)
    logon-hold   stack-boot.cmd's runner line held again (the copy the release's step n kept): a logon starts no runner
    watchdog-on  the watchdog on: it leaves a STOPPED runner alone and keeps the desk up
    takeover     the standalone collector and Toss reader running again under their own supervisors
                 (stock-standalone.exe takes over within 30 s of stockctl's exit): the minute bars keep accruing
  The desk is not touched.

  Status C:\stock\state\ops\shadow-stop.json (stock_ops_status.v1), log C:\stock\logs\ops\shadow-stop-<run_id>.log.
  Exit 0 = OK; 1 = FAILED or refused. With -WhatIf every change is logged and none is made.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$OpsDir = '',
    [string]$StateRoot = 'C:\stock\state\ops',
    [string]$LogRoot = 'C:\stock\logs\ops',
    [string]$StockTmp = 'C:\stock\tmp',
    [string]$HostDeployment = 'C:\stock\deploy\host_deployment.json',
    [string]$DeployToml = 'C:\stock\etc\deploy.toml',
    [string]$Ctl = 'C:\stock\bin\stockctl.exe',
    [string]$CtlConfig = 'C:/stock/deploy/stockctl.toml',
    [string]$StateDir = 'C:/stock/state',
    [string]$Namespace = 'stockbot-shadow',
    [string]$Account = 'KR-SHADOW-1',
    [string]$StackBoot = 'C:\stock\bin\stack-boot.cmd',
    [string]$Python = 'C:\stock\venv-desk\Scripts\python.exe',
    [string]$ShadowConfig = 'C:\stock\deploy\shadow_config.json',
    [string[]]$CoreNames = @('stockctl', 'stock-runtime', 'stock-execd'),
    [string]$RuntimeName = 'stock-runtime',
    [int]$TakeoverSeconds = 180
)
$ErrorActionPreference = 'Stop'
# $PSScriptRoot is empty in a Windows PowerShell 5.1 parameter default.
if (-not $OpsDir) { $OpsDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
. (Join-Path $OpsDir 'ops-common.ps1')
$watchdogOff = $false
$stopTimedOut = $false
$Steps = @('precheck', 'watchdog-off', 'runner-stop', 'inputs-off', 'logon-hold', 'watchdog-on', 'takeover')
$run = New-OpsRun 'shadow-stop' '\STOCK\STOCK Ops shadow stop' $Steps $StateRoot $LogRoot 'stack'
$busy = Enter-OpsLock $run
if ($busy) { Save-OpsRefusal $run $busy; exit 1 }
Save-OpsStatus $run
Write-OpsLog $run ("==== shadow-stop run {0} (WhatIf={1})" -f $run.Doc.run_id, [bool]$WhatIfPreference)
$current = 'precheck'
try {
    Set-OpsStep $run 'precheck' 'running'
    $rel = Get-InstalledRelease $HostDeployment $StockTmp
    if (-not $rel) { throw "no deploy stamp in $StockTmp names the bundle $HostDeployment serves with a started runner" }
    if (@(Get-Process -Name $CoreNames -ErrorAction SilentlyContinue).Count -eq 0) { throw 'the runner stack is not running - nothing to stop' }
    $sid = Get-RuntimeSid $DeployToml
    if (-not $sid) { throw "no [identities] runtime_sid in $DeployToml" }
    $held = [string]$rel.State.stack_boot_held
    if (-not $held -or -not (Test-Path -LiteralPath $held)) { throw "the held logon line of stamp $($rel.Stamp) is missing ($held)" }
    $inputs = Get-ShadowInputTaskNames
    $paper = Get-PaperHoldingReason $StateDir.Replace('/', '\') $Python $ShadowConfig
    if ($paper) { throw "REFUSED: $paper" }
    Set-OpsStep $run 'precheck' 'done' ("release {0} stamp {1}; no paper holding or working order" -f $rel.Commit.Substring(0, 8), $rel.Stamp)

    $current = 'watchdog-off'
    Set-OpsStep $run $current 'running'
    if ($PSCmdlet.ShouldProcess('\STOCK\STOCK Stack watchdog', 'disable')) { Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog' | Out-Null }
    $watchdogOff = $true
    Set-OpsStep $run $current 'done'

    $current = 'runner-stop'
    Set-OpsStep $run $current 'running'
    if ($PSCmdlet.ShouldProcess("stockctl stop --account $Account", 'audited stop')) {
        $ok = Stop-ShadowStack $run @{ CoreNames = $CoreNames; RuntimeName = $RuntimeName; Ctl = $Ctl; CtlConfig = $CtlConfig; StateDir = $StateDir; Namespace = $Namespace; RuntimeSid = $sid; Account = $Account }
        if (-not $ok) { $stopTimedOut = $true; throw 'the stack did not stop within twice its stop timeout + 60 s - the watchdog stays off; see the log' }
    }
    Set-OpsStep $run $current 'done'

    $current = 'inputs-off'
    Set-OpsStep $run $current 'running'
    foreach ($name in $inputs) {
        if ($PSCmdlet.ShouldProcess("\STOCK\$name", 'disable')) { Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName $name | Out-Null }
    }
    Set-OpsStep $run $current 'done' ($inputs -join '; ')

    $current = 'logon-hold'
    Set-OpsStep $run $current 'running'
    if ($PSCmdlet.ShouldProcess($StackBoot, "copy $held")) {
        Copy-Item -LiteralPath $held -Destination $StackBoot -Force
        $a = (Get-FileHash -LiteralPath $held -Algorithm SHA256).Hash
        $b = (Get-FileHash -LiteralPath $StackBoot -Algorithm SHA256).Hash
        if ($a -ne $b) { throw "stack-boot.cmd after the copy differs from $held" }
    }
    Set-OpsStep $run $current 'done' 'a logon starts no runner'

    $current = 'watchdog-on'
    Set-OpsStep $run $current 'running'
    if ($PSCmdlet.ShouldProcess('\STOCK\STOCK Stack watchdog', 'enable')) { Enable-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog' | Out-Null }
    Set-OpsStep $run $current 'done' 'the runner stays STOPPED; the desk is kept up'

    $current = 'takeover'
    Set-OpsStep $run $current 'running'
    if ($WhatIfPreference) {
        Set-OpsStep $run $current 'done' 'WhatIf: not waited'
    } else {
        if (-not (Wait-StandaloneTakeover $run $TakeoverSeconds)) {
            throw "the runner is stopped, but the standalone collector and Toss reader did not both start within $TakeoverSeconds s - the minute bars are not being collected; run C:\stock\bin\register-collector-standalone.ps1 -Child collector -Run (and -Child broker_view -Run)"
        }
        Set-OpsStep $run $current 'done' 'stock-stream and stock-broker-view under their standalone supervisors'
    }
    Complete-OpsRun $run 0
    exit 0
} catch {
    $why = "$($_.Exception.Message)"
    try { if ((Get-OpsStep $run $current).state -ne 'failed') { Set-OpsStep $run $current 'failed' $why } } catch { }
    # A stop the stack refused (2026-10-20 10:57: "host contract: human reply lost") leaves it serving: the
    # watchdog goes back on instead of leaving a serving stack unwatched. Only a stop that timed out half way
    # keeps it off (the watchdog would restart a stack that is coming down).
    if ($watchdogOff -and -not $stopTimedOut -and $current -eq 'runner-stop' -and
        @(Get-Process -Name $RuntimeName -ErrorAction SilentlyContinue).Count -gt 0) {
        try {
            if ($PSCmdlet.ShouldProcess('\STOCK\STOCK Stack watchdog', 'enable (the stop was refused; the stack still serves)')) {
                Enable-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog' | Out-Null
            }
            Set-OpsStep $run 'watchdog-on' 'done' 'the stop was refused and the stack still serves: the watchdog is back on'
            $why = "$why (watchdog back on)"
        } catch {
            $why = "$why (the watchdog could not be enabled again: $($_.Exception.Message) - enable \STOCK\STOCK Stack watchdog by hand)"
        }
    }
    Complete-OpsRun $run 1 $why
    exit 1
}
