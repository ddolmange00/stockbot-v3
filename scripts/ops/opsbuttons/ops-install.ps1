<#
.SYNOPSIS
  Ops task "\STOCK\STOCK Ops install": a release install (scripts\ops\deploy\deploy-20261006.ps1) the lead starts
  without an elevated prompt (owner request 2026-10-21: no admin prompt for installs; the lead runs them).

.DESCRIPTION
  The lead writes C:\stock\state\ops\install-request.json and runs the task (schtasks /run /tn "\STOCK\STOCK Ops install").
  The request (schema stock_install_request.v1):
    stamp             the install's name, ^20\d{6}[a-z]{1,2}$ (a new one per install; a resume reuses its stamp)
    commit            the release, 40 lower-case hex - must be the repository's HEAD at the run
    steps             optional, e.g. "c,d,e,f,g,p,o,h,i,j,k,m,n,l" - letters a-p only; absent = the full install
    start_timeout_ms  optional, 600000..3600000 (default 2400000: a boot took 1,707 s on 10-21)
    fresh_state       optional true: -FreshState (the runner's and execd's databases deleted in step d)
    fresh_state_holding_approval  optional, with fresh_state: who approved a fresh state over a paper holding and
                      when ('<who> <YYYY-MM-DD>', ASCII) - passed as -FreshStateHoldingApproval
  Everything else is fixed here (-StopDesk -ShadowStart, the wheel venvs, maturin): nothing else in the request is read.
  The request is taken (renamed to install-request.<stamp>.<time>.json) before the install starts, so one request
  runs once. Status: C:\stock\state\ops\install.json (stock_install_status.v1: RUNNING / OK / FAILED / REFUSED, the
  deploy log path, the exit code). The deploy script logs its own steps to C:\stock\logs\deploy-<stamp>.log.

  The trust line this task moves (owner's decision 2026-10-21): the deploy script runs from the repository, which the
  signed-in user can write, at Highest - so any process of that user can run code elevated through it. The other ops
  buttons run pinned copies for that reason; an install changes the deploy script too often for a pinned copy, and
  it builds and installs the repository's binaries anyway.
#>
[CmdletBinding()]
param(
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    [string]$StateRoot = 'C:\stock\state\ops',
    [string]$LogRoot = 'C:\stock\logs\ops',
    [string]$Maturin = 'C:\Users\ddolm\AppData\Local\Programs\Python\Python312\Scripts\maturin.exe',
    [string[]]$WheelVenvs = @('C:\stock\venv-desk', 'C:\stock\venv-dev')
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $StateRoot, $LogRoot | Out-Null
$requestPath = Join-Path $StateRoot 'install-request.json'
$statusPath = Join-Path $StateRoot 'install.json'
$started = Get-Date
$log = Join-Path $LogRoot ('install-{0}.log' -f $started.ToString('yyyyMMdd-HHmmss'))
$status = [ordered]@{
    schema = 'stock_install_status.v1'; state = 'RUNNING'; stamp = $null; commit = $null; steps = $null
    started_at = $started.ToString('yyyy-MM-ddTHH:mm:sszzz'); ended_at = $null; exit_code = $null
    reason = $null; deploy_log = $null; ops_log = $log
}
function Save-Status {
    [System.IO.File]::WriteAllText($statusPath, ($status | ConvertTo-Json -Depth 4), (New-Object System.Text.UTF8Encoding($false)))
}
function Say([string]$Text) {
    $line = '{0} {1}' -f (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'), $Text
    Add-Content -LiteralPath $log -Value $line -Encoding UTF8
}
function Refuse([string]$Reason) {
    Say "REFUSED: $Reason"
    $status.state = 'REFUSED'; $status.reason = $Reason; $status.ended_at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    Save-Status
    exit 1
}

Save-Status
Say "ops install by $([Security.Principal.WindowsIdentity]::GetCurrent().Name)"
if (-not (Test-Path -LiteralPath $requestPath)) { Refuse "no request at $requestPath" }
try { $req = Get-Content -LiteralPath $requestPath -Raw -Encoding UTF8 | ConvertFrom-Json } catch { Refuse "request unreadable: $($_.Exception.Message)" }
if ($req.schema -ne 'stock_install_request.v1') { Refuse "request schema '$($req.schema)' is not stock_install_request.v1" }
$stamp = [string]$req.stamp
$commit = [string]$req.commit
if ($stamp -cnotmatch '^20\d{6}[a-z]{1,2}$') { Refuse "stamp '$stamp' is not 20YYMMDD + 1-2 lower-case letters" }
if ($commit -cnotmatch '^[0-9a-f]{40}$') { Refuse "commit '$commit' is not 40 lower-case hex" }
$status.stamp = $stamp; $status.commit = $commit
$head = (& git -C $Repo rev-parse HEAD 2>$null | Out-String).Trim()
if ($head -ne $commit) { Refuse "the repository HEAD is $head, not the requested $commit" }
$steps = @()
if ($req.PSObject.Properties.Name -contains 'steps' -and $req.steps) {
    $steps = @(([string]$req.steps) -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    foreach ($s in $steps) { if ($s -cnotmatch '^[a-pv]$') { Refuse "step '$s' is not one letter a-p or v" } }
    $status.steps = ($steps -join ',')
}
$timeout = 2400000
if ($req.PSObject.Properties.Name -contains 'start_timeout_ms' -and $req.start_timeout_ms) {
    $timeout = [int64]$req.start_timeout_ms
    if ($timeout -lt 600000 -or $timeout -gt 3600000) { Refuse "start_timeout_ms $timeout is outside 600000..3600000" }
}
$fresh = $false
if ($req.PSObject.Properties.Name -contains 'fresh_state' -and $req.fresh_state) {
    if ($req.fresh_state -isnot [bool]) { Refuse "fresh_state must be true or false" }
    $fresh = $true
}
$approval = ''
if ($req.PSObject.Properties.Name -contains 'fresh_state_holding_approval' -and $req.fresh_state_holding_approval) {
    if (-not $fresh) { Refuse "fresh_state_holding_approval without fresh_state" }
    $approval = [string]$req.fresh_state_holding_approval
    if ($approval -cnotmatch '^[A-Za-z0-9 ._-]{3,80} 20\d\d-\d\d-\d\d$') { Refuse "fresh_state_holding_approval '$approval' is not '<who> <YYYY-MM-DD>' (ASCII)" }
}
$taken = Join-Path $StateRoot ('install-request.{0}.{1}.json' -f $stamp, (Get-Date).ToString('yyyyMMdd-HHmmss'))
Move-Item -LiteralPath $requestPath -Destination $taken
Say "request taken -> $taken"

$deploy = Join-Path $Repo 'scripts\ops\deploy\deploy-20261006.ps1'
$status.deploy_log = "C:\stock\logs\deploy-$stamp.log"
$argList = @{
    Stamp = $stamp; StopDesk = $true; ShadowStart = $true; StartTimeoutMs = $timeout
    WheelVenvs = $WheelVenvs; Maturin = $Maturin
}
if ($steps.Count -gt 0) { $argList.Step = $steps }
if ($fresh) { $argList.FreshState = $true }
if ($approval) { $argList.FreshStateHoldingApproval = $approval }
Say ("deploy {0} -Stamp {1} -Step {2} -StartTimeoutMs {3} -FreshState:{4} approval '{5}'" -f $deploy, $stamp, ($(if ($steps) { $steps -join ',' } else { '(full)' })), $timeout, $fresh, $approval)
Save-Status
$code = 1
try {
    & $deploy @argList *>> $log
    $code = if ($LASTEXITCODE -is [int]) { $LASTEXITCODE } else { 0 }
    if ($? -eq $false -and $code -eq 0) { $code = 1 }
} catch {
    Say "deploy threw: $($_.Exception.Message)"
    $code = 1
}
$status.exit_code = $code
$status.state = if ($code -eq 0) { 'OK' } else { 'FAILED' }
$status.ended_at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
Save-Status
Say "done exit $code"
exit $code
