# Registers "\STOCK\STOCK Collector standalone": collector-standalone.cmd at logon and every day at 08:30 (a second
# start while one runs is ignored), hidden through stock-launch.exe, no time limit. -Run also starts it now.
# -Stop: the stop file C:\stock\state\collector-standalone.stop (the supervisor sends STOP to the collector and exits;
# ending the task alone leaves the supervisor running), waits for stock-stream.exe to go, and disables the task.
# The supervisor yields to a running `stockctl start` by itself; -Stop is for keeping it from coming back.
param([switch]$Run, [switch]$Stop)
$ErrorActionPreference = 'Stop'
$name = 'STOCK Collector standalone'
if ($Stop) {
    Set-Content -LiteralPath 'C:\stock\state\collector-standalone.stop' -Value (Get-Date -Format o)
    $deadline = (Get-Date).AddSeconds(180)
    while ((Get-Process stock-stream -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) { Start-Sleep 2 }
    Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName $name | Out-Null
    if (Get-Process stock-stream -ErrorAction SilentlyContinue) { "stock-stream.exe still running after 180 s"; exit 2 }
    "stopped; task disabled"
    exit 0
}
$action = New-ScheduledTaskAction -Execute 'C:\stock\bin\stock-launch.exe' -Argument 'C:\stock\bin\collector-standalone.cmd'
$triggers = @(
    (New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME),
    (New-ScheduledTaskTrigger -Daily -At '08:30')
)
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskPath '\STOCK\' -TaskName $name -Action $action -Trigger $triggers -Settings $settings `
    -Principal $principal -Description 'stock-stream without the runner for the desk live view (owner 2026-10-06); yields to stockctl start' -Force | Out-Null
$t = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $name
"registered: $($t.TaskPath)$($t.TaskName) state=$($t.State)"
if ($Run) { Start-ScheduledTask -TaskPath '\STOCK\' -TaskName $name; "started" }
