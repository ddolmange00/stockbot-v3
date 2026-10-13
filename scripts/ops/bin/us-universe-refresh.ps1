# US universe refresh: after the morning US daily (atlas) run, build the version valid from the next session
# (us-universe.cmd), point deploy.toml's [markets.US] FILE universe at the version valid on the next US session
# (us-universe.exe latest --next-session, as deploy-20261006.ps1 step f resolves it) and re-run `stockctl deploy init`
# so the deployment reads it. No runner start. deploy.toml names one version file (step f pins it), so deploy init
# alone never moves to a new version - the 10-06 07:40 run built @2026-10-06 and deploy init re-read @2026-10-05.
# The previous deploy.toml is kept beside it (deploy.toml.bak-us-universe-<time>) and put back when deploy init fails,
# with deploy init run again on it. Exit: 0 done (or nothing new) / 2 the atlas run did not finish with 0 today /
# 3 the build or the version lookup refused / 4 deploy init failed (deploy.toml restored and re-initialised) /
# 5 the stack runs (built only). -SkipWait builds without waiting for today's atlas run - the monthly task
# (us-universe-monthly.cmd, the 1st at 08:00, a day the atlas may not run). Log: C:\stock\logs\us-universe-refresh.log.
# -Additions (daily, the last step of us-daily-final.cmd with -SkipWait; lead 46 2026-10-13): builds with
# us-universe.cmd additions - a version of the current members and each new listing the rule now admits, written only
# when there is one to add - and, when deploy.toml already names the version valid on the next US session (nothing
# was added), stops there with exit 0: no deploy init on a day without a new version.
param([int]$WaitMinutes = 60, [switch]$SkipWait, [switch]$Additions)
$ErrorActionPreference = 'Stop'
$Log = 'C:\stock\logs\us-universe-refresh.log'
$Toml = 'C:\stock\etc\deploy.toml'
$Dir = 'C:/Users/ddolm/orca/stockbot-v3/data/state/us_universe'
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
function Log([string]$m) { Add-Content -LiteralPath $Log -Value ('{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m) }
# A native command's stderr under 'Stop' is a terminating NativeCommandError in Windows PowerShell 5.1 (the 10-06
# run died there with exit 1 after deploy init had written its output): run natives under 'Continue'.
function Invoke-Native([string]$FilePath, [string[]]$ArgumentList = @()) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = @(& $FilePath @ArgumentList 2>&1 | ForEach-Object { "$_" })
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    return [pscustomobject]@{ ExitCode = $code; Lines = $lines; Text = ($lines -join "`n") }
}
Log ('==== us-universe refresh' + $(if ($Additions) { ' (daily additions)' } else { '' }))
if (-not $SkipWait) {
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
}
$buildArgs = @('/c', 'C:\stock\bin\us-universe.cmd')
if ($Additions) { $buildArgs += 'additions' }
$r = Invoke-Native 'cmd.exe' $buildArgs
Log "us-universe.cmd $(if ($Additions) { 'additions ' } else { '' })exit $($r.ExitCode)"
if ($r.ExitCode -ne 0) { exit 3 }
# The version valid on the next US session: exit 0 = its path on stdout, 3 = none valid yet, else refused.
$r = Invoke-Native 'C:\stock\bin\us-universe.exe' @('latest', '--dir', $Dir, '--next-session')
if ($r.ExitCode -eq 3) { Log "no version valid on the next US session ($($r.Text.Trim())) - deploy.toml kept"; exit 0 }
if ($r.ExitCode -ne 0) { Log "us-universe latest refused (exit $($r.ExitCode)): $($r.Text.Trim())"; exit 3 }
$path = [string](@($r.Lines | ForEach-Object { "$_".Trim() } | Where-Object { $_ -match '\.json$' }) | Select-Object -Last 1)
if (-not $path -or -not (Test-Path -LiteralPath $path -PathType Leaf)) { Log "us-universe latest printed no version file: $($r.Text.Trim())"; exit 3 }
$path = $path.Replace('\', '/')
# A daily additions run that added nothing: the version deploy.toml names is still the one valid next - no deploy init.
if ($Additions) {
    $named = [regex]::Match([System.IO.File]::ReadAllText($Toml, [System.Text.Encoding]::UTF8), '(?m)^universe = \{ source = "FILE", path = ''([^'']*)'' \}')
    if ($named.Success -and $named.Groups[1].Value -ceq $path) { Log "deploy.toml already names $path - no new version to deploy"; exit 0 }
}
# deploy init rewrites C:\stock\deploy\*, which a supervised runner restarts from: with the stack up, the version
# is built and named in the log only - it reaches the deployment at the next deploy (step f resolves the same one).
$stack = @(Get-CimInstance Win32_Process -Filter "Name='stockctl.exe' OR Name='stock-runtime.exe'" | ForEach-Object { "$($_.Name)#$($_.ProcessId)" })
if ($stack.Count -gt 0) { Log "stack running ($($stack -join ', ')) - $path built, deploy.toml and deploy init left for the next deploy"; exit 5 }
$before = [System.IO.File]::ReadAllText($Toml, [System.Text.Encoding]::UTF8)
$pattern = '(?m)^universe = \{ source = "FILE", path = ''([^'']*)'' \}'
$hits = [regex]::Matches($before, $pattern)
if ($hits.Count -ne 1) { Log "deploy.toml: expected one [markets.US] FILE universe line, found $($hits.Count) - deploy.toml kept"; exit 3 }
$old = $hits[0].Groups[1].Value
$backup = $null
if ($old -ceq $path) {
    Log "deploy.toml already names $path"
} else {
    $after = [regex]::Replace($before, $pattern, ("universe = {{ source = `"FILE`", path = '{0}' }}" -f $path))
    $backup = '{0}.bak-us-universe-{1}' -f $Toml, (Get-Date -Format 'yyyyMMdd-HHmmss')
    [System.IO.File]::WriteAllText($backup, $before, $Utf8NoBom)
    [System.IO.File]::WriteAllText($Toml, $after, $Utf8NoBom)
    Log "deploy.toml US universe $old -> $path (previous kept as $backup)"
}
$r = Invoke-Native 'C:\stock\bin\stockctl.exe' @('deploy', 'init', 'C:/stock/etc/deploy.toml')
foreach ($l in $r.Lines) { if ($l -match 'WARNING|refus|rehearsal|instruments|universe|shadow config sha256') { Log "  $l" } }
Log "deploy init exit $($r.ExitCode)"
if ($r.ExitCode -ne 0 -or $r.Text -notmatch 'rehearsal: Runner::boot passed') {
    if ($backup) {
        # deploy init writes C:\stock\deploy\* before its rehearsal (deploy.rs step 4 before 6), so a refused
        # rehearsal left the new version's outputs: put deploy.toml back and write the previous outputs again.
        [System.IO.File]::WriteAllText($Toml, $before, $Utf8NoBom)
        Log "deploy.toml restored ($old); deploy init again on it"
        $r = Invoke-Native 'C:\stock\bin\stockctl.exe' @('deploy', 'init', 'C:/stock/etc/deploy.toml')
        $ok = $r.ExitCode -eq 0 -and $r.Text -match 'rehearsal: Runner::boot passed'
        Log ("deploy init on the restored deploy.toml exit {0}{1}" -f $r.ExitCode, $(if ($ok) { '' } else { ' - the outputs need a hand check' }))
    }
    exit 4
}
exit 0
