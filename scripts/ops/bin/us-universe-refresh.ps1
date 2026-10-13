# US universe refresh: after the morning US daily (atlas) run, build the version valid from the next session
# (us-universe.cmd), point deploy.toml's [markets.US] FILE universe at the version valid on the next US session
# (us-universe.exe latest --next-session, as deploy-20261006.ps1 step f resolves it) and stage the deployment on it
# (universe-stage.ps1: deploy init --stage, checked, promoted only with the stack down - lead 6e 2026-10-14, C1-4).
# No runner start or stop. deploy.toml names one version file (step f pins it), so deploy init alone never moves to
# a new version - the 10-06 07:40 run built @2026-10-06 and deploy init re-read @2026-10-05. The previous deploy.toml
# is kept beside it (deploy.toml.bak-us-universe-<time>) and put back when the stage is refused (the stage never
# touches the live files). Exit: 0 done (nothing new, or staged and promoted with the stack down) / 2 the atlas run
# did not finish with 0 today / 3 the build or the version lookup refused / 4 the stage refused (deploy.toml
# restored) / 5 staged, the next restart promotes it (the stack runs, or promote refused) / 7 the stage skipped for
# memory (deploy.toml names the new version; the next stage takes it). -SkipWait builds without waiting for today's
# atlas run - the monthly task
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
# The deployment takes the version through the staged path (universe-stage.ps1, C1-4; lead 6e 2026-10-14): deploy.toml
# names it, deploy init --stage resolves the deployment into C:\stock\deploy\staged without touching the live files
# (so with the stack up too), and the stage promotes it only with the stack down - with it up the next restart's
# promote step swaps it in and the runner reports UNIVERSE_REFRESH_PENDING meanwhile.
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
$r = Invoke-Native 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'C:\stock\bin\universe-stage.ps1', '-Caller', 'us-universe-refresh')
Log "universe-stage exit $($r.ExitCode) (its log: C:\stock\logs\universe-stage.log)"
switch ($r.ExitCode) {
    0 {
        $stack = @(Get-CimInstance Win32_Process -Filter "Name='stockctl.exe' OR Name='stock-runtime.exe'" | ForEach-Object { "$($_.Name)#$($_.ProcessId)" })
        if ($stack.Count -gt 0) { Log "$path staged - the next restart promotes it"; exit 5 }
        Log "$path staged and promoted - the next start boots on it"
        exit 0
    }
    6 { Log "$path staged, promote refused - the next restart promotes it"; exit 5 }
    7 { Log "stage skipped for memory - deploy.toml names $path, the next stage (the KR morning chain) takes it"; exit 7 }
    default {
        # The stage never touched the live files: deploy.toml back is all there is to undo.
        if ($backup) {
            [System.IO.File]::WriteAllText($Toml, $before, $Utf8NoBom)
            Log "stage refused - deploy.toml restored ($old)"
        } else {
            Log 'stage refused - deploy.toml unchanged'
        }
        exit 4
    }
}
