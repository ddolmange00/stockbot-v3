<#
.SYNOPSIS
  Registers the commander-center ops buttons - run once by an administrator (an elevated PowerShell):
    powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\opsbuttons\register-ops-tasks.ps1

.DESCRIPTION
  1. C:\stock\bin\ops: created with its own ACL - Administrators and SYSTEM full control, the current user read and
     execute only. A Highest task runs its script elevated without a prompt, so the script it runs must not be
     writable from an unelevated process (C:\stock\bin itself is writable by every signed-in user).
  2. Pinned copies into it: the button scripts (this folder), the deploy folder the restart runs
     (deploy-20261006.ps1, package-set.ps1, state_db.py, corporate_action_revision.py from the repository, and the
     INSTALLED stack-watchdog.ps1 - deploy step k compares the installed watchdog with the one beside the script -,
     and the INSTALLED register-collector-standalone.ps1, which steps c and the end of a run call: -StandaloneScript),
     and 2a's shadow_first_hour.ps1. manifest.json records each file's sha256 and the repository commit. Run this
     again to take a newer version (an install that changes these scripts).
  3. Tasks, no trigger (run on request only), the current user, Highest, one instance:
       \STOCK\STOCK Ops shadow start    -> ops-shadow-up.ps1 -Mode start
       \STOCK\STOCK Ops shadow restart  -> ops-shadow-up.ps1 -Mode restart
       \STOCK\STOCK Ops shadow stop     -> ops-shadow-stop.ps1
       \STOCK\STOCK Ops desk start      -> ops-desk.ps1 -Mode start
       \STOCK\STOCK Ops desk restart    -> ops-desk.ps1 -Mode restart
       \STOCK\STOCK Ops desk stop       -> ops-desk.ps1 -Mode stop
       \STOCK\STOCK Ops first hour      -> ops-first-hour.ps1
       \STOCK\STOCK Ops install         -> ops-install.ps1 (owner 2026-10-21: the lead runs installs without an
                                          elevated prompt; it reads C:\stock\state\ops\install-request.json and
                                          runs the REPOSITORY's deploy script - see that script's trust line)
     The commander center only runs them (schtasks /run /tn); no argument reaches them.

  Left as it was (the residual risk the lead knows): the restart runs C:\stock\bin\stockctl.exe and the deploy
  steps run C:\stock\venv-desk python - both writable by the signed-in user, as for every runner start today.
  With -WhatIf nothing is created, copied or registered.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$Source = '',
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    [string]$OpsDir = 'C:\stock\bin\ops',
    [string]$InstalledWatchdog = 'C:\stock\bin\stack-watchdog.ps1',
    [string]$InstalledStandalone = 'C:\stock\bin\register-collector-standalone.ps1',
    # Refresh the pinned copies and the manifest only - no task is registered again (the deploy script's step f
    # runs this elevated after it installs, so the buttons run the release's scripts; owner 2026-10-21).
    [switch]$CopyOnly
)
$ErrorActionPreference = 'Stop'
if (-not $Source) { $Source = Split-Path -Parent $MyInvocation.MyCommand.Path }
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
$admin = (New-Object Security.Principal.WindowsPrincipal($me)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin -and -not $WhatIfPreference) { throw 'run this from an elevated (administrator) PowerShell' }
$user = $me.Name

# 1. the folder and its ACL
if ($PSCmdlet.ShouldProcess($OpsDir, 'create with an administrators-only write ACL')) {
    New-Item -ItemType Directory -Force -Path $OpsDir | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $OpsDir 'deploy') | Out-Null
    $acl = New-Object System.Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    $inherit = [System.Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit'
    $none = [System.Security.AccessControl.PropagationFlags]::None
    foreach ($rule in @(
            @('BUILTIN\Administrators', 'FullControl'),
            @('NT AUTHORITY\SYSTEM', 'FullControl'),
            @($user, 'ReadAndExecute'))) {
        $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($rule[0], $rule[1], $inherit, $none, 'Allow')))
    }
    $acl.SetOwner((New-Object System.Security.Principal.NTAccount('BUILTIN\Administrators')))
    Set-Acl -LiteralPath $OpsDir -AclObject $acl
}

