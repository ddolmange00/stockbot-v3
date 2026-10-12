<#
.SYNOPSIS
  Ops button "\STOCK\STOCK Ops first hour": the readiness table's 5.4 first-hour check (2a's
  scripts\ops\shadow_first_hour.ps1, read-only) for the installed release's stamp.

.DESCRIPTION
  Runs the copy of shadow_first_hour.ps1 register-ops-tasks.ps1 pinned in the admin-only ops folder, with the stamp
  of the installed release (found from host_deployment.json). Its table goes to the log (the page shows the last
  40 lines) and its saved copy stays in C:\stock\tmp\shadow-first-hour. Exit 0 = every row passed (OK); 1 = a row
  failed or the check could not run (FAILED, the reason names which).
#>
[CmdletBinding()]
param(
    [string]$OpsDir = '',
    [string]$StateRoot = 'C:\stock\state\ops',
    [string]$LogRoot = 'C:\stock\logs\ops',
    [string]$StockTmp = 'C:\stock\tmp',
    [string]$HostDeployment = 'C:\stock\deploy\host_deployment.json',
    [string]$CheckScript = ''
)
$ErrorActionPreference = 'Stop'
# $PSScriptRoot is empty in a Windows PowerShell 5.1 parameter default.
if (-not $OpsDir) { $OpsDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
. (Join-Path $OpsDir 'ops-common.ps1')
if (-not $CheckScript) { $CheckScript = Join-Path $OpsDir 'shadow_first_hour.ps1' }
$run = New-OpsRun 'first-hour' '\STOCK\STOCK Ops first hour' @('first-hour') $StateRoot $LogRoot 'first-hour'
$busy = Enter-OpsLock $run
if ($busy) { Write-OpsLog $run "not started: $busy"; exit 1 }
Save-OpsStatus $run
Write-OpsLog $run ("==== first-hour run {0}" -f $run.Doc.run_id)
try {
    Set-OpsStep $run 'first-hour' 'running'
    $rel = Get-InstalledRelease $HostDeployment $StockTmp
    if (-not $rel) { throw "no deploy stamp in $StockTmp names the bundle $HostDeployment serves with a started runner" }
    if (-not (Test-Path -LiteralPath $CheckScript)) { throw "missing $CheckScript (run register-ops-tasks.ps1 as an administrator)" }
    $ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $code = Invoke-Logged $run $ps @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $CheckScript, '-Stamp', $rel.Stamp)
    if ($code -ne 0) {
        Set-OpsStep $run 'first-hour' 'failed' "stamp $($rel.Stamp): exit $code (a row failed or the check stopped - see the table in the log)"
        Complete-OpsRun $run 1 "shadow_first_hour.ps1 -Stamp $($rel.Stamp) exit $code - a row failed or the check stopped; the table is in the log"
        exit 1
    }
    Set-OpsStep $run 'first-hour' 'done' "stamp $($rel.Stamp): every row passed"
    Complete-OpsRun $run 0
    exit 0
} catch {
    $why = "$($_.Exception.Message)"
    try { if ((Get-OpsStep $run 'first-hour').state -ne 'failed') { Set-OpsStep $run 'first-hour' 'failed' $why } } catch { }
    Complete-OpsRun $run 1 $why
    exit 1
}
