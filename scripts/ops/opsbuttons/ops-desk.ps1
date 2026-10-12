<#
.SYNOPSIS
  Ops buttons "\STOCK\STOCK Ops desk start|restart|stop" (-Mode start|restart|stop): the desk server only -
  stock-surface serve on 127.0.0.1:9120 (desk-serve.cmd, its own copy C:\stock\bin\desk\stock-surface.exe).

.DESCRIPTION
  The runner stack (stockctl and its supervised read model), the collectors and the data jobs are not touched;
  the runner runs on without the desk.

  The watchdog: it starts the desk again whenever 9120 is unreachable (stack-watchdog.ps1, every 2 minutes) and
  the installed one knows no hold. So
    stop     disables the watchdog and writes the hold C:\stock\state\ops\desk-hold.json - while held, the
             watchdog does not guard the runner either (an unclean runner death is not restarted); shadow
             start/restart leave the desk down and the watchdog off while it is held
    start    starts the desk, waits for 9120's health, then clears the hold and enables the watchdog
    restart  watchdog off -> desk down -> desk up (health) -> hold cleared, watchdog on
  The watchdog is enabled again only if it was off because of the desk (the hold) or this run turned it off.

  Status C:\stock\state\ops\desk-<mode>.json (stock_ops_status.v1), log C:\stock\logs\ops\desk-<mode>-<run_id>.log.
  Exit 0 = OK; 1 = FAILED. With -WhatIf every change is logged and none is made.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [Parameter(Mandatory = $true)][ValidateSet('start', 'restart', 'stop')][string]$Mode,
    [string]$OpsDir = '',
    [string]$StateRoot = 'C:\stock\state\ops',
    [string]$LogRoot = 'C:\stock\logs\ops',
    [string]$DeskCmd = 'C:\stock\bin\desk-serve.cmd',
    [int]$HealthSeconds = 180
)
$ErrorActionPreference = 'Stop'
# $PSScriptRoot is empty in a Windows PowerShell 5.1 parameter default.
if (-not $OpsDir) { $OpsDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
. (Join-Path $OpsDir 'ops-common.ps1')
$action = "desk-$Mode"
$Steps = switch ($Mode) {
    'start' { @('precheck', 'desk-start', 'watchdog-on') }
    'restart' { @('precheck', 'watchdog-off', 'desk-stop', 'desk-start', 'watchdog-on') }
    'stop' { @('precheck', 'watchdog-off', 'desk-stop') }
}
$run = New-OpsRun $action "\STOCK\STOCK Ops desk $Mode" $Steps $StateRoot $LogRoot 'stack'
$busy = Enter-OpsLock $run
if ($busy) { Write-OpsLog $run "not started: $busy"; exit 1 }
Save-OpsStatus $run
Write-OpsLog $run ("==== {0} run {1} (WhatIf={2})" -f $action, $run.Doc.run_id, [bool]$WhatIfPreference)
$holdPath = Get-DeskHoldPath $StateRoot
$current = 'precheck'
try {
    Set-OpsStep $run 'precheck' 'running'
    if (-not (Test-Path -LiteralPath $DeskCmd)) { throw "missing $DeskCmd" }
    $serve = @(Get-DeskServe)
    $wd = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog'
    $wdWas = [string]$wd.State
    $held = Test-Path -LiteralPath $holdPath
    if ($Mode -eq 'start' -and $serve.Count -gt 0) { throw ("the desk is already running (pid {0}) - use desk restart" -f (($serve | ForEach-Object { $_.ProcessId }) -join ', ')) }
    if ($Mode -eq 'stop' -and $serve.Count -eq 0 -and $held) { throw 'the desk is already stopped and held' }
    Set-OpsStep $run 'precheck' 'done' ("desk serve {0}; watchdog {1}; hold {2}" -f $serve.Count, $wdWas, $held)
    $turnedOff = $false

    if ($Mode -in @('restart', 'stop')) {
        $current = 'watchdog-off'
        Set-OpsStep $run $current 'running'
        if ($wdWas -ne 'Disabled' -and $PSCmdlet.ShouldProcess('\STOCK\STOCK Stack watchdog', 'disable')) {
            Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog' | Out-Null
            $turnedOff = $true
        }
        if ($Mode -eq 'stop' -and $PSCmdlet.ShouldProcess($holdPath, 'write the desk hold')) {
            $hold = [ordered]@{ schema = 'stock_ops_desk_hold.v1'; held_at = (Get-IsoNow); run_id = $run.Doc.run_id; watchdog_was = $wdWas; note = 'the watchdog is off while the desk is held: an unclean runner death is not restarted' }
            [System.IO.File]::WriteAllText($holdPath, ($hold | ConvertTo-Json), $Utf8NoBom)
        }
        Set-OpsStep $run $current 'done' $(if ($Mode -eq 'stop') { 'held: the runner is not guarded by the watchdog until desk start' } else { '' })

        $current = 'desk-stop'
        Set-OpsStep $run $current 'running'
        foreach ($p in $serve) {
            if ($PSCmdlet.ShouldProcess("desk serve pid $($p.ProcessId)", 'stop')) { Stop-Process -Id $p.ProcessId -Force }
        }
        if (-not $WhatIfPreference) {
            Start-Sleep -Seconds 3
            if (@(Get-DeskServe).Count -gt 0) { throw 'a desk serve process is still running after the stop' }
        }
        Set-OpsStep $run $current 'done' ("{0} process(es) stopped" -f $serve.Count)
    }

    if ($Mode -in @('start', 'restart')) {
        $current = 'desk-start'
        Set-OpsStep $run $current 'running'
        if ($PSCmdlet.ShouldProcess($DeskCmd, 'start headless')) {
            if (-not (Start-DeskServe $run $DeskCmd $HealthSeconds)) { throw "the desk did not answer 9120's health within $HealthSeconds s" }
        }
        Set-OpsStep $run $current 'done'

        $current = 'watchdog-on'
        Set-OpsStep $run $current 'running'
        $restore = $turnedOff -or $held -or $wdWas -ne 'Disabled'
        if ($held -and $PSCmdlet.ShouldProcess($holdPath, 'clear the desk hold')) { Remove-Item -LiteralPath $holdPath -Force }
        if ($restore -and $PSCmdlet.ShouldProcess('\STOCK\STOCK Stack watchdog', 'enable')) { Enable-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Stack watchdog' | Out-Null }
        Set-OpsStep $run $current 'done' $(if ($restore) { 'watchdog enabled' } else { 'watchdog left off (it was off before, not by the desk)' })
    }
    Complete-OpsRun $run 0
    exit 0
} catch {
    $why = "$($_.Exception.Message)"
    try { if ((Get-OpsStep $run $current).state -ne 'failed') { Set-OpsStep $run $current 'failed' $why } } catch { }
    Complete-OpsRun $run 1 $why
    exit 1
}
