# Registers a stockctl child that runs without the runner (scripts\ops\collector_standalone.py):
#   -Child collector   (default) "\STOCK\STOCK Collector standalone"   -> collector-standalone.cmd   (desk live minutes/book)
#   -Child broker_view           "\STOCK\STOCK Broker view standalone" -> broker-view-standalone.cmd (Toss account, read only)
# At logon, every day at 08:30 and every 15 minutes (a second start while one runs is ignored), hidden through
# stock-launch.exe, no time limit. -Run also starts it now.
# -Stop: the child's stop file in C:\stock\state (the supervisor sends STOP to the child and exits; ending the task
# alone leaves the supervisor running), waits for the child process to go, and disables the task.
# The supervisor yields to a running `stockctl start` by itself; -Stop is for keeping it from coming back.
param([ValidateSet('collector', 'broker_view')][string]$Child = 'collector', [switch]$Run, [switch]$Stop)
$ErrorActionPreference = 'Stop'
$spec = @{
    collector   = @{ Name = 'STOCK Collector standalone';   Cmd = 'collector-standalone.cmd';   Image = 'stock-stream';      StopFile = 'collector-standalone.stop';   What = 'stock-stream without the runner for the desk live view (owner 2026-10-06)' }
    broker_view = @{ Name = 'STOCK Broker view standalone'; Cmd = 'broker-view-standalone.cmd'; Image = 'stock-broker-view'; StopFile = 'broker-view-standalone.stop'; What = 'stock-broker-view (Toss, read only) without the runner for the desk account view (2026-10-06)' }
}[$Child]
$name = $spec.Name
if ($Stop) {
    Set-Content -LiteralPath ('C:\stock\state\' + $spec.StopFile) -Value (Get-Date -Format o)
    $deadline = (Get-Date).AddSeconds(180)
    while ((Get-Process $spec.Image -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) { Start-Sleep 2 }
    Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName $name | Out-Null
    if (Get-Process $spec.Image -ErrorAction SilentlyContinue) { "$($spec.Image).exe still running after 180 s"; exit 2 }
    "stopped; task disabled"
    exit 0
}
$action = New-ScheduledTaskAction -Execute 'C:\stock\bin\stock-launch.exe' -Argument ('C:\stock\bin\' + $spec.Cmd)
# Every 15 minutes as well: a supervisor that ended (crash, a killed process tree) comes back within 15 min,
# and one waiting on a running stockctl takes over when stockctl dies (10-01 stockctl exit 1 took the
# collector down for three days). -Stop disables the task, so a stopped child stays stopped.
$repeat = New-ScheduledTaskTrigger -Once -At ((Get-Date).Date) -RepetitionInterval (New-TimeSpan -Minutes 15)
$triggers = @(
    (New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME),
    (New-ScheduledTaskTrigger -Daily -At '08:30'),
    $repeat
)
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskPath '\STOCK\' -TaskName $name -Action $action -Trigger $triggers -Settings $settings `
    -Principal $principal -Description ($spec.What + '; yields to stockctl start') -Force | Out-Null
$t = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $name
"registered: $($t.TaskPath)$($t.TaskName) state=$($t.State)"
if ($Run) { Start-ScheduledTask -TaskPath '\STOCK\' -TaskName $name; "started" }
