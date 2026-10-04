<#
.SYNOPSIS
  2026-10-05 redeploy of the Rust Shadow stack, migrating runtime.sqlite / execution.sqlite to the release's
  generations: RUNTIME_SCHEMA_VERSION / EXECUTION_SCHEMA_VERSION of rust/stock-domain/src/sqlite.rs at the
  release commit, read from git (no generation number is written in this script).

.DESCRIPTION
  One function per step, each checked before and after; the first failed check stops the run
  (nothing is rolled back automatically -- that is the lead's call: -Rollback).

    a  build      cargo build --release (CARGO_BUILD_JOBS=2) of every installed binary; desk dist into a
                  staging dir; C:\stock\src checked out at the release commit
    b  watchdog   disable "\STOCK\STOCK Stack watchdog"
    c  processes  no runner/desk process (stops only the desk serve, and only with -StopDesk)
    d  backup     SQLite backup API -> C:\stock\backup\pre-deploy-<stamp>\ (size, sha256, quick_check); the
                  source generation must be at most the release's (a newer one cannot be opened by it) and is
                  recorded in backup_manifest.json - the rollback restores exactly that
    e  archive    current binaries, deploy files, deploy.toml, watchdog, desk dist, surface_refresh task XML
                  -> C:\stock\bin\archive-<stamp>\
    f  install    binaries (desk copy included), watchdog, desk dist, ReleaseBundle, deploy.toml
                  (release_bundle + [supervisor] start_timeout_ms + log_dir (rotated stack.log); unless -SkipHistory the S04 grade's D1
                  history: an exported calendar C:\stock\etc\calendar_<start>_<end>.json, [paths] calendar +
                  analysis_lake, [calendar] range/revisions, daily_history_from, the KR LAKE_D1 universe window)
                  -> stockctl deploy init (regenerates boot/shadow_config/host_deployment/stockctl.toml as on
                  09-28/09-29); its three S04 history warnings are reported
    g  warm       sequential read of runtime.sqlite and execution.sqlite
    h  start      schtasks /run "STOCK Rust runner"; stockctl health until SERVING; HOST_OPEN_STAGE
                  host_migrate for both services; user_version = the release's generations
    i  desk-data  desk_sections_seed, one desk_sections run, task "STOCK Data desk_sections",
                  delete "STOCK Data surface_refresh"
    j  desk       desk-serve.cmd headless; 127.0.0.1:9120/api/v1/health = 200
    k  watchdog   enable the watchdog again (new script installed in f) and run it once
    l  summary

  Rollback (-Rollback): watchdog off -> desk_sections off -> desk stop -> stockctl stop (audited human
  pipe, re-issued every 15 s while a stack process lives) -> DB restore from the backup -> archived
  binaries/deploy files/deploy.toml/watchdog/desk dist -> surface_refresh task back (as it was: disabled) -> runner start -> health -> desk -> watchdog on.

  NO BINARY-ONLY ROLLBACK past commit a6b3860e (pyramiding) once any lot has pyramided: its
  position_state sidecar carries risk_anchor and PYRAMID rungs a pre-a6b3860e binary refuses to
  restore (deny_unknown_fields - kept, it is a safety contract), so that runtime would not boot.
  Roll back only with -Rollback (it restores the pre-deploy database backup, which holds no such
  lot), or fix forward.

  Windows PowerShell 5.1. ASCII only (a BOM-less non-ASCII .ps1 is read as the ANSI code page).

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261005.ps1 -WhatIf
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261005.ps1 -Step a
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261005.ps1 -Step b,c,d,e,f,g,h -StopDesk
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261005.ps1 -Rollback
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    # Steps to run: a..l or 1..12 (several allowed). Absent = every step in order.
    [string[]]$Step = @(),
    # Release commit. Absent = HEAD of -Repo, which must be clean under rust/ and ui/desk/.
    [string]$Commit = '',
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    # Cargo target directory. Absent = <Repo>\rust\target (the shared one).
    [string]$TargetDir = '',
    [string]$StockRoot = 'C:\stock',
    [string]$Stamp = '20261005',
    [int]$StartTimeoutMs = 900000,
    # [supervisor] log_dir / log_max_bytes / log_keep written into deploy.toml when it names no log_dir (step f).
    [string]$StackLogDir = 'C:/stock/logs',
    [long]$StackLogMaxBytes = 67108864,
    [int]$StackLogKeep = 14,
    # Stop a running desk serve process in step c (it is not supervised; read-only).
    [switch]$StopDesk,
    # Skip the desk dist rebuild in a/f (the installed dist stays as it is).
    [switch]$SkipDeskBuild,
    [switch]$Rollback,
    # Human pipe identity for `stockctl stop` (stockctl.toml / deploy.toml [identities]).
    [string]$Namespace = 'stockbot-shadow',
    [string]$RuntimeSid = 'S-1-5-21-1367474777-677569335-3138092759-1001',
    [string]$Account = 'KR-SHADOW-1',
    # Step f, before deploy init: the D1 history the S04 grade reads (2-F). -SkipHistory leaves deploy.toml's
    # daily_history_from, calendar, KR universe window and analysis_lake as they are.
    [switch]$SkipHistory,
    # First D1 day the runner's backfill reads, both markets (the grade reads every bar within 620 / 700 calendar
    # days of the last session: KR 445 / US 501 D1 bars, derive_grade.rs daily_depth).
    [string]$HistoryFrom = '2024-09-02',
    # The KR LAKE_D1 universe keeps its own window (a ticker with a D1 row from this day on) while the history
    # reaches back - otherwise every ticker delisted since HistoryFrom joins the universe. '' = no window key.
    [string]$UniverseFrom = '2025-06-02',
    # paths.analysis_lake (instrument_reference: the grade's sector membership and market caps).
    [string]$AnalysisLake = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/analysis',
    # paths.features_lake (the KR designation gate A16 reads kr_status, the grade reads the screener input tags;
    # without it every KR new entry is refused DESIGNATION_UNKNOWN). Written after analysis_lake.
    [string]$FeaturesLake = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/features',
    # The exported calendar (stockbot_io.jobs.export_calendar from the release checkout) -> C:\stock\etc.
    [string]$CalendarStart = '2024-07-01',
    # The furthest end the export reaches today: XKRX opens 2027-01-04 at 10:00 and KRX has not announced that
    # day's phases (it did on 2023-12-14 / 2024-12-17 / 2025-12-18), so the export refuses any end after
    # 2027-01-03 until the day is cited in kr_special_sessions.v1.json (or a provisional [U] row by the owner's
    # decision). exchange_calendars 4.13.2 itself answers through 2027-10-01 (XKRX) / 2027-10-04 (XNYS) from
    # 2026-10-04. Deploy init warns while the end is under 90 days ahead (deploy.rs CALENDAR_HORIZON_DAYS).
    [string]$CalendarEnd = '2026-12-31',
    # Special KR sessions on or before this day without a cited table stay on the standard 09:00 grid. Since
    # 4479a328 the cited table (kr_special_sessions.v1.json) states 2024-01-02, 2025-01-02 and 2026-01-02 (10:00
    # open) and the CSAT days, so no day of 2024-07-01.. falls back to the grid; a later special session
    # (2027-01-04) needs a cited table.
    [string]$StandardGridThrough = '2026-10-02'
)

$ErrorActionPreference = 'Stop'
$script:Ps = $PSCmdlet

# ---------------------------------------------------------------- constants
$Bin        = Join-Path $StockRoot 'bin'
$DeployDir  = Join-Path $StockRoot 'deploy'
$Etc        = Join-Path $StockRoot 'etc'
$State      = Join-Path $StockRoot 'state'
$Logs       = Join-Path $StockRoot 'logs'
$BackupDir  = Join-Path $StockRoot "backup\pre-deploy-$Stamp"
$ArchiveDir = Join-Path $Bin "archive-$Stamp"
$Work       = Join-Path $StockRoot "tmp\deploy-$Stamp"
$StateFile  = Join-Path $Work 'deploy-state.json'
$script:LogFile = Join-Path $Logs "deploy-$Stamp.log"
$VenvPy     = Join-Path $StockRoot 'venv-desk\Scripts\python.exe'
$StateDbPy  = Join-Path $PSScriptRoot 'state_db.py'
$NewWatchdog = Join-Path $PSScriptRoot 'stack-watchdog.ps1'
$Wheel      = Join-Path $StockRoot 'wheels\stockcore-0.1.0-cp312-abi3-win_amd64.whl'
$SrcTree    = Join-Path $StockRoot 'src'
$OperatorToml = Join-Path $Etc 'deploy.toml'
$Ctl        = Join-Path $Bin 'stockctl.exe'
$CtlCfg     = (Join-Path $DeployDir 'stockctl.toml')
$StackErrLog = Join-Path $Logs 'stack.err.log'
$DeskExe    = Join-Path $Bin 'desk\stock-surface.exe'
$DeskDist   = Join-Path $Repo 'ui\desk\dist'
if (-not $TargetDir) { $TargetDir = Join-Path $Repo 'rust\target' }
$ReleaseDir = Join-Path $TargetDir 'release'

$Exes = @('stockctl', 'stock-runtime', 'stock-execd', 'stock-surface', 'stock-human', 'stock-stream',
          'stock-broker-view', 'stock-analysis', 'stock-migrate', 'release_bundle', 'stock-launch')
$CargoPackages = @('stock-host', 'stock-stream', 'stock-broker-view', 'stock-analysis', 'stock-migrate')
$DeployFiles = @('boot.json', 'shadow_config.json', 'host_deployment.json', 'stockctl.toml',
                 'stockctl.first-boot.toml', 'us_venues.json')
$ServiceImages = @('stockctl.exe', 'stock-runtime.exe', 'stock-execd.exe', 'stock-stream.exe',
                   'stock-broker-view.exe', 'stock-surface.exe', 'stock-human.exe')
