# US universe refresh: after the morning US daily (atlas) run, build the version valid from the next session
# (us-universe.cmd) and re-run `stockctl deploy init` so the deployment reads it (deploy.toml names the versions
# folder; deploy init resolves the version valid on the session the deployment trades next). No runner start.
# Exit: 0 done (or the version already existed) / 2 the atlas run did not finish with 0 today / 3 the build
# refused / 4 deploy init failed. Log: C:\stock\logs\us-universe-refresh.log.
param([int]$WaitMinutes = 60)
$ErrorActionPreference = 'Stop'
$Log = 'C:\stock\logs\us-universe-refresh.log'
function Log([string]$m) { Add-Content -LiteralPath $Log -Value ('{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m) }
Log '==== us-universe refresh'
$atlas = 'STOCK Ingest D1 US atlas'
$today = (Get-Date).Date
$deadline = (Get-Date).AddMinutes($WaitMinutes)
while ($true) {
    $t = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $atlas
    $i = Get-ScheduledTaskInfo -TaskPath '\STOCK\' -TaskName $atlas
    if ($t.State -ne 'Running' -and $i.LastRunTime -ge $today) { break }
    if ((Get-Date) -gt $deadline) { Log "atlas not finished today by the deadline (state $($t.State), last run $($i.LastRunTime))"; exit 2 }
    Start-Sleep 60
}
if ($i.LastTaskResult -ne 0) { Log "atlas last result $($i.LastTaskResult) at $($i.LastRunTime) - no build"; exit 2 }
Log "atlas finished $($i.LastRunTime) result 0"
& cmd.exe /c 'C:\stock\bin\us-universe.cmd'
$rc = $LASTEXITCODE
Log "us-universe.cmd exit $rc"
if ($rc -ne 0) { exit 3 }
$out = & 'C:\stock\bin\stockctl.exe' deploy init 'C:/stock/etc/deploy.toml' 2>&1 | Out-String
$rc = $LASTEXITCODE
foreach ($l in ($out -split "`r?`n")) { if ($l -match 'WARNING|refus|rehearsal|instruments|universe|shadow config sha256') { Log "  $l" } }
Log "deploy init exit $rc"
if ($rc -ne 0 -or $out -notmatch 'rehearsal: Runner::boot passed') { exit 4 }
exit 0