# 2. pinned copies
$files = @(
    @{ From = (Join-Path $Source 'ops-common.ps1'); To = 'ops-common.ps1' },
    @{ From = (Join-Path $Source 'ops-shadow-up.ps1'); To = 'ops-shadow-up.ps1' },
    @{ From = (Join-Path $Source 'ops-shadow-stop.ps1'); To = 'ops-shadow-stop.ps1' },
    @{ From = (Join-Path $Source 'ops-desk.ps1'); To = 'ops-desk.ps1' },
    @{ From = (Join-Path $Source 'ops-first-hour.ps1'); To = 'ops-first-hour.ps1' },
    @{ From = (Join-Path $Source 'ops-install.ps1'); To = 'ops-install.ps1' },
    @{ From = (Join-Path $Repo 'scripts\ops\shadow_first_hour.ps1'); To = 'shadow_first_hour.ps1' },
    @{ From = (Join-Path $Repo 'scripts\ops\deploy\deploy-20261006.ps1'); To = 'deploy\deploy-20261006.ps1' },
    @{ From = (Join-Path $Repo 'scripts\ops\deploy\package-set.ps1'); To = 'deploy\package-set.ps1' },
    @{ From = (Join-Path $Repo 'scripts\ops\deploy\paper-holding.ps1'); To = 'deploy\paper-holding.ps1' },
    @{ From = (Join-Path $Repo 'scripts\ops\deploy\state_db.py'); To = 'deploy\state_db.py' },
    @{ From = (Join-Path $Repo 'scripts\ops\deploy\corporate_action_revision.py'); To = 'deploy\corporate_action_revision.py' },
    @{ From = $InstalledWatchdog; To = 'deploy\stack-watchdog.ps1' },
    @{ From = $InstalledStandalone; To = 'deploy\register-collector-standalone.ps1' }
)
$manifest = [ordered]@{ schema = 'stock_ops_manifest.v1'; registered_at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz'); by = $user; repo_commit = ''; files = @() }
try { $manifest.repo_commit = (& git -C $Repo rev-parse HEAD 2>$null | Out-String).Trim() } catch { }
foreach ($f in $files) {
    if (-not (Test-Path -LiteralPath $f.From)) { throw "missing $($f.From)" }
    $to = Join-Path $OpsDir $f.To
    if ($PSCmdlet.ShouldProcess($to, "copy $($f.From)")) {
        Copy-Item -LiteralPath $f.From -Destination $to -Force
    }
    # .NET directly: Get-FileHash is not always loadable in Windows PowerShell 5.1 (module autoload, -WhatIf).
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try { $digest = ([System.BitConverter]::ToString($sha.ComputeHash([System.IO.File]::ReadAllBytes($f.From)))).Replace('-', '') } finally { $sha.Dispose() }
    $manifest.files += [ordered]@{ file = $f.To; from = $f.From; sha256 = $digest }
}
if ($PSCmdlet.ShouldProcess((Join-Path $OpsDir 'manifest.json'), 'write')) {
    [System.IO.File]::WriteAllText((Join-Path $OpsDir 'manifest.json'), ($manifest | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding($false)))
}

if ($CopyOnly) { 'pinned copies refreshed (tasks left as registered)'; return }

# 3. the tasks
$ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
# The page wakes these by their exact names; a script's mode is fixed in the task, not passed by the page.
# Paper order submit on/off (KIS_PAPER_SUBMIT 0/1 + restart) is the second stage: not registered here (README.md).
$tasks = @(
    @{ Name = 'STOCK Ops shadow start'; Script = 'ops-shadow-up.ps1'; Args = '-Mode start'; Limit = (New-TimeSpan -Minutes 60) },
    @{ Name = 'STOCK Ops shadow restart'; Script = 'ops-shadow-up.ps1'; Args = '-Mode restart'; Limit = (New-TimeSpan -Minutes 60) },
    @{ Name = 'STOCK Ops shadow stop'; Script = 'ops-shadow-stop.ps1'; Args = ''; Limit = (New-TimeSpan -Minutes 30) },
    @{ Name = 'STOCK Ops desk start'; Script = 'ops-desk.ps1'; Args = '-Mode start'; Limit = (New-TimeSpan -Minutes 15) },
    @{ Name = 'STOCK Ops desk restart'; Script = 'ops-desk.ps1'; Args = '-Mode restart'; Limit = (New-TimeSpan -Minutes 15) },
    @{ Name = 'STOCK Ops desk stop'; Script = 'ops-desk.ps1'; Args = '-Mode stop'; Limit = (New-TimeSpan -Minutes 15) },
    @{ Name = 'STOCK Ops first hour'; Script = 'ops-first-hour.ps1'; Args = ''; Limit = (New-TimeSpan -Minutes 20) },
    @{ Name = 'STOCK Ops install'; Script = 'ops-install.ps1'; Args = ''; Limit = (New-TimeSpan -Hours 4) }
)
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
foreach ($t in $tasks) {
    $action = New-ScheduledTaskAction -Execute $ps -Argument (('-NoProfile -ExecutionPolicy Bypass -File "{0}" {1}' -f (Join-Path $OpsDir $t.Script), $t.Args).Trim())
    $settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit $t.Limit -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    if ($PSCmdlet.ShouldProcess("\STOCK\$($t.Name)", 'register (no trigger, Highest)')) {
        Register-ScheduledTask -TaskPath '\STOCK\' -TaskName $t.Name -Action $action -Principal $principal -Settings $settings -Force | Out-Null
        $got = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $t.Name
        "{0}: {1}, RunLevel {2}, triggers {3}" -f $t.Name, $got.State, $got.Principal.RunLevel, @($got.Triggers | Where-Object { $_ }).Count
    }
}
'done - the commander center may now run these eight tasks'