# The state databases this deploy migrates, and the release constant each one's generation is
# (rust/stock-domain/src/sqlite.rs). The generations themselves are read from the release commit
# (Get-ReleaseGenerations) and from the files (Get-Generations); the backup must be taken before the
# migration and records what it saved (Step-D-Backup).
$StateDbs = [ordered]@{ 'runtime.sqlite' = 'RUNTIME_SCHEMA_VERSION'; 'execution.sqlite' = 'EXECUTION_SCHEMA_VERSION' }
$GenerationSource = 'rust/stock-domain/src/sqlite.rs'
# The first commit of the generation change this redeploy began with (runtime 13 / execution 7); a
# release must contain it - later generations (U5: runtime 14, candidate tags: runtime 15, paper
# heartbeat mode: runtime 16, runner display facts: runtime 17) are read, not listed.
$BaselineCommit = '4872bbdb'
# C:\stock\bin\stack-watchdog.ps1 as installed 2026-09-29 10:21 (restart-budget rule).
$OldWatchdogSha = '1823368953bf5e30117b880deb40edb4e62789079c19e94b194bc995cc1cff53'
$TaskWatchdog = @{ Path = '\STOCK\'; Name = 'STOCK Stack watchdog' }
$TaskRunner   = 'STOCK Rust runner'
$TaskDeskSections = @{ Path = '\STOCK\'; Name = 'STOCK Data desk_sections' }
$TaskSurfaceRefresh = @{ Path = '\STOCK\'; Name = 'STOCK Data surface_refresh' }
# The task runs the wrapper through stock-launch.exe (no window; the wrapper's exit code is the task result -
# `conhost --headless cmd /c` reported 0 for every child, lead 2026-10-04). Other tasks: relaunch-tasks.ps1.
$Launcher = 'C:\stock\bin\stock-launch.exe'
$DeskSectionsArgs = 'C:\stock\bin\data-job.cmd desk_sections --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json'
$Conhost = 'C:\Windows\System32\conhost.exe'
$Schtasks = 'C:\Windows\System32\schtasks.exe'
$CmdExe = 'C:\Windows\System32\cmd.exe'
$DeskHealthUrl = 'http://127.0.0.1:9120/api/v1/health'
$MinFreeMemoryMb = 1536
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

# ---------------------------------------------------------------- helpers
function Log([string]$Message) {
    $text = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Write-Host $text
    try { [System.IO.File]::AppendAllText($script:LogFile, $text + "`r`n", $Utf8NoBom) } catch { }
}

function Fail([string]$Message) {
    Log "FAILED: $Message"
    throw $Message
}

# A precondition / postcondition. Under -WhatIf a failed check is logged and the dry run goes on.
function Assert([bool]$Condition, [string]$Message) {
    if ($Condition) { return }
    if ($WhatIfPreference) { Log "WHATIF: check would stop the run: $Message"; return }
    Fail $Message
}

# Every state-changing action goes through here: -WhatIf prints it instead.
function Invoke-Change([string]$What, [scriptblock]$Action) {
    if ($script:Ps.ShouldProcess($What)) { & $Action } else { Log "WHATIF: $What" }
}

# Runs a native program; stderr is captured as text (no NativeCommandError under 'Stop').
function Invoke-Native([string]$FilePath, [string[]]$ArgumentList = @(), [string]$OutFile = '') {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = @(& $FilePath @ArgumentList 2>&1 | ForEach-Object { "$_" })
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    if ($OutFile) { [System.IO.File]::WriteAllText($OutFile, ($lines -join "`r`n") + "`r`n", $Utf8NoBom) }
    return [pscustomobject]@{ ExitCode = $code; Lines = $lines; Text = ($lines -join "`n") }
}

function Get-Sha([string]$Path) {
    # Read-only, and computed with .NET directly: Windows PowerShell 5.1's Get-FileHash resolves paths
    # through ``ForEach-Object ProviderPath``, which -WhatIf skips, so the hash came back null under -WhatIf.
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $stream = [System.IO.File]::OpenRead((Get-Item -LiteralPath $Path).FullName)
    try {
        $sha = [System.Security.Cryptography.SHA256]::Create()
        try { return ([System.BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() }
        finally { $sha.Dispose() }
    } finally { $stream.Dispose() }
}

function Get-TextSha([string]$Text) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $bytes = $Utf8NoBom.GetBytes($Text)
    return (($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('x2') }) -join '')
}

function Read-Json([string]$Path) {
    return ([System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8) | ConvertFrom-Json)
}

function Write-Utf8([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, $Utf8NoBom)
}

function Get-DeployState {
    if (Test-Path -LiteralPath $StateFile) { return Read-Json $StateFile }
    return [pscustomobject]@{}
}

function Set-DeployState([string]$Key, $Value) {
    $current = Get-DeployState
    $current | Add-Member -NotePropertyName $Key -NotePropertyValue $Value -Force
    if (-not $WhatIfPreference) {
        New-Item -ItemType Directory -Force -Path $Work | Out-Null
        Write-Utf8 $StateFile ($current | ConvertTo-Json -Depth 8)
    }
}

function Wait-FreeMemory {
    for ($i = 0; $i -lt 60; $i++) {
        $freeMb = [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)
        if ($freeMb -ge $MinFreeMemoryMb) { Log "free physical memory $freeMb MB"; return }
        Log "free physical memory $freeMb MB < $MinFreeMemoryMb MB - waiting 30 s ($($i + 1)/60)"
        Start-Sleep -Seconds 30
    }
    Fail "free physical memory stayed below $MinFreeMemoryMb MB for 30 minutes"
}

function Get-StackProcesses {
    $found = @()
    foreach ($image in $ServiceImages) {
        $found += @(Get-CimInstance Win32_Process -Filter "Name='$image'" | ForEach-Object {
            [pscustomobject]@{ Pid = $_.ProcessId; Name = $_.Name; CommandLine = $_.CommandLine; Path = $_.ExecutablePath }
        })
    }
    return $found
}

function Get-DeskServeProcesses {
    return @(Get-CimInstance Win32_Process -Filter "Name='stock-surface.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine -match ' serve ' })
}

function Get-Health {
    $result = Invoke-Native $Ctl @('health', 'C:/stock/state', '--config', 'C:/stock/deploy/stockctl.toml', '--json')
    try { return ($result.Text | ConvertFrom-Json) } catch { return $null }
}

# The core of the stack serves: supervisor SERVING, runtime and execd linked, host safety verified, no fault.
function Test-CoreServing($Health) {
    if (-not $Health) { return $false }
    $sup = $Health.documents.stockctl
    $rt = $Health.documents.'stock-runtime'.snapshot
    $ex = $Health.documents.'stock-execd'.snapshot
    if (-not $sup -or -not $rt -or -not $ex) { return $false }
    return ($sup.phase -eq 'SERVING' -and $rt.host_safety_verified -eq $true -and $ex.host_safety_verified -eq $true -and
            $rt.execution_connected -eq $true -and $ex.execution_connected -eq $true -and
            $null -eq $rt.fault -and $null -eq $ex.fault)
}

function Get-HealthRows {
    $result = Invoke-Native $Ctl @('health', 'C:/stock/state', '--config', 'C:/stock/deploy/stockctl.toml')
    return $result.Text
}

function Get-Generations {
    $dbArgs = @($StateDbPy, 'generation')
    foreach ($name in $StateDbs.Keys) { $dbArgs += @('--db', (Join-Path $State $name)) }
    $result = Invoke-Native $VenvPy $dbArgs
    Assert ($result.ExitCode -eq 0) "generation read failed: $($result.Text)"
    $doc = $result.Text | ConvertFrom-Json
    $out = @{}
    foreach ($name in $StateDbs.Keys) { $out[$name] = $doc.generations.(Join-Path $State $name) }
    return $out
}

# The generations the release opens the databases at: its own constants, read from the release commit
# (deploy-state.json's, recorded by step a; else -Commit; else HEAD of -Repo). Read-only.
function Get-ReleaseGenerations {
    $st = Get-DeployState
    $rev = if ($st.commit) { [string]$st.commit } elseif ($Commit) { $Commit } else { 'HEAD' }
    $src = Invoke-Native 'git' @('-C', $Repo, 'show', "${rev}:$GenerationSource")
    if ($src.ExitCode -ne 0) { Fail "cannot read $GenerationSource at ${rev}: $($src.Text)" }
    $out = @{}
    foreach ($name in $StateDbs.Keys) {
        $const = $StateDbs[$name]
        $hit = [regex]::Match($src.Text, "pub const $const\s*:\s*i64\s*=\s*(\d+)\s*;")
        if (-not $hit.Success) { Fail "$const not found in $GenerationSource at $rev" }
        $out[$name] = [int]$hit.Groups[1].Value
    }
    return $out
}

function Get-TaskOrNull([string]$Path, [string]$Name) {
    return (Get-ScheduledTask -TaskPath $Path -TaskName $Name -ErrorAction SilentlyContinue)
}

function Wait-TaskIdle([string]$Path, [string]$Name, [int]$Seconds) {
    for ($i = 0; $i -lt $Seconds; $i += 5) {
        $task = Get-TaskOrNull $Path $Name
        if (-not $task -or $task.State -ne 'Running') { return $true }
        Start-Sleep -Seconds 5
    }
    return $false
}

function Read-LogFrom([string]$Path, [long]$Offset) {
    $stream = New-Object System.IO.FileStream($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read,
        ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete))
    try {
        if ($Offset -gt $stream.Length) { $Offset = 0 }
        [void]$stream.Seek($Offset, [System.IO.SeekOrigin]::Begin)
        $reader = New-Object System.IO.StreamReader($stream, [System.Text.Encoding]::UTF8)
        return $reader.ReadToEnd()
    } finally { $stream.Dispose() }
}

function Copy-Verified([string]$Source, [string]$Destination) {
    $want = Get-Sha $Source
    Assert ($null -ne $want) "missing $Source"
    Invoke-Change "copy $Source -> $Destination" {
        $dir = Split-Path -Parent $Destination
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        Copy-Item -LiteralPath $Source -Destination $Destination -Force
    }
    if (-not $WhatIfPreference) {
        Assert ((Get-Sha $Destination) -eq $want) "copy of $Source to $Destination does not match its sha256"
    }
    return $want
}

function Invoke-Robocopy([string]$Source, [string]$Destination) {
    $result = Invoke-Native 'C:\Windows\System32\robocopy.exe' @($Source, $Destination, '/MIR', '/NFL', '/NDL', '/NP', '/R:2', '/W:2')
    Assert ($result.ExitCode -lt 8) "robocopy $Source -> $Destination exit $($result.ExitCode)"
}

function Get-TreeManifest([string]$Root) {
    $rootFull = (Resolve-Path -LiteralPath $Root).Path.TrimEnd('\')
    $lines = Get-ChildItem -LiteralPath $rootFull -Recurse -File | ForEach-Object {
        $relative = './' + $_.FullName.Substring($rootFull.Length + 1).Replace('\', '/')
        [pscustomobject]@{ Rel = $relative; Sha = (Get-Sha $_.FullName) }
    } | Sort-Object -Property Rel -CaseSensitive | ForEach-Object { '{0} *{1}' -f $_.Sha, $_.Rel }
    return (($lines -join "`n") + "`n")
}

function Get-RunnerProcesses {
    return @(Get-StackProcesses | Where-Object { $_.Name -ne 'stock-surface.exe' -or -not ($_.CommandLine -match ' serve ') })
}

# The audited stop, re-issued every $RetrySeconds while a stack process is alive, up to $TimeoutSeconds.
# One `stockctl stop` can fail with "human IPC timeout; command remains recoverable" when the runtime's
# loop is slow (2026-10-04: five in a row, the sixth applied). Re-issuing is safe: each attempt is a new
# audited STOP command (60 s TTL), stock-human first re-sends every command still pending in human.sqlite,
# and a runtime that already took a STOP returns its receipt instead of taking it again.
function Stop-Stack([int]$TimeoutSeconds, [int]$RetrySeconds = 15) {
    $alive = @(Get-RunnerProcesses)
    if ($alive.Count -eq 0) { Log 'stack: no runner process'; return $true }
    Log ("stack processes: " + (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    $started = Get-Date
    $attempt = 0
    while ($true) {
        $attempt++
        $issued = Get-Date
        Invoke-Change "stockctl stop (audited human pipe), attempt $attempt" {
            $r = Invoke-Native $Ctl @('stop', 'C:/stock/state', '--namespace', $Namespace, '--runtime-sid', $RuntimeSid,
                                      '--account', $Account, '--config', 'C:/stock/deploy/stockctl.toml')
            Log ("stockctl stop attempt {0} exit={1} after {2:N0} s: {3}" -f $attempt, $r.ExitCode, ((Get-Date) - $issued).TotalSeconds, $r.Text)
        }
        if ($WhatIfPreference) { return $true }
        # Until the next attempt is due: poll the processes every 2 s.
        while (((Get-Date) - $issued).TotalSeconds -lt $RetrySeconds) {
            if (@(Get-RunnerProcesses).Count -eq 0) { Log "stack stopped (attempt $attempt)"; return $true }
            if (((Get-Date) - $started).TotalSeconds -ge $TimeoutSeconds) { break }
            Start-Sleep -Seconds 2
        }
        $alive = @(Get-RunnerProcesses)
        if ($alive.Count -eq 0) { Log "stack stopped (attempt $attempt)"; return $true }
        if (((Get-Date) - $started).TotalSeconds -ge $TimeoutSeconds) {
            Log ("stack still alive after {0} s and {1} stop attempts: {2}" -f $TimeoutSeconds, $attempt,
                 (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
            return $false
        }
        Log ("stack still alive after attempt {0}: {1}" -f $attempt, (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    }
}

# ---------------------------------------------------------------- S04 history (2-F)
# Replaces every match of $Pattern (multiline) in $Text by $Line, after checking it matches exactly $Count
# times. The evaluator form keeps '$' in $Line literal; [^\r\n] keeps a CRLF file CRLF.
function Set-TomlLine([string]$Text, [string]$Pattern, [string]$Line, [int]$Count, [string]$What) {
    $found = [regex]::Matches($Text, $Pattern, 'Multiline').Count
    Assert ($found -eq $Count) "deploy.toml: expected $Count $What line(s), found $found"
    $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $Line }
    return [regex]::Replace($Text, $Pattern, $evaluator, 'Multiline')
}

# The exported calendar over CalendarStart..CalendarEnd: generated by the release checkout's
# stockbot_io.jobs.export_calendar (venv-desk; no network) into the work directory - a temp file under -WhatIf,
# removed again - and installed as a new file in C:\stock\etc (an existing one must be the same bytes).
function Export-HistoryCalendar {
    $daysLeft = ([datetime]::ParseExact($CalendarEnd, 'yyyy-MM-dd', $null) - (Get-Date).Date).Days
    if ($daysLeft -lt 90) {
        $text = 'WARNING: calendar ends {0}, {1} days ahead (under 90): sessions after it are CALENDAR_UNKNOWN - ' +
                'export a longer range (-CalendarEnd) once the next special session is cited, and redeploy before then'
        Log ($text -f $CalendarEnd, $daysLeft)
    }
    $name = 'calendar_{0}_{1}.json' -f $CalendarStart.Replace('-', ''), $CalendarEnd.Replace('-', '')
    $target = Join-Path $Etc $name
    $module = Join-Path $SrcTree 'python\stockbot_io\jobs\export_calendar.py'
    Assert (Test-Path -LiteralPath $module) "$module is missing - step a checks the release out into $SrcTree"
    $stage = if ($WhatIfPreference) { Join-Path ([System.IO.Path]::GetTempPath()) "deploy-$Stamp-$name" } else { Join-Path $Work $name }
    $exportArgs = @('-m', 'stockbot_io.jobs.export_calendar', '--start', $CalendarStart, '--end', $CalendarEnd,
                    '--kr-standard-grid-through', $StandardGridThrough, '--output', $stage)
    $savedPath = $env:PYTHONPATH
    $savedUtf8 = $env:PYTHONUTF8
    try {
        $env:PYTHONPATH = "$SrcTree\python;$SrcTree"
        $env:PYTHONUTF8 = '1'
        $r = Invoke-Native $VenvPy $exportArgs
    } finally {
        $env:PYTHONPATH = $savedPath
        $env:PYTHONUTF8 = $savedUtf8
    }
    Assert ($r.ExitCode -eq 0) "calendar export exit $($r.ExitCode): $($r.Text)"
    $doc = if (Test-Path -LiteralPath $stage) { Read-Json $stage } else { $null }
    $version = if ($doc) { [string]$doc.source_revisions.exchange_calendars } else { 'unknown' }
    if ($doc) {
        Log ("calendar export: kr {0} days {1}..{2}, us {3} days, standard-grid special sessions [{4}], exchange_calendars {5}" -f
             $doc.kr.Count, $doc.kr[0], $doc.kr[-1], $doc.us.Count, (@($doc.source_revisions.kr_standard_grid_days) -join ', '), $version)
    }
    if ($WhatIfPreference) {
        Log "WHATIF: install $target (generated to $stage for this dry run, removed)"
        # .NET directly: Remove-Item honours -WhatIf and would leave the temp file behind.
        if (Test-Path -LiteralPath $stage) { [System.IO.File]::Delete($stage) }
    } elseif (Test-Path -LiteralPath $target) {
        Assert ((Get-Sha $target) -eq (Get-Sha $stage)) "$target exists with other content - move it aside or pick another -CalendarEnd"
        Log "calendar $target already installed (same bytes)"
    } else {
        [void](Copy-Verified $stage $target)
    }
    return [pscustomobject]@{ Path = $target.Replace('\', '/'); Version = $version }
}

# deploy.toml with the history settings (Step f, before deploy init).
function Get-HistoryOperatorText([string]$Text, $Calendar) {
    $range = "$CalendarStart..$CalendarEnd"
    $Text = Set-TomlLine $Text "^calendar = '[^']*'[^\r\n]*" ("calendar = '{0}'   # stockbot_io.jobs.export_calendar --kr-standard-grid-through {1}, see [calendar]" -f $Calendar.Path, $StandardGridThrough) 1 'calendar'
    $Text = Set-TomlLine $Text '^start = "[^"]*"' ('start = "{0}"' -f $CalendarStart) 1 '[calendar] start'
    $Text = Set-TomlLine $Text '^end = "[^"]*"' ('end = "{0}"' -f $CalendarEnd) 1 '[calendar] end'
    $Text = Set-TomlLine $Text '^kr_revision = "[^"]*"' ('kr_revision = "XKRX:exchange_calendars-{0}:{1}:standard-grid-through-{2}"' -f $Calendar.Version, $range, $StandardGridThrough) 1 'kr_revision'
    $Text = Set-TomlLine $Text '^us_revision = "[^"]*"' ('us_revision = "XNYS-rule:{0}"' -f $range) 1 'us_revision'
    $Text = Set-TomlLine $Text '^daily_history_from = "[^"]*"[^\r\n]*' ('daily_history_from = "{0}"                      # the S04 grade reads every D1 bar within 620 (KR) / 700 (US) calendar days' -f $HistoryFrom) 2 'daily_history_from'
    if ($UniverseFrom) {
        $Text = Set-TomlLine $Text '^universe = \{ source = "LAKE_D1"[^}\r\n]*\}' ('universe = {{ source = "LAKE_D1", from = "{0}" }}' -f $UniverseFrom) 1 'KR LAKE_D1 universe'
    }
    $lakeLine = "analysis_lake = '{0}'   # instrument_reference: the S04 grade's sector membership and market caps" -f $AnalysisLake
    if ([regex]::Matches($Text, "^analysis_lake = ", 'Multiline').Count -gt 0) {
        $Text = Set-TomlLine $Text "^analysis_lake = '[^']*'[^\r\n]*" $lakeLine 1 'analysis_lake'
    } else {
        $pattern = "^(acc_inputs = '[^']*'[^\r\n]*)(\r?\n)"
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [paths] acc_inputs line to put analysis_lake after'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $lakeLine + $hit.Groups[2].Value }
        $Text = [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    }
    $featuresLine = "features_lake = '{0}'   # kr_status (A16 designation gate) and the screener input tags" -f $FeaturesLake
    if ([regex]::Matches($Text, "^features_lake = ", 'Multiline').Count -gt 0) {
        $Text = Set-TomlLine $Text "^features_lake = '[^']*'[^\r\n]*" $featuresLine 1 'features_lake'
    } else {
        $pattern = "^(analysis_lake = '[^']*'[^\r\n]*)(\r?\n)"
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [paths] analysis_lake line to put features_lake after'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $featuresLine + $hit.Groups[2].Value }
        $Text = [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    }
    return $Text
}

# The three warnings deploy init gives while the S04 grade's history is short (deploy.rs generate): reported,
# not fatal - the benchmark one stays until the benchmark backfill (ingest_benchmarks --from) has committed.
function Write-HistoryWarnings([string[]]$Lines) {
    $checks = [ordered]@{
        'history shorter than the grade window' = 'the S04 grade reads every D1 bar'
        'benchmark under 401 sessions' = 'residual momentum \(COUNTER_TREND_LEADER\) needs'
        'no analysis lake' = 'paths\.analysis_lake names no analysis lake'
        'no features lake' = 'paths\.features_lake names no features lake'
    }
    foreach ($name in $checks.Keys) {
        $hits = @($Lines | Where-Object { $_ -match '^WARNING' -and $_ -match $checks[$name] })
        if ($hits.Count) { foreach ($h in $hits) { Log "  S04 history warning ($name): $h" } }
        else { Log "  S04 history warning ($name): absent" }
    }
}

# ---------------------------------------------------------------- steps
function Step-A-Build {
    Wait-FreeMemory
    $git = 'git'
    $head = (Invoke-Native $git @('-C', $Repo, 'rev-parse', 'HEAD')).Text.Trim()
    $target = if ($Commit) { (Invoke-Native $git @('-C', $Repo, 'rev-parse', "$Commit^{commit}")).Text.Trim() } else { $head }
    Assert ($target -match '^[0-9a-f]{40}$') "cannot resolve release commit '$Commit'"
    Assert ($head -eq $target) "$Repo HEAD is $head, release commit is ${target} - check it out first (the build reads this tree)"
    $base = Invoke-Native $git @('-C', $Repo, 'merge-base', '--is-ancestor', $BaselineCommit, $target)
    Assert ($base.ExitCode -eq 0) "release commit $target does not contain $BaselineCommit (the generation change of this redeploy)"
    $dirty = (Invoke-Native $git @('-C', $Repo, 'status', '--porcelain', '--untracked-files=all', '--', 'rust', 'ui/desk', 'scripts/ops')).Text.Trim()
    Assert ($dirty -eq '') "rust/, ui/desk/ or scripts/ops/ differ from $target in ${Repo}:`n$dirty"
    Log "release commit $target"

    $started = Get-Date
    $env:CARGO_BUILD_JOBS = '2'
    $env:CARGO_TARGET_DIR = $TargetDir
    $cargoArgs = @('build', '--release', '--locked', '--manifest-path', (Join-Path $Repo 'rust\Cargo.toml'))
    foreach ($p in $CargoPackages) { $cargoArgs += @('-p', $p) }
    $cargoArgs += '--bins'
    Invoke-Change "cargo $($cargoArgs -join ' ') (CARGO_TARGET_DIR=$TargetDir)" {
        New-Item -ItemType Directory -Force -Path $Work | Out-Null
        # rustup resolves rust\rust-toolchain.toml from the working directory, not --manifest-path.
        Push-Location (Join-Path $Repo 'rust')
        try { $r = Invoke-Native 'cargo' $cargoArgs (Join-Path $Work 'cargo-build.log') } finally { Pop-Location }
        Assert ($r.ExitCode -eq 0) "cargo build exit $($r.ExitCode); see $(Join-Path $Work 'cargo-build.log')"
    }
    # PAPER venue (plan/LIVE.md LIVE-13): an execd that is to open a KIS paper venue is built with the
    # kis-paper-order feature; a default build opens a declared venue DISABLED (PAPER_ORDER_FEATURE_ABSENT)
    # and Shadow runs on. Only stock-execd.exe is rebuilt, after the --bins build and before the hashes
    # below, so $built, the archive (Step e copies $Bin) and the install (Step f copies $ReleaseDir) all
    # carry this execd. No later cargo build may touch $ReleaseDir\stock-execd.exe.
    $paperDeclared = $false
    if (Test-Path -LiteralPath $OperatorToml) {
        $paperDeclared = [regex]::IsMatch((Get-Content -Raw -LiteralPath $OperatorToml), '(?m)^\s*\[\[paper\]\]\s*$')
    }
    if ($paperDeclared) {
        $execdArgs = @('build', '--release', '--locked', '--manifest-path', (Join-Path $Repo 'rust\Cargo.toml'),
                       '-p', 'stock-host', '--bin', 'stock-execd', '--features', 'kis-paper-order')
        Invoke-Change "cargo $($execdArgs -join ' ') (deploy.toml declares [[paper]]; CARGO_TARGET_DIR=$TargetDir)" {
            Push-Location (Join-Path $Repo 'rust')
            try { $r = Invoke-Native 'cargo' $execdArgs (Join-Path $Work 'cargo-build-execd-paper.log') } finally { Pop-Location }
            Assert ($r.ExitCode -eq 0) "cargo build (stock-execd, kis-paper-order) exit $($r.ExitCode); see $(Join-Path $Work 'cargo-build-execd-paper.log')"
        }
    } else {
        Log 'deploy.toml declares no [[paper]]: stock-execd keeps the default build'
    }
    $built = [ordered]@{}
    foreach ($e in $Exes) {
        $path = Join-Path $ReleaseDir "$e.exe"
        $sha = Get-Sha $path
        Assert ($null -ne $sha) "build output missing: $path"
        if ($sha) { $built[$e] = $sha; Log ("  {0,-18} {1}  {2:yyyy-MM-dd HH:mm}" -f $e, $sha, (Get-Item $path).LastWriteTime) }
    }
    if (-not $WhatIfPreference) {
        $help = Invoke-Native (Join-Path $ReleaseDir 'stock-analysis.exe') @('--help')
        Assert ($help.Text -match '\bedge\b') "stock-analysis --help names no 'edge' subcommand"
        $help = Invoke-Native (Join-Path $ReleaseDir 'stock-migrate.exe') @('--help')
        Assert ($help.Text -match 'listing-dates') "stock-migrate --help names no 'listing-dates' subcommand"
    }
    Log ("cargo build {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)

    $deskStage = Join-Path $Work 'desk-dist'
    if (-not $SkipDeskBuild) {
        $started = Get-Date
        Invoke-Change "vite build ui/desk -> $deskStage" {
            $r = Invoke-Native 'pnpm.cmd' @('--dir', (Join-Path $Repo 'ui\desk'), 'exec', 'vite', 'build',
                                            '--outDir', $deskStage, '--emptyOutDir') (Join-Path $Work 'desk-build.log')
            Assert ($r.ExitCode -eq 0) "desk build exit $($r.ExitCode); see $(Join-Path $Work 'desk-build.log')"
            Assert (Test-Path (Join-Path $deskStage 'index.html')) "desk build wrote no index.html"
        }
        Log ("desk build {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    }

    # The ReleaseBundle is taken from a clean checkout of the release commit (release_bundle refuses a
    # dirty tree; the working repository carries untracked files) - the same tree as on 09-28/09-29.
    Invoke-Change "git -C $SrcTree checkout --detach $target" {
        $r = Invoke-Native $git @('-C', $SrcTree, 'checkout', '-q', '--detach', $target)
        Assert ($r.ExitCode -eq 0) "checkout of $SrcTree failed: $($r.Text)"
    }
    if (-not $WhatIfPreference) {
        Assert ((Invoke-Native $git @('-C', $SrcTree, 'rev-parse', 'HEAD')).Text.Trim() -eq $target) "$SrcTree is not at $target"
        Assert ((Invoke-Native $git @('-C', $SrcTree, 'status', '--porcelain')).Text.Trim() -eq '') "$SrcTree is dirty"
    }
    Set-DeployState 'commit' $target
    Set-DeployState 'built' ([pscustomobject]$built)
    Set-DeployState 'desk_stage' $(if ($SkipDeskBuild) { $null } else { $deskStage })
}

function Step-B-WatchdogOff {
    $task = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($null -ne $task) "task $($TaskWatchdog.Path)$($TaskWatchdog.Name) not found"
    Assert (Wait-TaskIdle $TaskWatchdog.Path $TaskWatchdog.Name 300) "the watchdog is still running after 5 minutes"
    Invoke-Change "disable $($TaskWatchdog.Name)" {
        Disable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null
    }
    if (-not $WhatIfPreference) {
        Assert ((Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name).State -eq 'Disabled') 'watchdog task is not Disabled'
    }
    Log 'watchdog disabled'
}

function Step-C-NoProcesses {
    $desk = @(Get-DeskServeProcesses)
    if ($desk.Count -gt 0 -and $StopDesk) {
        foreach ($p in $desk) {
            Invoke-Change "stop desk serve pid $($p.ProcessId)" { Stop-Process -Id $p.ProcessId -Force }
        }
        if (-not $WhatIfPreference) { Start-Sleep -Seconds 3 }
    }
    $left = @(Get-StackProcesses)
    $jobs = @(Get-CimInstance Win32_Process -Filter "Name='python.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine -match 'desk_sections|session_brief' })
    $list = (@($left | ForEach-Object { "$($_.Name)#$($_.Pid) $($_.CommandLine)" }) + @($jobs | ForEach-Object { "python#$($_.ProcessId) $($_.CommandLine)" })) -join "`n  "
    Assert ($left.Count -eq 0 -and $jobs.Count -eq 0) "processes present - stop them first (lead decision; -StopDesk stops only the desk serve):`n  $list"
    $rows = Get-HealthRows
    $line = ($rows -split "`n" | Where-Object { $_ -match '^stockctl\.json' } | Select-Object -First 1)
    Log "health: $line"
    Assert (-not ($line -match '^stockctl\.json\s+(SERVING|STARTING|RUNNING|OK)\b')) 'stockctl.json says the supervisor is up'
    Log 'no runner/desk process'
}

function Step-D-Backup {
    Assert (Test-Path $VenvPy) "missing $VenvPy"
    $manifest = Join-Path $BackupDir 'backup_manifest.json'
    if (Test-Path -LiteralPath $manifest) {
        Log "backup exists: $manifest - verifying it still describes the live files"
        $doc = Read-Json $manifest
        foreach ($db in $doc.databases) {
            $live = Get-Sha (Join-Path $State $db.name)
            Assert ($live -eq $db.sha256) "$($db.name) changed since the backup in $BackupDir (move that backup aside and run d again)"
        }
        $v = Invoke-Native $VenvPy @($StateDbPy, 'verify', '--manifest', $manifest)
        Assert ($v.ExitCode -eq 0) "backup verify failed: $($v.Text)"
        Set-DeployState 'backup_manifest' $manifest
        return
    }
    $release = Get-ReleaseGenerations
    $now = Get-Generations
    foreach ($name in $StateDbs.Keys) {
        $found = $now[$name]
        Assert ($null -ne $found) "$name is missing in $State"
        # Older or equal: the release migrates it forward (or opens it as it is). Newer: the release cannot
        # open it, and a backup taken now would not be a pre-migration one.
        Assert ([int]$found -ge 1 -and [int]$found -le $release[$name]) ("{0} is at generation {1}; the release opens generation {2} - at most that is backed up" -f $name, $found, $release[$name])
        Log ("  {0}: generation {1} -> release {2}" -f $name, $found, $release[$name])
    }
    $need = 0
    foreach ($name in $StateDbs.Keys) { $need += (Get-Item (Join-Path $State $name)).Length }
    $free = (Get-PSDrive -Name ($StockRoot.Substring(0, 1))).Free
    Assert ($free -gt (2 * $need + 5GB)) ("free {0:n1} GB < 2 x {1:n1} GB + 5 GB" -f ($free / 1GB), ($need / 1GB))
    $started = Get-Date
    $dbArgs = @($StateDbPy, 'backup', '--state-dir', $State, '--out-dir', $BackupDir, '--quick-check', '--copy-extra')
    # The generation each file has now: state_db.py refuses the copy if it moved before the copy began.
    foreach ($name in $StateDbs.Keys) { $dbArgs += @('--db', "$name=$($now[$name])") }
    $dbArgs += @('--db', 'human.sqlite', '--db', 'live_view.v1.sqlite')
    Invoke-Change "SQLite backup $State -> $BackupDir" {
        $r = Invoke-Native $VenvPy $dbArgs (Join-Path $Work 'backup.json')
        Assert ($r.ExitCode -eq 0) "backup failed (exit $($r.ExitCode)): $($r.Text)"
        $doc = $r.Text | ConvertFrom-Json
        foreach ($db in $doc.databases) {
            Log ("  {0,-20} gen {1,2}  {2,14:n0} B  sha256 {3}  backup {4} s  quick_check {5} ({6} s)" -f $db.name, $db.user_version, $db.size, $db.sha256, $db.backup_seconds, $db.quick_check, $db.quick_check_seconds)
        }
    }
    Log ("backup {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    Set-DeployState 'backup_manifest' $manifest
}

function Step-E-Archive {
    $manifestPath = Join-Path $ArchiveDir 'archive_manifest.json'
    if (Test-Path -LiteralPath $manifestPath) {
        Log "archive exists: $manifestPath - checking it against the installed files"
        $doc = Read-Json $manifestPath
        foreach ($item in $doc.files) {
            if ($item.source -like '*\ui\desk\dist*') { continue }
            Assert ((Get-Sha $item.source) -eq $item.sha256 -or (Get-Sha $item.archived) -eq $item.sha256) "archive entry $($item.archived) does not match"
        }
        Set-DeployState 'archive_manifest' $manifestPath
        return
    }
    $pairs = @()
    foreach ($e in $Exes) { $pairs += ,@((Join-Path $Bin "$e.exe"), (Join-Path $ArchiveDir "$e.exe")) }
    $pairs += ,@((Join-Path $Bin 'stock-analysis.exe.new'), (Join-Path $ArchiveDir 'stock-analysis.exe.new'))
    $pairs += ,@($DeskExe, (Join-Path $ArchiveDir 'desk\stock-surface.exe'))
    $pairs += ,@((Join-Path $Bin 'stack-watchdog.ps1'), (Join-Path $ArchiveDir 'stack-watchdog.ps1'))
    foreach ($f in $DeployFiles) { $pairs += ,@((Join-Path $DeployDir $f), (Join-Path $ArchiveDir "deploy\$f")) }
    $pairs += ,@($OperatorToml, (Join-Path $ArchiveDir 'etc\deploy.toml'))
    $files = @()
    foreach ($pair in $pairs) {
        if (-not (Test-Path -LiteralPath $pair[0])) { Log "  (absent, not archived) $($pair[0])"; continue }
        $sha = Copy-Verified $pair[0] $pair[1]
        $files += [pscustomobject]@{ source = $pair[0]; archived = $pair[1]; sha256 = $sha; size = (Get-Item -LiteralPath $pair[0]).Length }
    }
    if (Test-Path -LiteralPath $DeskDist) {
        Invoke-Change "archive desk dist $DeskDist" { Invoke-Robocopy $DeskDist (Join-Path $ArchiveDir 'desk-dist') }
        $files += [pscustomobject]@{ source = $DeskDist; archived = (Join-Path $ArchiveDir 'desk-dist'); sha256 = (Get-TextSha (Get-TreeManifest $DeskDist)); size = 0 }
    }
    $sr = Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name
    if ($sr) {
        Invoke-Change "export task $($TaskSurfaceRefresh.Name)" {
            Write-Utf8 (Join-Path $ArchiveDir 'task-surface_refresh.xml') (Export-ScheduledTask -TaskPath $TaskSurfaceRefresh.Path -TaskName $TaskSurfaceRefresh.Name)
            Write-Utf8 (Join-Path $ArchiveDir 'task-surface_refresh.state') ([string]$sr.State)
        }
    }
    Invoke-Change "write $manifestPath" {
        Write-Utf8 $manifestPath ([pscustomobject]@{ schema = 'stockbot.deploy_archive.v1'; stamp = $Stamp; files = $files } | ConvertTo-Json -Depth 5)
    }
    Log "archived $($files.Count) entries into $ArchiveDir"
    Set-DeployState 'archive_manifest' $manifestPath
}

function Step-F-Install {
    $st = Get-DeployState
    Assert ($null -ne $st.commit -and $null -ne $st.built) 'step a has not recorded a build (deploy-state.json)'
    Assert ($null -ne $st.backup_manifest -and (Test-Path -LiteralPath ([string]$st.backup_manifest))) 'step d has not recorded a backup - nothing is installed before the backup'
    Assert ($null -ne $st.archive_manifest -and (Test-Path -LiteralPath ([string]$st.archive_manifest))) 'step e has not recorded an archive'
    Assert (@(Get-StackProcesses).Count -eq 0) 'a runner/desk process is up (step c)'
    $wdTask = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($wdTask -and $wdTask.State -eq 'Disabled') 'the watchdog is not disabled (step b)'
    $commitFull = if ($st.commit) { [string]$st.commit } else { (Invoke-Native 'git' @('-C', $Repo, 'rev-parse', 'HEAD')).Text.Trim() }

    # 1. binaries (+ the desk's own copy; the staged stock-analysis.exe.new is replaced by this build)
    foreach ($e in $Exes) {
        $src = Join-Path $ReleaseDir "$e.exe"
        Assert ((Get-Sha $src) -eq $st.built.$e) "$src changed since step a"
        [void](Copy-Verified $src (Join-Path $Bin "$e.exe"))
    }
    [void](Copy-Verified (Join-Path $ReleaseDir 'stock-surface.exe') $DeskExe)
    if (Test-Path -LiteralPath (Join-Path $Bin 'stock-analysis.exe.new')) {
        Invoke-Change 'remove the staged stock-analysis.exe.new (archived in e; this build carries edge)' {
            Remove-Item -LiteralPath (Join-Path $Bin 'stock-analysis.exe.new') -Force
        }
    }
    # 2. watchdog script (the task is disabled, step b)
    $installedWd = Get-Sha (Join-Path $Bin 'stack-watchdog.ps1')
    $newWd = Get-Sha $NewWatchdog
    Assert ($installedWd -eq $OldWatchdogSha -or $installedWd -eq $newWd) "C:\stock\bin\stack-watchdog.ps1 is neither the 09-29 version nor this one (sha $installedWd) - merge by hand"
    [void](Copy-Verified $NewWatchdog (Join-Path $Bin 'stack-watchdog.ps1'))
    # 3. desk dist
    $assetManifest = Join-Path $Etc "desk-asset-manifest-$Stamp.txt"
    if ($st.desk_stage) {
        Invoke-Change "install desk dist $($st.desk_stage) -> $DeskDist" { Invoke-Robocopy ([string]$st.desk_stage) $DeskDist }
        if (-not $WhatIfPreference) {
            Assert ((Get-TreeManifest ([string]$st.desk_stage)) -eq (Get-TreeManifest $DeskDist)) 'installed desk dist differs from the staged build'
        }
    }
    Invoke-Change "write $assetManifest" {
        $text = Get-TreeManifest $DeskDist
        if (Test-Path -LiteralPath $assetManifest) {
            Assert ([System.IO.File]::ReadAllText($assetManifest) -eq $text) "$assetManifest exists with other content"
        } else { Write-Utf8 $assetManifest $text }
    }
    # 4. ReleaseBundle (stockcore wheel = the one venv-desk has installed)
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($Wheel)
    try {
        $entry = $zip.Entries | Where-Object { $_.FullName -eq 'stockcore/stockcore.pyd' } | Select-Object -First 1
        $s = $entry.Open(); try { $wheelPyd = (([System.Security.Cryptography.SHA256]::Create().ComputeHash($s)) | ForEach-Object { $_.ToString('x2') }) -join '' } finally { $s.Dispose() }
    } finally { $zip.Dispose() }
    $venvPyd = Get-Sha (Join-Path $StockRoot 'venv-desk\Lib\site-packages\stockcore\stockcore.pyd')
    Assert ($wheelPyd -eq $venvPyd) "venv-desk stockcore.pyd ($venvPyd) is not the wheel's ($wheelPyd)"
    $pyVersion = ((Invoke-Native $VenvPy @('--version')).Text.Trim() -replace '^Python\s+', '')
    Assert ($pyVersion -match '^3\.12\.\d+$') "venv-desk python version '$pyVersion'"
    $short = $commitFull.Substring(0, 8)
    $bundle = $null
    foreach ($suffix in @('', '-b', '-c', '-d')) {
        $candidate = Join-Path $DeployDir "release-bundle-$short$suffix.json"
        if (-not (Test-Path -LiteralPath $candidate)) { $bundle = $candidate; break }
        $doc = Read-Json $candidate
        if ($doc.rust.stock_runtime_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-runtime.exe')) -and
            $doc.rust.stock_execd_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-execd.exe')) -and
            $doc.rust.stock_surface_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe')) -and
            $doc.ui.asset_manifest_sha256 -eq (Get-Sha $assetManifest)) {
            Log "reusing $candidate (same artifacts)"; $bundle = $candidate; break
        }
    }
    Assert ($null -ne $bundle) "no free release-bundle-$short*.json name"
    $bundleFwd = $bundle.Replace('\', '/')
    if (-not (Test-Path -LiteralPath $bundle)) {
        Invoke-Change "release_bundle -> $bundle" {
            $r = Invoke-Native (Join-Path $Bin 'release_bundle.exe') @('--repo', $SrcTree.Replace('\', '/'), '--target', 'x86_64-pc-windows-msvc',
                '--out', $bundleFwd, '--artifact-dir', $Bin.Replace('\', '/'), '--python-version', $pyVersion,
                '--stockcore-wheel', $Wheel.Replace('\', '/'), '--asset-manifest', $assetManifest.Replace('\', '/'))
            Log "release_bundle: $($r.Text)"
            Assert ($r.ExitCode -eq 0) "release_bundle exit $($r.ExitCode)"
        }
    }
    if (-not $WhatIfPreference) {
        $doc = Read-Json $bundle
        Assert ($doc.source.git_commit -eq $commitFull -and -not $doc.source.dirty) "bundle source $($doc.source.git_commit) dirty=$($doc.source.dirty)"
        Assert ($doc.rust.stock_runtime_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-runtime.exe'))) 'bundle stock-runtime digest differs from the installed binary'
        Assert ($doc.rust.stock_execd_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-execd.exe'))) 'bundle stock-execd digest differs from the installed binary'
        Assert ($doc.rust.stock_surface_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe'))) 'bundle stock-surface digest differs from the installed binary'
        Assert ($doc.python.stockcore_wheel_sha256 -eq (Get-Sha $Wheel)) 'bundle wheel digest differs'
        Log "bundle $($doc.release_bundle_id) commit $($doc.source.git_commit)"
    }
    # 5. operator file: release_bundle + [supervisor] start_timeout_ms, then deploy init (as 09-28/09-29)
    $before = [System.IO.File]::ReadAllText($OperatorToml, [System.Text.Encoding]::UTF8)
    $rbPattern = "(?m)^release_bundle = '[^']*'"
    $toPattern = '(?m)^start_timeout_ms = [0-9_]+'
    Assert ([regex]::Matches($before, $rbPattern).Count -eq 1) "deploy.toml: expected one release_bundle line"
    Assert ([regex]::Matches($before, $toPattern).Count -eq 1) "deploy.toml: expected one start_timeout_ms line"
    $after = [regex]::Replace($before, $rbPattern, "release_bundle = '$bundleFwd'")
    $after = [regex]::Replace($after, $toPattern, ('start_timeout_ms = {0}' -f $StartTimeoutMs))
    $edits = "release_bundle, start_timeout_ms=$StartTimeoutMs"
    # [supervisor] log_dir (stockctl.toml [log]): the stack's stderr into C:\stock\logs\stack.log, rotated at
    # 64 MiB / each local day, 14 kept - stack.err.log keeps only runner-start.cmd's markers and the final error.
    # Added once; a deploy.toml that already names log_dir is left as it is.
    if (-not [regex]::IsMatch($after, '(?m)^log_dir = ')) {
        $nl = if ($after -match "`r`n") { "`r`n" } else { "`n" }
        $logLines = "log_dir = '$StackLogDir'{0}log_max_bytes = {1}{0}log_keep = {2}" -f $nl, $StackLogMaxBytes, $StackLogKeep
        $after = ([regex]'(?m)^(start_timeout_ms = [0-9_]+[^\r\n]*)').Replace($after, ('$1' + $nl + $logLines), 1)
        $edits += ", log_dir=$StackLogDir"
    }
    if (-not $SkipHistory) {
        # 5a. the S04 grade's D1 history (2-F): calendar file, [calendar], daily_history_from, KR universe window,
        #     analysis_lake. The archive (step e) holds the previous deploy.toml; -Rollback restores it.
        $calendar = Export-HistoryCalendar
        $after = Get-HistoryOperatorText $after $calendar
        $edits += ", daily_history_from=$HistoryFrom, calendar=$($calendar.Path), universe from=$UniverseFrom, analysis_lake=$AnalysisLake, features_lake=$FeaturesLake"
    }
    if ($after -ne $before) {
        $changed = @(Compare-Object @($before -split "`r?`n") @($after -split "`r?`n") | ForEach-Object { '{0} {1}' -f $_.SideIndicator, $_.InputObject })
        foreach ($c in $changed) { Log "  deploy.toml $c" }
        Invoke-Change "edit $OperatorToml ($edits)" { Write-Utf8 $OperatorToml $after }
    }
    $started = Get-Date
    Invoke-Change "stockctl deploy init $OperatorToml" {
        $r = Invoke-Native $Ctl @('deploy', 'init', $OperatorToml.Replace('\', '/')) (Join-Path $Work 'deploy-init.txt')
        foreach ($l in $r.Lines) { if ($l -match 'WARNING|refus|rehearsal|instruments|shadow config sha256|D1 bars') { Log "  $l" } }
        Assert ($r.ExitCode -eq 0) "deploy init exit $($r.ExitCode); output in $(Join-Path $Work 'deploy-init.txt')"
        Assert ($r.Text -match 'rehearsal: Runner::boot passed') 'deploy init did not pass its rehearsal'
        if (-not $SkipHistory) { Write-HistoryWarnings $r.Lines }
    }
    Log ("deploy init {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    if (-not $WhatIfPreference) {
        $hd = Read-Json (Join-Path $DeployDir 'host_deployment.json')
        Assert (([string]$hd.release_bundle).Replace('\', '/') -eq $bundleFwd) "host_deployment.json names $($hd.release_bundle)"
        $toml = [System.IO.File]::ReadAllText($CtlCfg)
        Assert ($toml -match ("(?m)^start_timeout_ms = {0}\s*$" -f $StartTimeoutMs)) "stockctl.toml start_timeout_ms is not $StartTimeoutMs"
        Assert ($toml -match '(?m)^\[log\]\s*$') 'stockctl.toml has no [log] table (deploy.toml [supervisor] log_dir)'
        $shadowSha = Get-Sha (Join-Path $DeployDir 'shadow_config.json')
        Assert ($toml -match $shadowSha) 'stockctl.toml does not pin the shadow_config.json on disk'
        Assert ((Get-Sha $DeskExe) -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe'))) 'desk copy is not the installed stock-surface build'
        $rows = Get-HealthRows
        Assert ($rows -match 'stockctl\.json') "the new stockctl cannot read its config: $rows"
        Log "shadow_config sha256 $shadowSha"
    }
    Set-DeployState 'bundle' $bundleFwd
}

function Step-G-Warm {
    $started = Get-Date
    $dbArgs = @($StateDbPy, 'warm')
    foreach ($name in $StateDbs.Keys) { $dbArgs += @('--db', (Join-Path $State $name)) }
    $r = Invoke-Native $VenvPy $dbArgs
    Assert ($r.ExitCode -eq 0) "warm failed: $($r.Text)"
    foreach ($w in ($r.Text | ConvertFrom-Json).warmed) { Log ("  warmed {0} {1:n0} MB in {2} s" -f $w.path, ($w.bytes / 1MB), $w.seconds) }
    Log ("warm {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
}

function Step-H-Start {
    Assert (@(Get-StackProcesses).Count -eq 0) 'a runner/desk process is already up'
    $hd = Read-Json (Join-Path $DeployDir 'host_deployment.json')
    $st = Get-DeployState
    if ($st.bundle) { Assert (([string]$hd.release_bundle).Replace('\', '/') -eq [string]$st.bundle) 'host_deployment.json does not name the bundle step f wrote' }
    $gen = Get-Generations
    Log ("generations before start: runtime {0}, execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    $offset = if (Test-Path -LiteralPath $StackErrLog) { (Get-Item -LiteralPath $StackErrLog).Length } else { 0 }
    $t0ns = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $started = Get-Date
    Invoke-Change "schtasks /run /tn `"$TaskRunner`"" {
        $r = Invoke-Native $Schtasks @('/run', '/tn', $TaskRunner)
        Assert ($r.ExitCode -eq 0) "schtasks /run failed: $($r.Text)"
    }
    if ($WhatIfPreference) { return }
    $deadline = $started.AddMilliseconds($StartTimeoutMs + 180000)
    $serving = $false
    $lastNote = ''
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 10
        $h = Get-Health
        if (-not $h) { continue }
        $sup = $h.documents.stockctl
        $fresh = $sup -and ([int64]$sup.started_at_ns -ge ($t0ns - 5000000000))
        if (-not $fresh) {
            if (((Get-Date) - $started).TotalSeconds -gt 180 -and @(Get-StackProcesses).Count -eq 0) { Fail 'no stockctl process 3 minutes after schtasks /run (see C:\stock\logs\stack.err.log)' }
            continue
        }
        $rt = $h.documents.'stock-runtime'.snapshot
        $ex = $h.documents.'stock-execd'.snapshot
        $note = "phase=$($sup.phase) runtime=$($rt.lifecycle_state)/$($rt.host_safety_verified)/$($rt.fault) execd=$($ex.lifecycle_state)/$($ex.host_safety_verified)/$($ex.fault) ok=$($h.ok)"
        if ($note -ne $lastNote) { Log ("  +{0:n0} s {1}" -f ((Get-Date) - $started).TotalSeconds, $note); $lastNote = $note }
        if ($sup.phase -in @('FAILED', 'STOPPED', 'STOPPING')) { Fail "stockctl phase $($sup.phase): $($sup.fault)" }
        if (Test-CoreServing $h) { $serving = $true; break }
    }
    Assert $serving ("not SERVING within {0} s; last: {1}" -f (($StartTimeoutMs + 180000) / 1000), $lastNote)
    Log ("SERVING after {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    # Whole-stack green (`ok`) also needs the collector IDLE/STREAMING and the account reader SYNCED;
    # those depend on KIS/Toss answering, so they are waited for (3 min) and reported, not fatal.
    for ($i = 0; $i -lt 18; $i++) {
        $h = Get-Health
        if ($h -and $h.ok -eq $true) { break }
        Start-Sleep -Seconds 10
    }
    if (-not ($h -and $h.ok -eq $true)) { Log "WARNING: core SERVING but stockctl health ok=false (collector / account reader):`n$(Get-HealthRows)" }
    $segment = Read-LogFrom $StackErrLog $offset
    $stages = @($segment -split "`n" | Where-Object { $_ -match '"event":"(HOST_OPEN_STAGE|SHADOW_BOOT_STAGE|SHADOW_RUNNER_BOOTED|SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED|HOST_INTEGRITY_CHECK)"' })
    foreach ($l in $stages) { Log "  $($l.Trim())" }
    foreach ($svc in @('STOCK_RUNTIME', 'STOCK_EXECD')) {
        Assert (@($stages | Where-Object { $_ -match "`"service`":`"$svc`"" -and $_ -match '"stage":"host_migrate"' }).Count -ge 1) "no HOST_OPEN_STAGE host_migrate line for $svc"
    }
    Assert (@($stages | Where-Object { $_ -match 'SHADOW_RUNNER_BOOTED' }).Count -ge 1) 'no SHADOW_RUNNER_BOOTED line'
    Assert (@($stages | Where-Object { $_ -match 'SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED' }).Count -eq 0) 'a boot refusal was logged'
    $gen = Get-Generations
    Log ("generations after start: runtime {0}, execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    $release = Get-ReleaseGenerations
    foreach ($name in $StateDbs.Keys) { Assert ($gen[$name] -eq $release[$name]) "$name is at generation $($gen[$name]), expected the release's $($release[$name])" }
    Log (Get-HealthRows)
}

function Step-I-DeskData {
    $h = Get-Health
    Assert (Test-CoreServing $h) 'the runner is not serving (step h)'
    $snapshot = Join-Path $Repo 'data\observe\surface_snapshot.json'
    Assert (Test-Path -LiteralPath $snapshot) "missing $snapshot (the seed's input)"
    $dataJob = Join-Path $Bin 'data-job.cmd'
    $started = Get-Date
    Invoke-Change 'data-job.cmd desk_sections_seed' {
        $r = Invoke-Native $CmdExe @('/c', $dataJob, 'desk_sections_seed') (Join-Path $Work 'desk_sections_seed.txt')
        Log "  seed exit=$($r.ExitCode): $(($r.Lines | Select-Object -Last 3) -join ' | ')"
        Assert ($r.ExitCode -eq 0) 'desk_sections_seed failed'
    }
    Log ("seed {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    $started = Get-Date
    Invoke-Change 'data-job.cmd desk_sections (first run)' {
        $r = Invoke-Native $CmdExe @('/c', $dataJob, 'desk_sections', '--runtime-state', 'C:\stock\state', '--shadow-config', 'C:\stock\deploy\shadow_config.json') (Join-Path $Work 'desk_sections_first.txt')
        Log "  desk_sections exit=$($r.ExitCode): $(($r.Lines | Select-Object -Last 3) -join ' | ')"
        Assert ($r.ExitCode -eq 0) 'desk_sections first run failed'
    }
    Log ("desk_sections first run {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    $existing = Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name
    if ($existing) {
        Assert ($existing.Actions[0].Arguments -eq $DeskSectionsArgs) "task $($TaskDeskSections.Name) exists with other arguments: $($existing.Actions[0].Arguments)"
        Log "task $($TaskDeskSections.Name) already registered"
    } else {
        Invoke-Change "register task $($TaskDeskSections.Path)$($TaskDeskSections.Name)" {
            $action = New-ScheduledTaskAction -Execute $Launcher -Argument $DeskSectionsArgs
            $trigger = New-ScheduledTaskTrigger -Daily -At ([datetime]'2026-10-05T00:00:00')
            $repeat = New-ScheduledTaskTrigger -Once -At ([datetime]'2026-10-05T00:00:00') -RepetitionInterval (New-TimeSpan -Minutes 2) -RepetitionDuration (New-TimeSpan -Hours 23 -Minutes 59)
            $trigger.Repetition = $repeat.Repetition
            $settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Minutes 10) -StartWhenAvailable
            $user = (New-Object System.Security.Principal.SecurityIdentifier($RuntimeSid)).Translate([System.Security.Principal.NTAccount]).Value
            $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
            Register-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name -Action $action -Trigger $trigger `
                -Settings $settings -Principal $principal -Description 'Desk data job desk_sections (no trading authority), 2026-10-05 redeploy' | Out-Null
        }
    }
    if (-not $WhatIfPreference) {
        $t = Get-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name
        Log "  task action: $($t.Actions[0].Execute) $($t.Actions[0].Arguments)"
        Assert ($t.Actions[0].Execute -eq $Launcher) "task executes $($t.Actions[0].Execute)"
        Assert ($t.Actions[0].Arguments -eq $DeskSectionsArgs) "task arguments differ: $($t.Actions[0].Arguments)"
        Assert ($t.Triggers[0].Repetition.Interval -eq 'PT2M') "task repetition $($t.Triggers[0].Repetition.Interval)"
        Assert ($t.Settings.ExecutionTimeLimit -eq 'PT10M') "task limit $($t.Settings.ExecutionTimeLimit)"
        Assert ([string]$t.Settings.MultipleInstances -eq 'IgnoreNew') "task multiple instances $($t.Settings.MultipleInstances)"
        Assert ($t.State -eq 'Ready') "task state $($t.State)"
    }
    $sr = Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name
    if ($sr) {
        Assert (Test-Path -LiteralPath (Join-Path $ArchiveDir 'task-surface_refresh.xml')) 'surface_refresh task XML is not archived (step e)'
        Invoke-Change "delete task $($TaskSurfaceRefresh.Name)" {
            Unregister-ScheduledTask -TaskPath $TaskSurfaceRefresh.Path -TaskName $TaskSurfaceRefresh.Name -Confirm:$false
        }
        if (-not $WhatIfPreference) { Assert ($null -eq (Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name)) 'surface_refresh task still exists' }
    }
    Log 'desk data: seeded, desk_sections scheduled, surface_refresh removed'
}

function Start-Desk {
    Invoke-Change 'start desk-serve.cmd (headless)' {
        Start-Process -FilePath $Conhost -ArgumentList '--headless', 'cmd.exe', '/c', 'C:\stock\bin\desk-serve.cmd' -WindowStyle Hidden
    }
    if ($WhatIfPreference) { return }
    $started = Get-Date
    while (((Get-Date) - $started).TotalSeconds -lt 300) {
        Start-Sleep -Seconds 5
        try {
            $r = Invoke-WebRequest $DeskHealthUrl -UseBasicParsing -TimeoutSec 10
            if ($r.StatusCode -eq 200) {
                $body = [string]$r.Content
                Log ("desk 9120 up after {0:n0} s: {1}" -f ((Get-Date) - $started).TotalSeconds, $body.Substring(0, [Math]::Min(300, $body.Length)))
                return
            }
        } catch { }
    }
    Fail 'desk 127.0.0.1:9120/api/v1/health did not answer 200 within 300 s'
}

function Step-J-Desk {
    Assert (@(Get-DeskServeProcesses).Count -eq 0) 'a desk serve process is already running'
    Assert ((Get-Sha $DeskExe) -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe'))) 'desk copy differs from bin\stock-surface.exe'
    Start-Desk
    if (-not $WhatIfPreference) {
        $p = @(Get-DeskServeProcesses)
        Assert ($p.Count -ge 1 -and $p[0].ExecutablePath -eq $DeskExe) "desk serve runs $($p[0].ExecutablePath)"
    }
}

function Step-K-WatchdogOn {
    Assert ((Get-Sha (Join-Path $Bin 'stack-watchdog.ps1')) -eq (Get-Sha $NewWatchdog)) 'installed watchdog is not this release'
    $h = Get-Health
    Assert (Test-CoreServing $h) 'the runner is not serving - enable the watchdog only over a serving stack'
    $before = if (Test-Path (Join-Path $Logs 'watchdog.log')) { (Get-Item (Join-Path $Logs 'watchdog.log')).Length } else { 0 }
    Invoke-Change "enable $($TaskWatchdog.Name) and run it once" {
        Enable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null
        Start-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name
    }
    if ($WhatIfPreference) { return }
    Start-Sleep -Seconds 5
    [void](Wait-TaskIdle $TaskWatchdog.Path $TaskWatchdog.Name 180)
    $t = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($t.State -eq 'Ready') "watchdog task state $($t.State)"
    $info = Get-ScheduledTaskInfo -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name
    $new = if (Test-Path (Join-Path $Logs 'watchdog.log')) { Read-LogFrom (Join-Path $Logs 'watchdog.log') $before } else { '' }
    Log "watchdog run result $($info.LastTaskResult); new log lines: $($new.Trim())"
    Assert (-not ($new -match 'restart runner|restart desk')) 'the watchdog restarted something right after the deploy'
}

function Step-L-Summary {
    $st = Get-DeployState
    Log '==== summary'
    Log "commit   $($st.commit)"
    Log "bundle   $($st.bundle)"
    Log "backup   $($st.backup_manifest)"
    Log "archive  $($st.archive_manifest)"
    foreach ($e in $Exes) { Log ("  {0,-18} {1}" -f $e, (Get-Sha (Join-Path $Bin "$e.exe"))) }
    Log ("  {0,-18} {1}" -f 'desk copy', (Get-Sha $DeskExe))
    $gen = Get-Generations
    Log ("generations runtime {0} execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    Log (Get-HealthRows)
    foreach ($t in @($TaskWatchdog, $TaskDeskSections, $TaskSurfaceRefresh)) {
        $task = Get-TaskOrNull $t.Path $t.Name
        Log ("task {0}: {1}" -f $t.Name, $(if ($task) { $task.State } else { 'absent' }))
    }
    $desk = @(Get-DeskServeProcesses)
    Log ("desk serve: {0}" -f $(if ($desk.Count) { "pid $($desk[0].ProcessId)" } else { 'not running' }))
}

# ---------------------------------------------------------------- rollback
function Invoke-Rollback {
    Log '==== ROLLBACK'
    $archiveManifest = Join-Path $ArchiveDir 'archive_manifest.json'
    $backupManifest = Join-Path $BackupDir 'backup_manifest.json'
    Assert (Test-Path -LiteralPath $archiveManifest) "no archive manifest $archiveManifest"
    Assert (Test-Path -LiteralPath $backupManifest) "no backup manifest $backupManifest"
    # 1. nothing restarts or reads behind us
    if (Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name) {
        Invoke-Change 'disable watchdog' { Disable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null }
    }
    if (Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name) {
        Invoke-Change 'disable desk_sections task' {
            Disable-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name | Out-Null
        }
        if (-not $WhatIfPreference) { Assert (Wait-TaskIdle $TaskDeskSections.Path $TaskDeskSections.Name 600) 'desk_sections still running after 10 minutes' }
    }
    foreach ($p in @(Get-DeskServeProcesses)) {
        Invoke-Change "stop desk serve pid $($p.ProcessId)" { Stop-Process -Id $p.ProcessId -Force }
    }
    # 2. the runner, through its audited stop
    $stopped = Stop-Stack 300
    Assert $stopped 'the stack did not stop within 5 minutes - stop it by hand (lead decision), then run -Rollback again'
    Assert (@(Get-StackProcesses).Count -eq 0 -or $WhatIfPreference) 'stack processes remain'
    # 3. databases: the post-deploy files (with their -wal/-shm) are moved aside as evidence, the
    #    pre-deploy backup is copied back byte for byte
    $keep = Join-Path $BackupDir ('post-deploy-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    Invoke-Change "restore databases from $BackupDir (current files kept in $keep)" {
        $r = Invoke-Native $VenvPy @($StateDbPy, 'restore', '--manifest', $backupManifest, '--state-dir', $State, '--keep-current', $keep)
        Log "restore: $($r.Text)"
        Assert ($r.ExitCode -eq 0) 'database restore failed'
    }
    if (-not $WhatIfPreference) {
        # Exactly the generation the backup saved (backup_manifest.json), whatever it was.
        $gen = Get-Generations
        $saved = @{}
        foreach ($db in (Read-Json $backupManifest).databases) { $saved[[string]$db.name] = [int]$db.user_version }
        foreach ($name in $StateDbs.Keys) {
            Assert ($saved.ContainsKey($name)) "$name is not in $backupManifest"
            Assert ($gen[$name] -eq $saved[$name]) "$name restored at generation $($gen[$name]), the backup saved $($saved[$name])"
        }
    }
    # 4. binaries, deploy files, operator file, watchdog, desk dist
    $doc = Read-Json $archiveManifest
    foreach ($item in $doc.files) {
        if ($item.source -eq $DeskDist) {
            Invoke-Change "restore desk dist" { Invoke-Robocopy ([string]$item.archived) $DeskDist }
            continue
        }
        [void](Copy-Verified ([string]$item.archived) ([string]$item.source))
    }
    # The previous release opens the restored 2.2 GB execution.sqlite with two whole-file walks
    # (cold: host_integrity 91 s + host_verify 96 s on 10-01); 300 s left no margin for the boot order.
    # Only this supervisor key changes; the shadow config digest stockctl.toml pins is untouched.
    $cfgText = [System.IO.File]::ReadAllText($CtlCfg)
    $patched = [regex]::Replace($cfgText, '(?m)^start_timeout_ms = \d+', ('start_timeout_ms = {0}' -f $StartTimeoutMs))
    if ($patched -ne $cfgText) {
        Invoke-Change "stockctl.toml (previous release) start_timeout_ms -> $StartTimeoutMs" { Write-Utf8 $CtlCfg $patched }
    }
    Step-G-Warm
    # 5. tasks as they were: desk_sections removed, surface_refresh back in its archived state
    if (Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name) {
        Invoke-Change 'delete desk_sections task' { Unregister-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name -Confirm:$false }
    }
    $xml = Join-Path $ArchiveDir 'task-surface_refresh.xml'
    if ((Test-Path -LiteralPath $xml) -and -not (Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name)) {
        Invoke-Change 're-register surface_refresh task from the archive' {
            Register-ScheduledTask -TaskPath $TaskSurfaceRefresh.Path -TaskName $TaskSurfaceRefresh.Name -Xml ([System.IO.File]::ReadAllText($xml)) | Out-Null
            $was = [System.IO.File]::ReadAllText((Join-Path $ArchiveDir 'task-surface_refresh.state')).Trim()
            if ($was -eq 'Disabled') { Disable-ScheduledTask -TaskPath $TaskSurfaceRefresh.Path -TaskName $TaskSurfaceRefresh.Name | Out-Null }
        }
    }
    # 6. start the previous release
    $offset = if (Test-Path -LiteralPath $StackErrLog) { (Get-Item -LiteralPath $StackErrLog).Length } else { 0 }
    Step-H-StartPrevious $offset
    Start-Desk
    Invoke-Change 'enable watchdog' { Enable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null }
    Log '==== ROLLBACK done'
    Log (Get-HealthRows)
}

function Step-H-StartPrevious([long]$Offset) {
    $t0ns = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $started = Get-Date
    Invoke-Change "schtasks /run /tn `"$TaskRunner`" (previous release)" {
        $r = Invoke-Native $Schtasks @('/run', '/tn', $TaskRunner)
        Assert ($r.ExitCode -eq 0) "schtasks /run failed: $($r.Text)"
    }
    if ($WhatIfPreference) { return }
    $cfgText = [System.IO.File]::ReadAllText($CtlCfg)
    $timeout = if ($cfgText -match '(?m)^start_timeout_ms = (\d+)') { [int]$Matches[1] } else { 300000 }
    $deadline = $started.AddMilliseconds($timeout + 180000)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 10
        $h = Get-Health
        if (-not $h) { continue }
        $sup = $h.documents.stockctl
        if (-not ($sup -and [int64]$sup.started_at_ns -ge ($t0ns - 5000000000))) { continue }
        if ($sup.phase -in @('FAILED', 'STOPPED', 'STOPPING')) { Fail "previous release: stockctl phase $($sup.phase): $($sup.fault)" }
        if (Test-CoreServing $h) { Log ("previous release SERVING after {0:n0} s" -f ((Get-Date) - $started).TotalSeconds); return }
    }
    Fail 'previous release did not reach SERVING'
}

# ---------------------------------------------------------------- main
$order = [ordered]@{
    'a' = { Step-A-Build }; 'b' = { Step-B-WatchdogOff }; 'c' = { Step-C-NoProcesses }; 'd' = { Step-D-Backup }
    'e' = { Step-E-Archive }; 'f' = { Step-F-Install }; 'g' = { Step-G-Warm }; 'h' = { Step-H-Start }
    'i' = { Step-I-DeskData }; 'j' = { Step-J-Desk }; 'k' = { Step-K-WatchdogOn }; 'l' = { Step-L-Summary }
}
$letters = @($order.Keys)
$selected = @()
if ($Step.Count -eq 0) { $selected = $letters } else {
    foreach ($s in ($Step | ForEach-Object { $_ -split ',' })) {
        $k = $s.Trim().ToLowerInvariant()
        if ($k -match '^\d+$') { $n = [int]$k; if ($n -ge 1 -and $n -le $letters.Count) { $k = $letters[$n - 1] } }
        if (-not $order.Contains($k)) { throw "unknown step '$s' (a..l or 1..12)" }
        $selected += $k
    }
}

if (-not (Test-Path -LiteralPath $Logs)) { New-Item -ItemType Directory -Force -Path $Logs | Out-Null }
if (-not $WhatIfPreference -and -not (Test-Path -LiteralPath $Work)) { New-Item -ItemType Directory -Force -Path $Work | Out-Null }
Log ("==== deploy-$Stamp {0} by {1} (WhatIf={2}) steps={3}" -f $(if ($Rollback) { 'ROLLBACK' } else { 'deploy' }), $env:USERNAME, [bool]$WhatIfPreference, ($selected -join ','))
$current = ''
try {
    if ($Rollback) {
        $current = 'rollback'
        Invoke-Rollback
    } else {
        foreach ($k in $selected) {
            $current = $k
            $t = Get-Date
            Log "---- step $k"
            & $order[$k]
            Log ("---- step $k done ({0:n0} s)" -f ((Get-Date) - $t).TotalSeconds)
        }
    }
    exit 0
} catch {
    Log "ABORTED in step ${current}: $($_.Exception.Message)"
    Log 'Nothing was rolled back automatically. Resume with -Step <next>, or -Rollback.'
    exit 1
}
