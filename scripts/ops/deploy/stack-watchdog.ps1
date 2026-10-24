# Stack watchdog (lead, 2026-09-28): the Rust Shadow stack and the desk server were both found dead at 02:37
# (the runner's console tree killed from outside - stockctl.json left at phase=SERVING, no "stockctl exit" line),
# and nothing brought them back for 84 minutes. Run every 2 minutes by the task "\STOCK\STOCK Stack watchdog"
# (non-elevated, hidden). It only RECOVERS an unclean death; it never starts what the operator stopped.
#   runner: stockctl.json NOT_RUNNING with phase SERVING/STARTING/DRAINING = died without its own stop
#           -> schtasks /run "STOCK Rust runner" (at most 3 times per 60 minutes, then it only logs)
#           phase STOPPED (DRAIN/STOP by the operator or the command center) or FAILED (a refused boot) -> left alone
#           phase FAILED on a used-up restart budget -> restarted after 5 min, at most twice in 6 hours (2026-09-29)
#           phase FAILED because "the execution handshake was not re-established" after a child restart (the
#           2026-10-01 03:09 stop) -> the same rule and the same 6-hour budget (lead, 2026-10-05 redeploy), and
#           both only while C:\stock\deploy\boot.json states mode SHADOW (owner decision 2026-09-29: Shadow only)
#   desk:   http://127.0.0.1:9120/api/v1/health unreachable -> desk-serve.cmd started headless (not a child of
#           any interactive session) - unless C:\stock\state\ops\desk-hold.json says the operator stopped it
#           (ops button "desk stop", SB-39 2026-10-12)
#           alive but wedged (lead, 2026-10-15: the 10-12 desk held 517 threads and answered nothing for hours,
#           and this script only logged "left alone"): the serve process is older than 10 minutes and its
#           health failed on this check and on the two checks before it (about 6 minutes) -> that serve
#           process is stopped and desk-serve.cmd started, at most 3 times per 60 minutes, then it only logs
#   log:    watchdog.log is renamed to watchdog.<yyyyMMdd-HHmmss>.log once it reaches 2 MB (5 kept); the restart
#           budgets read the current file and the newest rotated one, so a rotation does not reset them
$ErrorActionPreference = 'Continue'
$logDir = 'C:\stock\logs'
$log = Join-Path $logDir 'watchdog.log'
function Log([string]$m) { Add-Content -Path $log -Value ('{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $m) -Encoding UTF8 }
function Get-RotatedLogs {
    @(Get-ChildItem -LiteralPath $logDir -Filter 'watchdog.*.log' -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^watchdog\.\d{8}-\d{6}\.log$' } | Sort-Object Name)
}
# The lines the restart budgets count: the newest rotated file, then the current one.
function Get-RecentLog {
    $newest = Get-RotatedLogs | Select-Object -Last 1
    if ($newest) { Get-Content -LiteralPath $newest.FullName }
    if (Test-Path $log) { Get-Content -LiteralPath $log }
}
if ((Test-Path $log) -and (Get-Item -LiteralPath $log).Length -ge 2MB) {
    $rotated = Join-Path $logDir ('watchdog.{0}.log' -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
    try {
        Move-Item -LiteralPath $log -Destination $rotated -ErrorAction Stop
        Get-RotatedLogs | Select-Object -SkipLast 5 | Remove-Item -ErrorAction SilentlyContinue
    } catch { }
}

# ---- runner ----
$health = & 'C:\stock\bin\stockctl.exe' health C:/stock/state --config C:/stock/deploy/stockctl.toml 2>&1 | Out-String
$line = ($health -split "`n" | Where-Object { $_ -match '^stockctl\.json' } | Select-Object -First 1)
if ($line -and $line -match 'NOT_RUNNING' -and $line -match 'phase=(SERVING|STARTING|DRAINING)') {
    $since = (Get-Date).AddMinutes(-60)
    $recent = @()
    if ($true) {  # Get-RecentLog reads the rotated file too (the current one may be new)
        $recent = @(Get-RecentLog) | Where-Object { $_ -match 'restart runner' } | Where-Object {
            try { [datetime]::ParseExact($_.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) -ge $since } catch { $false }
        }
    }
    if ($recent.Count -ge 3) {
        Log "runner dead ($($Matches[1])) but 3 restarts in the last hour - not restarting: $($line.Trim())"
    } else {
        Log "restart runner - died unclean: $($line.Trim())"
        & 'C:\Windows\System32\schtasks.exe' /run /tn 'STOCK Rust runner' | Out-Null
    }
}
# FAILED because a child used up its restart budget (owner decision 2026-09-29, Shadow only): restart
# once the failure is 5 minutes old, at most twice in 6 hours, then only log. A refused boot (pin
# mismatch, legacy daemon, ...) carries another fault and is left alone.
elseif ($line -and $line -match 'NOT_RUNNING' -and $line -match 'phase=FAILED' -and
        ($line -match 'exited with code .* after \d+ restart\(s\)' -or $line -match 'the execution handshake was not re-established')) {
    $cause = if ($line -match 'the execution handshake was not re-established') { 'execution handshake not re-established' } else { 'restart budget used up' }
    $shadow = $false
    try { $shadow = ((Get-Content 'C:\stock\deploy\boot.json' -Raw) -match '"mode"\s*:\s*"SHADOW"') } catch { $shadow = $false }
    $age = if ($line -match 'age=(\d+)ms') { [int64]$Matches[1] } else { 0 }
    if (-not $shadow) {
        if (-not (Get-Content $log -Tail 1 | Select-String -SimpleMatch 'not a Shadow deployment')) {
            Log "runner FAILED ($cause) but boot.json is not a Shadow deployment - not a Shadow deployment, left alone: $($line.Trim())"
        }
    }
    elseif ($age -ge 300000) {
        $since = (Get-Date).AddHours(-6)
        $recent = @()
        if ($true) {  # as above
            $recent = @(Get-RecentLog) | Where-Object { $_ -match 'restart runner - (restart budget|execution handshake)' } | Where-Object {
                try { [datetime]::ParseExact($_.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) -ge $since } catch { $false }
            }
        }
        if ($recent.Count -ge 2) {
            if (-not (Get-Content $log -Tail 1 | Select-String -SimpleMatch 'restart budget exhausted twice')) {
                Log "runner FAILED ($cause) but restarted twice in 6 hours - restart budget exhausted twice, left alone: $($line.Trim())"
            }
        } else {
            Log "restart runner - ${cause}: $($line.Trim())"
            & 'C:\Windows\System32\schtasks.exe' /run /tn 'STOCK Rust runner' | Out-Null
        }
    }
}

# ---- supervised children (FIX-1025 F4) ----
# stockctl stays SERVING when a child that owns no execution state is lost, so the stockctl.json line above never
# showed the collector that was down from 10-23 18:38 to 10-25 03:31 (its restart budget spent on a stale lake lock).
# Every child row is read now. A collector row (stock-stream.json) that is EXITED / STALE / MISSING / NO_SNAPSHOT
# under a live, SERVING stockctl (a boot brings the collector up last) is logged "collector down" at most once an hour, and one restart request is left for the
# supervisor (C:\stock\state\stockctl.restart-stock-stream.request, honoured only for a child without execution
# state) at most once an hour; stockctl also re-arms it by itself 30 minutes after its budget ran out. execd and the
# runtime are never asked to restart from here: their rows are only logged, once an hour, when they are not up.
$stateDir = 'C:\stock\state'
if ($line -and $line -notmatch 'NOT_RUNNING' -and $line -match 'phase=SERVING') {
    $rows = @($health -split "`n" | Where-Object { $_ -match '^stock-[a-z-]+\.json\s' })
    $since = (Get-Date).AddMinutes(-60)
    function Said-Recently([string]$pattern) {
        @(Get-RecentLog | Where-Object { $_ -match $pattern } | Where-Object {
            try { [datetime]::ParseExact($_.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) -ge $since } catch { $false }
        }).Count -gt 0
    }
    foreach ($row in $rows) {
        if ($row -notmatch '^(stock-[a-z-]+)\.json\s+(\S+)\s*(.*)$') { continue }
        $child = $Matches[1]; $status = $Matches[2]; $detail = $Matches[3].Trim()
        $down = $status -in @('EXITED', 'STALE', 'MISSING', 'NO_SNAPSHOT', 'UNREADABLE', 'UNAVAILABLE')
        if (-not $down) { continue }
        if ($child -eq 'stock-stream') {
            if (-not (Said-Recently 'collector down')) {
                Log "collector down ($status): $detail"
            }
            if (-not (Said-Recently 'collector restart requested')) {
                $request = Join-Path $stateDir 'stockctl.restart-stock-stream.request'
                try {
                    Set-Content -LiteralPath $request -Value ('stack-watchdog {0}' -f (Get-Date -Format 'yyyy-MM-ddTHH:mm:ssK')) -Encoding UTF8 -ErrorAction Stop
                    Log "collector restart requested ($request)"
                } catch { Log "collector restart request not written: $($_.Exception.Message)" }
            }
        } elseif (-not (Said-Recently "child down: $child")) {
            Log "child down: $child ($status) - not restarted from here: $detail"
        }
    }
}

# ---- desk server ----
# The desk hold (SB-39, 2026-10-12): the ops button "desk stop" (scripts\ops\opsbuttons\ops-desk.ps1) leaves
# C:\stock\state\ops\desk-hold.json; while it is there the desk stays down - the runner above is still guarded.
# Said in the log at most once an hour.
$deskHold = 'C:\stock\state\ops\desk-hold.json'
$deskUp = $false
try {
    $r = Invoke-WebRequest 'http://127.0.0.1:9120/api/v1/health' -UseBasicParsing -TimeoutSec 10
    $deskUp = ($r.StatusCode -eq 200)
} catch { $deskUp = $false }
if (-not $deskUp -and (Test-Path -LiteralPath $deskHold)) {
    $since = (Get-Date).AddMinutes(-60)
    $said = @(Get-RecentLog) | Where-Object { $_ -match 'desk held' } | Where-Object {
        try { [datetime]::ParseExact($_.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) -ge $since } catch { $false }
    }
    if (@($said).Count -eq 0) { Log "desk held ($deskHold) - 9120 left down" }
} elseif (-not $deskUp) {
    $running = Get-CimInstance Win32_Process -Filter "Name='stock-surface.exe'" |
        Where-Object { $_.CommandLine -match ' serve ' -and $_.CommandLine -notmatch '--state-dir' }
    if (-not $running) {
        Log 'restart desk - 9120 unreachable and no serve process'
        Start-Process -FilePath 'C:\Windows\System32\conhost.exe' -ArgumentList '--headless', 'cmd.exe', '/c', 'C:\stock\bin\desk-serve.cmd' -WindowStyle Hidden
    } else {
        # Wedged, not dead: count this script's own "left alone" lines of the last 7 minutes (2-minute
        # cadence -> this check plus the two before it), so a desk still warming up after a start
        # (about 140 s to healthy) is never stopped, and a desk the operator just started is spared by age.
        $pid0 = $running[0].ProcessId
        $since7 = (Get-Date).AddMinutes(-7)
        $recent = @(Get-RecentLog) | Where-Object { $_ -match 'serve process alive' } | Where-Object {
            try { [datetime]::ParseExact($_.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) -ge $since7 } catch { $false }
        }
        $since60 = (Get-Date).AddMinutes(-60)
        $restarts = @(Get-RecentLog) | Where-Object { $_ -match 'restart wedged desk' } | Where-Object {
            try { [datetime]::ParseExact($_.Substring(0, 19), 'yyyy-MM-dd HH:mm:ss', $null) -ge $since60 } catch { $false }
        }
        $age = $null
        try { $age = (Get-Date) - (Get-Process -Id $pid0 -ErrorAction Stop).StartTime } catch { $age = $null }
        if (@($recent).Count -ge 2 -and $age -and $age.TotalMinutes -ge 10 -and @($restarts).Count -lt 3) {
            Log ("restart wedged desk - 9120 health failed 3 checks running, serve pid {0} alive for {1:N0} min" -f $pid0, $age.TotalMinutes)
            foreach ($p in $running) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
            Start-Sleep -Seconds 3
            Start-Process -FilePath 'C:\Windows\System32\conhost.exe' -ArgumentList '--headless', 'cmd.exe', '/c', 'C:\stock\bin\desk-serve.cmd' -WindowStyle Hidden
        } elseif (@($restarts).Count -ge 3) {
            Log "desk 9120 unreachable but serve process alive (pid $pid0) - wedged-restart budget used (3 in 60 min), left alone"
        } else {
            Log "desk 9120 unreachable but serve process alive (pid $pid0) - left alone"
        }
    }
}
