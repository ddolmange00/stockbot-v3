<#
  Session 33 Shadow rehearsal on copies (PM 97, 2026-10-11).
  STATUS 2026-10-11: prepared and parse-checked, NOT RUN - Shadow moved behind the STR-31 setups (owner decision
  16:00); run it on the install that carries them, right before that Shadow (doc: ../2026-10-11-shadow-readiness.md 3). Everything lives under -Root (C:\t\33-shadow):
  bin (copied service images), state (DB copies from a pre-deploy backup), authority (scratch rust-authority
  marker), deploy (deploy init output), etc (scratch operator file), logs, work.
  Isolation: own state dir, own authority root, own pipe namespace; no collector, no broker view (no KIS/Toss
  connection); never opens C:\stock\state databases; never runs anything from C:\stock\bin.
  The live deploy script counts stack processes by IMAGE NAME: never run a phase that starts processes while the
  PM's install / Shadow run is in progress.
  Phases: prep | init [-Edit set|s04|acc|none] | backup | firstboot | packages | retire | uncache | runner | legacy (stack
          stopped; three inventory experiments over a scratch legacy root) | stop | restart | restore | status | cleanup
  2026-10-12 (5a, SB-19): the runner's restore stage reads regular-session totals from <state>\regular_sessions when
  they are there (RegularSessionBook, written at the end of a boot); the production state has none before the first
  Shadow boot. Every stack start logs that directory; 'uncache' moves it aside (kept under <root>\backup) so the next
  boot is the uncached one - restore's database step leaves it, so without 'uncache' a second rehearsal boots cached.
  2026-10-11 (lead 97): the STR-31 package set. 'init -Edit set' edits the scratch operator file and 'packages' runs the
  registry sequence through scripts\ops\deploy\package-set.ps1 - the functions deploy-20261006.ps1 step o runs - so the
  rehearsal tests step o's own code: -PackageSet (absent: the STR-31 set) ACTIVE and -Retire RETIRED in one activate.
  -PackageStrategy / -PackageVersion name a set of one (the path before); 'retire' is that path's separate retirement.
  PowerShell 7. ASCII only.
#>
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('prep', 'init', 'shim', 'backup', 'firstboot', 'packages', 'retire', 'uncache', 'runner', 'legacy', 'stop', 'restart', 'restore', 'status', 'cleanup')]
    [string]$Phase,
    [ValidateSet('none', 'set', 's04', 'acc')][string]$Edit = 'none',
    [string]$Root = 'C:\t\33-shadow',
    [string]$Backup = 'C:\stock\backup\pre-deploy-20261011b',
    [string]$LiveBin = 'C:\stock\bin',
    [string]$LiveEtc = 'C:\stock\etc',
    [string]$LiveState = 'C:\stock\state',
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    [string]$Namespace = 'stockbot-33-rehearsal',
    [string]$RuntimeSid = 'S-1-5-21-1367474777-677569335-3138092759-1001',
    [string]$Account = 'KR-SHADOW-1',
    # deploy-20261006.ps1's -PackageSet default; -PackageStrategy / -PackageVersion = a set of one, not both.
    [string[]]$PackageSet = @('S04_SWING_BREAKOUT@1.5.1', 'S04_SWING_RETEST@1.0.0', 'S03S_SWING_PULLBACK_BUY@1.0.0',
                              'S06_SWING_TREND_FOLLOW@1.0.0', 'S07_EVENT_GAP_FILL@1.0.0', 'S08_EVENT_CONTINUATION@1.0.0',
                              'S09_VALUE_PULLBACK_BUY@1.0.0', 'S10_WYCKOFF_SPRING@1.0.1'),
    [string]$PackageStrategy = 'S04_SWING_BREAKOUT',
    [string]$PackageVersion = '1.4.0',
    [string[]]$Retire = @('ACC_HIDDEN_GEM'),
    # The release the derived-capability vocabulary is read at (init -Edit set): the installed release's commit.
    [string]$Commit = 'HEAD',
    [switch]$NoCapabilityReconcile,
    [int]$RunMinutes = 10,
    [int]$LegacySeconds = 90,
    [int]$StartTimeoutMs = 900000,
    [int]$MinFreeMb = 3072,
    [string]$Evidence = 'C:\t\33-shadow-evidence',
    # Rehearsal-only: the supervisor's and the runtime's task-store scans read a copy of the task definitions this
    # (non-elevated) session can read (<root>\tasks) - the real store has definitions only an administrator reads,
    # changed since the 2026-09-27 seal. Documented as a deviation; the real runner runs elevated.
    [switch]$TaskStoreShim,
    [switch]$LeaveRunning
)
$ErrorActionPreference = 'Stop'
$Bin = Join-Path $Root 'bin'; $State = Join-Path $Root 'state'; $Auth = Join-Path $Root 'authority'
$Deploy = Join-Path $Root 'deploy'; $Etc = Join-Path $Root 'etc'; $Logs = Join-Path $Root 'logs'; $Work = Join-Path $Root 'work'
$Op = Join-Path $Etc 'deploy.toml'
$Ctl = Join-Path $Bin 'stockctl.exe'
$FirstBootCfg = Join-Path $Deploy 'stockctl.first-boot.toml'
$FullCfg = Join-Path $Deploy 'stockctl.toml'
$RunnerCfg = Join-Path $Deploy 'stockctl.rehearsal.toml'
$StackLog = Join-Path $Logs 'stack.log'
$VenvPy = 'C:\stock\venv-desk\Scripts\python.exe'        # outside the repository: not a legacy interpreter
# The legacy-inventory experiment never runs an interpreter of the repository (AGENTS.md 5, 2026-10-11): the scratch
# deployment's legacy_root is pointed at <root>\legacy, holding cmd.exe copied as .venv\Scripts\python.exe - the
# shape tests/cutover.rs uses.
$FakeRoot = Join-Path $Root 'legacy'
$FakePy = Join-Path $FakeRoot '.venv\Scripts\python.exe'
$Tasks = Join-Path $Root 'tasks'
$HostDeployment = Join-Path $Deploy 'host_deployment.json'
$StateDb = Join-Path $Repo 'scripts\ops\deploy\state_db.py'
$LogFile = Join-Path $Logs 'rehearsal.log'
$Images = @('stockctl', 'stock-runtime', 'stock-execd', 'stock-surface', 'stock-human', 'stock-stream', 'stock-broker-view')

function Log([string]$m) {
    $t = '{0} [{1}] {2}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Phase, $m
    Write-Host $t
    if (Test-Path -LiteralPath $Logs) { Add-Content -LiteralPath $LogFile -Value $t -Encoding utf8 }
}
function Fail([string]$m) { Log "FAILED: $m"; throw $m }
# deploy-20261006.ps1 step o's package-set functions (they call Log, Fail, Assert and Invoke-Change).
function Assert([bool]$c, [string]$m) { if (-not $c) { Fail $m } }
function Invoke-Change([string]$What, [scriptblock]$Action) { Log $What; & $Action }
. (Join-Path $Repo 'scripts\ops\deploy\package-set.ps1')
$PackageSingle = $PSBoundParameters.ContainsKey('PackageStrategy') -or $PSBoundParameters.ContainsKey('PackageVersion')
if ($PackageSingle -and $PSBoundParameters.ContainsKey('PackageSet')) { throw '-PackageSet, or -PackageStrategy / -PackageVersion - not both' }
$PackageNames = @(if ($PackageSingle) { '{0}@{1}' -f $PackageStrategy, $PackageVersion } else {
                      $PackageSet | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ } })
function Sha([string]$p) { (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash.ToLowerInvariant() }
function FreeMb { [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024) }
function Native([string]$exe, [string[]]$argv, [string]$out = '') {
    $prev = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { $lines = @(& $exe @argv 2>&1 | ForEach-Object { "$_" }); $code = $LASTEXITCODE } finally { $ErrorActionPreference = $prev }
    if ($out) { Set-Content -LiteralPath $out -Value ($lines -join "`r`n") -Encoding utf8 }
    [pscustomobject]@{ Code = $code; Lines = $lines; Text = ($lines -join "`n") }
}
function ScratchProcs {
    $prefix = $Bin.TrimEnd('\') + '\'
    @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) })
}
function RepoInterpreters {
    $prefix = $Repo.TrimEnd('\') + '\'
    @(Get-CimInstance Win32_Process | Where-Object { $_.Name -match '^(python|pythonw|python3|pythonw3|py)\.exe$' -and $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) })
}
function Health([string]$cfg) {
    $r = Native $Ctl @('health', $State, '--config', $cfg, '--json')
    try { return ($r.Text | ConvertFrom-Json) } catch { return $null }
}
function CoreServing($h) {
    if (-not $h) { return $false }
    $sup = $h.documents.stockctl; $rt = $h.documents.'stock-runtime'.snapshot; $ex = $h.documents.'stock-execd'.snapshot
    if (-not $sup -or -not $rt -or -not $ex) { return $false }
    return ($sup.phase -eq 'SERVING' -and $rt.host_safety_verified -eq $true -and $ex.host_safety_verified -eq $true -and
            $rt.execution_connected -eq $true -and $ex.execution_connected -eq $true -and $null -eq $rt.fault -and $null -eq $ex.fault)
}
function Brief($h) {
    if (-not $h) { return 'health unreadable' }
    $sup = $h.documents.stockctl; $rt = $h.documents.'stock-runtime'.snapshot; $ex = $h.documents.'stock-execd'.snapshot
    'phase={0} rt={1}/safe={2}/conn={3}/fault={4} ex={5}/safe={6}/conn={7}/fault={8} ok={9}' -f $sup.phase,
        $rt.lifecycle_state, $rt.host_safety_verified, $rt.execution_connected, $rt.fault,
        $ex.lifecycle_state, $ex.host_safety_verified, $ex.execution_connected, $ex.fault, $h.ok
}
# Working set now and at its peak, private commit now and at its peak (PeakPagedMemorySize64 = PeakPagefileUsage):
# the process peaks are kept by the OS, so a reading after SERVING still carries the boot's peak.
function Mem {
    (@(ScratchProcs) | ForEach-Object {
        $p = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue
        if ($p) { '{0}#{1} ws={2:n0}/peak {3:n0}MB private={4:n0}/peak {5:n0}MB' -f $p.ProcessName, $p.Id, ($p.WorkingSet64 / 1MB), ($p.PeakWorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB), ($p.PeakPagedMemorySize64 / 1MB) }
    }) -join '; '
}
# The host comes first: under this much free memory the rehearsal stack is stopped (other sessions' builds and the
# release gate share the machine).
$AbortFreeMb = 900
function Guard-Host([string]$cfg) {
    $free = FreeMb
    if ($free -lt $AbortFreeMb) {
        Log "HOST GUARD: free memory $free MB < $AbortFreeMb MB - stopping the rehearsal stack; $(Mem)"
        [void](Stop-Scratch $cfg 120)
        Fail "stopped for the host: free memory $free MB"
    }
    return $free
}
function Generations {
    $r = Native $VenvPy @($StateDb, 'generation', '--db', (Join-Path $State 'runtime.sqlite'), '--db', (Join-Path $State 'execution.sqlite'), '--db', (Join-Path $State 'human.sqlite'))
    if ($r.Code -ne 0) { Fail "generation read: $($r.Text)" }
    return ($r.Text -replace '\s+', ' ')
}
function LogSize { if (Test-Path -LiteralPath $StackLog) { (Get-Item -LiteralPath $StackLog).Length } else { 0 } }
function LogFrom([long]$offset) {
    if (-not (Test-Path -LiteralPath $StackLog)) { return '' }
    $s = [System.IO.File]::Open($StackLog, 'Open', 'Read', 'ReadWrite,Delete')
    try { if ($offset -gt $s.Length) { $offset = 0 }; [void]$s.Seek($offset, 'Begin'); return (New-Object System.IO.StreamReader($s)).ReadToEnd() } finally { $s.Dispose() }
}
# A top-level TOML key goes before the first table.
function Set-TopLevelKey([string]$Path, [string]$Key, [string]$Line) {
    $text = [System.IO.File]::ReadAllText($Path)
    if ([regex]::IsMatch($text, ('(?m)^{0}\s*=' -f [regex]::Escape($Key)))) { $text = [regex]::Replace($text, ('(?m)^{0}\s*=.*$' -f [regex]::Escape($Key)), $Line.Replace('$', '$$')) }
    else {
        $m = [regex]::Match($text, '(?m)^\[')
        $text = if ($m.Success) { $text.Insert($m.Index, $Line + "`r`n`r`n") } else { $text.TrimEnd() + "`r`n" + $Line + "`r`n" }
    }
    [System.IO.File]::WriteAllText($Path, $text, (New-Object System.Text.UTF8Encoding($false)))
}
# A string value set in host_deployment.json by a text edit, never a JSON round trip (DeploymentManifest denies
# unknown fields; a re-serialisation could change what the generator wrote). The value is a path: no quote or backslash.
function Set-DeploymentKey([string]$Key, [string]$Value) {
    if ($Value -match '["\\]') { Fail "Set-DeploymentKey: '$Value' needs escaping" }
    $text = [System.IO.File]::ReadAllText($HostDeployment)
    $pattern = '"{0}"\s*:\s*"[^"]*"' -f [regex]::Escape($Key)
    $hits = [regex]::Matches($text, $pattern).Count
    if ($hits -gt 1) { Fail "host_deployment.json: $Key appears $hits times" }
    $new = '"{0}": "{1}"' -f $Key, $Value
    $text = if ($hits -eq 1) { [regex]::Replace($text, $pattern, $new.Replace('$', '$$')) } else { $text.Insert($text.IndexOf('{') + 1, "`n  $new,") }
    [System.IO.File]::WriteAllText($HostDeployment, $text, (New-Object System.Text.UTF8Encoding($false)))
    $check = (Get-Content -Raw -LiteralPath $HostDeployment | ConvertFrom-Json).$Key
    if ($check -ne $Value) { Fail "host_deployment.json: $Key reads '$check' after the edit" }
}
function Apply-TaskStoreShim {
    if (-not $TaskStoreShim) { return }
    $store = $Tasks.Replace('\', '/')
    foreach ($f in @($FirstBootCfg, $FullCfg, $RunnerCfg)) { if (Test-Path -LiteralPath $f) { Set-TopLevelKey $f 'legacy_task_store' ("legacy_task_store = '{0}'" -f $store) } }
    Set-DeploymentKey 'legacy_task_store' $store
    Log "task-store shim: legacy_task_store = $store in the three stockctl configs and host_deployment.json (rehearsal-only)"
}
function Events([string]$text, [string]$pattern) { @($text -split "`n" | Where-Object { $_ -match $pattern } | ForEach-Object { $_.TrimEnd() }) }
function Guard-Start {
    if (@(ScratchProcs).Count -gt 0) { Fail "scratch processes already up: $(Mem)" }
    $deploying = @(Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -and $_.CommandLine -match 'deploy-2026\d+[a-z]?\.ps1|oneoff-deploy' -and $_.ProcessId -ne $PID })
    if ($deploying.Count -gt 0) { Fail "a deploy run is in progress (pid $(($deploying | ForEach-Object { $_.ProcessId }) -join ',')): the install's step c counts stack images by name" }
    $free = FreeMb
    if ($free -lt $MinFreeMb) { Fail "free memory $free MB < $MinFreeMb MB" }
    $legacy = @(RepoInterpreters)
    Log ("free {0} MB; repo interpreters now: {1}" -f $free, $(if ($legacy.Count) { ($legacy | ForEach-Object { "$($_.ProcessId)" }) -join ',' } else { 'none' }))
}
function RegularCache {
    $d = Join-Path $State 'regular_sessions'
    if (-not (Test-Path -LiteralPath $d)) { return 'regular_sessions: none - an uncached boot' }
    $files = @(Get-ChildItem -LiteralPath $d -File -Force)
    if ($files.Count -eq 0) { return 'regular_sessions: an empty directory - an uncached boot' }
    'regular_sessions: ' + (($files | ForEach-Object { '{0} {1:n0} B {2:yyyy-MM-dd HH:mm:ss}' -f $_.Name, $_.Length, $_.LastWriteTime }) -join '; ')
}
function Start-Stack([string]$cfg, [string]$name) {
    Guard-Start
    Log "before $name - $(RegularCache)"
    $script:Offset = LogSize
    $script:Started = Get-Date
    $script:T0ns = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $p = Start-Process -FilePath $Ctl -ArgumentList @('start', $State, '--config', $cfg) -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput (Join-Path $Logs "$name.out.log") -RedirectStandardError (Join-Path $Logs "$name.err.log")
    Log "stockctl start ($name) pid $($p.Id), stack.log offset $($script:Offset)"
    return $p
}
function Wait-Serving([string]$cfg, $proc, [switch]$PhaseOnly) {
    $deadline = $script:Started.AddMilliseconds($StartTimeoutMs + 180000)
    $last = ''
    $memEvery = 0
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 5
        $free = Guard-Host $cfg
        if ((++$memEvery % 3) -eq 0) { Log ("  mem +{0:n0} s free {1} MB | {2}" -f ((Get-Date) - $script:Started).TotalSeconds, $free, (Mem)) }
        $h = Health $cfg
        $sup = if ($h) { $h.documents.stockctl } else { $null }
        if ($sup -and [int64]$sup.started_at_ns -ge ($script:T0ns - 5000000000)) {
            $b = Brief $h
            if ($b -ne $last) { Log ("  +{0:n0} s {1}" -f ((Get-Date) - $script:Started).TotalSeconds, $b); $last = $b }
            if (@('FAILED', 'STOPPED', 'STOPPING') -contains [string]$sup.phase) { Log "supervisor $($sup.phase): $($sup.fault)"; return $false }
            $ready = if ($PhaseOnly) { [string]$sup.phase -eq 'SERVING' } else { CoreServing $h }
            if ($ready) { Log ("SERVING after {0:n1} s; {1}" -f ((Get-Date) - $script:Started).TotalSeconds, (Mem)); return $true }
        } elseif ($proc -and $proc.HasExited) {
            Log "stockctl exited $($proc.ExitCode)"; return $false
        }
    }
    Log "not SERVING within $(($StartTimeoutMs + 180000) / 1000) s; last $last"
    return $false
}
function Stop-Scratch([string]$cfg, [int]$timeout = 300) {
    if (@(ScratchProcs).Count -eq 0) { Log 'no scratch process'; return $true }
    $start = Get-Date; $attempt = 0
    while (((Get-Date) - $start).TotalSeconds -lt $timeout) {
        $attempt++
        $t = Get-Date
        $r = Native $Ctl @('stop', $State, '--namespace', $Namespace, '--runtime-sid', $RuntimeSid, '--account', $Account, '--config', $cfg)
        Log ("stockctl stop attempt {0} exit={1} after {2:n1} s: {3}" -f $attempt, $r.Code, ((Get-Date) - $t).TotalSeconds, ($r.Text -replace '\s+', ' '))
        while (((Get-Date) - $t).TotalSeconds -lt 15) {
            if (@(ScratchProcs).Count -eq 0) { Log ("stopped after {0:n1} s (attempt {1})" -f ((Get-Date) - $start).TotalSeconds, $attempt); return $true }
            Start-Sleep -Seconds 2
        }
    }
    Log "still alive after $timeout s: $(Mem)"
    return $false
}
function Stage-Report([string]$label, [string]$From = '') {
    # The stack's lines: <logs>\stack.log when the config has [log]; the first-boot config has none, so its
    # children write into stockctl's own stderr (the -RedirectStandardError file).
    $seg = if ($From) { if (Test-Path -LiteralPath $From) { [System.IO.File]::ReadAllText($From) } else { '' } } else { LogFrom $script:Offset }
    Set-Content -LiteralPath (Join-Path $Work "$label.stack-segment.log") -Value $seg -Encoding utf8
    foreach ($l in (Events $seg '"event":"(HOST_OPEN_STAGE|SHADOW_BOOT_STAGE|SHADOW_RUNNER_BOOTED|SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED|HOST_INTEGRITY_CHECK|STOCKCTL_[A-Z_]+)"')) { Log "  $l" }
    foreach ($l in (Events $seg 'refused|panicked|error|incomplete|legacy_scan|LEGACY|daemon|fenced|LEASE_' | Select-Object -First 25)) { Log "  ! $l" }
    $slow = @(Events $seg '"event":"SHADOW_SLOW_STEP"')
    Log ("  SHADOW_SLOW_STEP lines: {0}; SHADOW_RUNNER_TICK lines: {1}; SHADOW_DAILY_FEED lines: {2}" -f $slow.Count, @(Events $seg '"event":"SHADOW_RUNNER_TICK"').Count, @(Events $seg '"event":"SHADOW_DAILY_FEED"').Count)
    $err = Join-Path $Logs 'stack.err.log'
    Log ("  stack.log bytes since start {0:n0}" -f ([long](LogSize) - $script:Offset))
    Log "  after $label - $(RegularCache)"
}

New-Item -ItemType Directory -Force -Path $Logs | Out-Null
Log "==== phase $Phase (root $Root)"
switch ($Phase) {
    'prep' {
        if (@(ScratchProcs).Count -gt 0) { Fail 'scratch processes are up' }
        foreach ($d in @($Bin, $State, $Auth, $Deploy, $Etc, $Work)) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
        foreach ($i in $Images) {
            $src = Join-Path $LiveBin "$i.exe"; $dst = Join-Path $Bin "$i.exe"
            Copy-Item -LiteralPath $src -Destination $dst -Force
            if ((Sha $src) -ne (Sha $dst)) { Fail "copy of $src differs" }
            Log ("bin {0,-18} {1}" -f $i, (Sha $dst))
        }
        $manifest = Get-Content -Raw -LiteralPath (Join-Path $Backup 'backup_manifest.json') | ConvertFrom-Json
        foreach ($name in @('runtime.sqlite', 'execution.sqlite', 'human.sqlite')) {
            $db = @($manifest.databases | Where-Object { $_.name -eq $name })[0]
            $t = Get-Date
            Copy-Item -LiteralPath $db.backup -Destination (Join-Path $State $name) -Force
            $sha = Sha (Join-Path $State $name)
            if ($sha -ne $db.sha256) { Fail "$name copy sha $sha != manifest $($db.sha256)" }
            Log ("db {0} gen {1} {2:n0} B copied {3:n1} s, sha = manifest" -f $name, $db.user_version, $db.size, ((Get-Date) - $t).TotalSeconds)
        }
        Copy-Item -LiteralPath (Join-Path $LiveState 'legacy_attestation.v1.json') -Destination $State -Force
        Log "legacy_attestation.v1.json copied ($(Sha (Join-Path $State 'legacy_attestation.v1.json')))"
        if ($TaskStoreShim) {
            $src = 'C:\Windows\System32\Tasks'; $n = 0; $skipped = 0
            foreach ($file in (Get-ChildItem -LiteralPath $src -Recurse -File -Force -ErrorAction SilentlyContinue)) {
                $rel = $file.FullName.Substring($src.Length + 1)
                $dst = Join-Path $Tasks $rel
                try {
                    $bytes = [System.IO.File]::ReadAllBytes($file.FullName)
                    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
                    [System.IO.File]::WriteAllBytes($dst, $bytes); $n++
                } catch { $skipped++ }
            }
            Log "task-store shim: $n readable definitions copied to $Tasks, $skipped unreadable left out (rehearsal-only)"
        }
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $FakePy) | Out-Null
        Copy-Item -LiteralPath 'C:\Windows\System32\cmd.exe' -Destination $FakePy -Force
        Log "fake legacy root: $FakeRoot (cmd.exe as .venv\Scripts\python.exe, for the inventory experiment)"
        Copy-Item -LiteralPath (Join-Path $LiveEtc 'deploy.toml') -Destination $Op -Force
        $text = [System.IO.File]::ReadAllText($Op)
        $fwd = { param($p) $p.Replace('\', '/') }
        $edits = [ordered]@{
            '(?m)^install_dir = ''[^'']*''' = ("install_dir = '{0}'" -f (& $fwd $Bin))
            '(?m)^state_dir = ''[^'']*''' = ("state_dir = '{0}'" -f (& $fwd $State))
            '(?m)^authority_root = ''[^'']*''' = ("authority_root = '{0}'" -f (& $fwd $Auth))
            '(?m)^output_dir = ''[^'']*''' = ("output_dir = '{0}'" -f (& $fwd $Deploy))
            '(?m)^pipe_namespace = "[^"]*"' = ('pipe_namespace = "{0}"' -f $Namespace)
            '(?m)^log_dir = ''[^'']*''' = ("log_dir = '{0}'" -f (& $fwd $Logs))
        }
        foreach ($k in $edits.Keys) {
            $n = [regex]::Matches($text, $k).Count
            if ($n -ne 1) { Fail "operator edit '$k' matched $n times" }
            $v = $edits[$k]
            $text = [regex]::Replace($text, $k, [System.Text.RegularExpressions.MatchEvaluator] { param($m) $v })
        }
        # No Toss reader in the rehearsal: the [broker_view] table goes (up to the next table or the end).
        $bv = [regex]::Match($text, '(?ms)^\[broker_view\]\s*$.*?(?=^\[|\z)')
        if (-not $bv.Success) { Fail 'no [broker_view] table' }
        $text = $text.Remove($bv.Index, $bv.Length)
        # No KIS paper venue either: every [[paper]] table goes. Its env_file is the owner's paper key and its
        # token_cache_dir is under the live state directory, so a rehearsal execd of the kis-paper-order build would
        # take a real token into the live cache. The declaration itself is checked by the install's deploy init.
        $papers = 0
        while ($true) {
            $pp = [regex]::Match($text, '(?ms)^\[\[paper\]\]\s*$.*?(?=^\[|\z)')
            if (-not $pp.Success) { break }
            $text = $text.Remove($pp.Index, $pp.Length)
            $papers++
        }
        if ($text -match '(?m)^[ \t]*\[\[paper\]\]') { Fail 'a [[paper]] table this cannot remove is left in the rehearsal operator file' }
        if ($papers -gt 0) { Log "operator file: $papers [[paper]] table(s) removed (no KIS paper venue in the rehearsal)" }
        [System.IO.File]::WriteAllText($Op, $text, (New-Object System.Text.UTF8Encoding($false)))
        Log "operator file: $Op ($(Sha $Op)); live packages lines kept:"
        foreach ($l in ($text -split "`n" | Where-Object { $_ -match 'strategies/packages/' })) { Log "  $($l.Trim())" }
        Log "repo HEAD $((Native 'git' @('-C', $Repo, 'rev-parse', '--short', 'HEAD')).Text)"
    }
    'init' {
        $text = [System.IO.File]::ReadAllText($Op)
        $setTargets = @()
        if ($Edit -eq 'set') {
            # deploy-20261006.ps1 step o's operator edit (package-set.ps1): the packages array and the capability tables.
            $setTargets = @(Resolve-PackageTargets $PackageNames $Retire $Repo)
            $e = Edit-PackageSetOperatorText -Text $text -Targets $setTargets -Retire $Retire -Derivable (Get-DerivedVocabulary $Repo $Commit) `
                -Templates (Get-CapabilityTemplates) -NoReconcile:$NoCapabilityReconcile
            foreach ($l in $e.Report) { Log "  $l" }
            $text = $e.Text
        } elseif ($Edit -eq 's04') {
            $pattern = "'(?<pre>[^']*/strategies/packages/{0}/)(?<ver>[^/']+)(?<post>/strategy\.toml)'" -f [regex]::Escape($PackageStrategy)
            $hits = [regex]::Matches($text, $pattern)
            if ($hits.Count -ne 1) { Fail "expected one $PackageStrategy source, found $($hits.Count)" }
            Log "edit $PackageStrategy $($hits[0].Groups['ver'].Value) -> $PackageVersion"
            $text = [regex]::Replace($text, $pattern, [System.Text.RegularExpressions.MatchEvaluator] { param($m) "'" + $m.Groups['pre'].Value + $PackageVersion + $m.Groups['post'].Value + "'" })
        } elseif ($Edit -eq 'acc') {
            foreach ($s in $Retire) {
                $line = "(?m)^[ \t]*'[^']*/strategies/packages/{0}/[^/']+/strategy\.toml',?[ \t]*(#[^\r\n]*)?\r?\n" -f [regex]::Escape($s)
                if ([regex]::Matches($text, $line).Count -ne 1) { Fail "no package line of $s" }
                $text = [regex]::Replace($text, $line, '')
                Log "edit: $s package line removed"
            }
        }
        [System.IO.File]::WriteAllText($Op, $text, (New-Object System.Text.UTF8Encoding($false)))
        $n = @(Get-ChildItem -LiteralPath $Work -Filter 'deploy-init-*.txt' -ErrorAction SilentlyContinue).Count + 1
        $out = Join-Path $Work "deploy-init-$n-$Edit.txt"
        if ((FreeMb) -lt $MinFreeMb) { Fail "free memory $(FreeMb) MB < $MinFreeMb MB" }
        $t = Get-Date
        $p = Start-Process -FilePath $Ctl -ArgumentList @('deploy', 'init', $Op.Replace('\', '/')) -WindowStyle Hidden -PassThru `
            -RedirectStandardOutput $out -RedirectStandardError ($out + '.err')
        # Int64 from the start: [Math]::Max on an Int32 seed takes the Int32 overload and throws past 2 GiB
        # (2026-10-12 09:43 - the STR-31 set's deploy init passed 2.08 GB and the phase died on its own counter).
        $peak = [int64]0; $priv = [int64]0; $minFree = [int]::MaxValue
        while (-not $p.HasExited) {
            $q = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
            if ($q) { $peak = [Math]::Max($peak, $q.PeakWorkingSet64); $priv = [Math]::Max($priv, [Math]::Max($q.PrivateMemorySize64, $q.PeakPagedMemorySize64)) }
            $free = FreeMb; $minFree = [Math]::Min($minFree, $free)
            if ($free -lt $AbortFreeMb) {
                Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
                Fail ("HOST GUARD: free memory {0} MB during deploy init (peak ws {1:n0} MB) - stopped; its %TEMP%\stock-deploy-rehearsal-{2}-* scratch is left to delete" -f $free, ($peak / 1MB), $p.Id)
            }
            Start-Sleep -Milliseconds 500
        }
        Log ("deploy init lowest free memory {0} MB" -f $minFree)
        $p.WaitForExit()
        $secs = ((Get-Date) - $t).TotalSeconds
        $body = (Get-Content -Raw -LiteralPath $out) + "`n" + (Get-Content -Raw -LiteralPath ($out + '.err'))
        Log ("deploy init exit {0} in {1:n1} s, peak ws {2:n0} MB, peak private {3:n0} MB -> {4}" -f $p.ExitCode, $secs, ($peak / 1MB), ($priv / 1MB), $out)
        foreach ($l in ($body -split "`n" | Where-Object { $_ -match 'WARNING|refus|rehearsal|shadow config sha256|universe|without|bound|unbound' } | Select-Object -First 60)) { Log "  $($l.TrimEnd())" }
        if ($p.ExitCode -ne 0 -or $body -notmatch 'rehearsal: Runner::boot passed') { Fail 'deploy init did not pass' }
        if ($Edit -eq 'set') {
            $passed = [regex]::Match($body, 'rehearsal: Runner::boot passed with (?<set>[^\r\n]*?) active;')
            $rehearsed = @($passed.Groups['set'].Value -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
            foreach ($t in $setTargets) { if ($rehearsed -cnotcontains $t.Target) { Fail "deploy init's rehearsal names no $($t.Target) (it rehearsed $($rehearsed -join ', '))" } }
            foreach ($s in $Retire) { if (@($rehearsed | Where-Object { $_.StartsWith("$s@") }).Count -gt 0) { Fail "deploy init still rehearses $s" } }
            Log "rehearsal names the set: $($rehearsed -join ', ')"
        }
        # The rehearsal stack: the generated Shadow stockctl.toml without [collector] / [broker_view] (no KIS, no Toss).
        $full = [System.IO.File]::ReadAllText($FullCfg)
        foreach ($table in @('collector', 'broker_view')) {
            $m = [regex]::Match($full, ('(?ms)^\[{0}\]\s*$.*?(?=^\[|\z)' -f $table))
            if ($m.Success) { $full = $full.Remove($m.Index, $m.Length); Log "rehearsal config: [$table] removed" }
        }
        [System.IO.File]::WriteAllText($RunnerCfg, $full, (New-Object System.Text.UTF8Encoding($false)))
        Apply-TaskStoreShim
        foreach ($f in @($FullCfg, $FirstBootCfg, $RunnerCfg)) {
            $c = [System.IO.File]::ReadAllText($f)
            $bad = @('C:/stock/state', 'C:/stock/deploy', 'stockbot-shadow', 'C:/stock/bin\', 'C:/stock/bin/') | Where-Object { $c.Contains($_) }
            $authLive = $c.Contains('--authority-root", "C:/Users/ddolm/orca/stockbot-v3/data/state"')
            Log ("{0}: live references {1}; live authority root {2}" -f (Split-Path -Leaf $f), $(if ($bad) { $bad -join ', ' } else { 'none' }), $authLive)
            if ($f -eq $RunnerCfg -and ($bad -or $authLive -or $c -match '(?m)^\[(collector|broker_view)\]')) { Fail "$f is not isolated" }
        }
    }
    'shim' {
        # The task-store shim onto the deploy files the last init wrote, without another deploy init.
        if (-not (Test-Path -LiteralPath $Tasks)) { Fail "no $Tasks (prep -TaskStoreShim)" }
        $script:TaskStoreShim = $true
        Set-Variable -Name TaskStoreShim -Value $true -Scope Script
        Apply-TaskStoreShim
    }
    'backup' {
        # The deploy's step d on the scratch state (state_db.py backup, the same flags), so 'restore' can rehearse the
        # rollback's database restore.
        if (@(ScratchProcs).Count -gt 0) { Fail 'scratch processes are up' }
        $out = Join-Path $Root 'backup'
        $t = Get-Date
        $r = Native $VenvPy @($StateDb, 'backup', '--state-dir', $State, '--out-dir', $out, '--quick-check', '--db', 'runtime.sqlite=10', '--db', 'execution.sqlite=5', '--db', 'human.sqlite') (Join-Path $Work 'backup.json')
        Log ("state_db.py backup exit {0} in {1:n1} s" -f $r.Code, ((Get-Date) - $t).TotalSeconds)
        if ($r.Code -ne 0) { Fail $r.Text }
        foreach ($db in ($r.Text | ConvertFrom-Json).databases) { Log ("  {0} gen {1} {2:n0} B backup {3} s quick_check {4} ({5} s)" -f $db.name, $db.user_version, $db.size, $db.backup_seconds, $db.quick_check, $db.quick_check_seconds) }
    }
    'restore' {
        # The rollback's database step (Invoke-Rollback 3): the post-run files moved aside, the backup copied back.
        if (@(ScratchProcs).Count -gt 0) { Fail 'scratch processes are up' }
        New-Item -ItemType Directory -Force -Path $Evidence | Out-Null
        Copy-Item -Path (Join-Path $Logs '*.log') -Destination $Evidence -Force -ErrorAction SilentlyContinue
        Copy-Item -Path (Join-Path $Work '*') -Destination $Evidence -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath (Join-Path $State 'health\sla.json')) { Copy-Item -LiteralPath (Join-Path $State 'health\sla.json') -Destination (Join-Path $Evidence 'sla-final.json') -Force }
        Log "evidence copied to $Evidence before the restore"
        $manifest = Join-Path (Join-Path $Root 'backup') 'backup_manifest.json'
        $keep = Join-Path (Join-Path $Root 'backup') ('post-run-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
        $t = Get-Date
        $r = Native $VenvPy @($StateDb, 'restore', '--manifest', $manifest, '--state-dir', $State, '--keep-current', $keep) (Join-Path $Work 'restore.json')
        Log ("state_db.py restore exit {0} in {1:n1} s: {2}" -f $r.Code, ((Get-Date) - $t).TotalSeconds, ($r.Text -replace '\s+', ' ').Substring(0, [Math]::Min(400, ($r.Text -replace '\s+', ' ').Length)))
        Log "generations after restore: $(Generations)"
    }
    'firstboot' {
        Log "generations before: $(Generations)"
        $p = Start-Stack $FirstBootCfg 'first-boot'
        $ok = Wait-Serving $FirstBootCfg $p -PhaseOnly
        Log "generations after: $(Generations)"
        [void](Stop-Scratch $FirstBootCfg)
        Stage-Report 'first-boot' (Join-Path $Logs 'first-boot.err.log')
        Log "first-boot err log tail: $((Get-Content -LiteralPath (Join-Path $Logs 'first-boot.err.log') -Tail 5 -ErrorAction SilentlyContinue) -join ' | ')"
        if (-not $ok) { Fail 'first boot not SERVING' }
    }
    'packages' {
        # deploy-20261006.ps1 step o's registry sequence (package-set.ps1 Invoke-PackageSetRegistry) over the scratch
        # state: the set ACTIVE and -Retire RETIRED in one activate, open lots stopping it before any write.
        $targets = @(Resolve-PackageTargets $PackageNames $Retire $Repo)
        $r = Invoke-PackageSetRegistry $Ctl $State $targets $Retire
        if (-not $r) { Fail 'the registry sequence returned nothing' }
        Set-Content -LiteralPath (Join-Path $Work 'packages.json') -Value ($r | ConvertTo-Json -Depth 6) -Encoding utf8
        Log ("after the set: revision {0} -> {1}: {2}" -f $r.Previous, $r.Revision, ($r.Members -join ' '))
    }
    'retire' {
        $pk = { param([string[]]$a) $r = Native $Ctl (@('packages') + $a); $line = @($r.Lines | Where-Object { $_.TrimStart().StartsWith('{') }) | Select-Object -Last 1; Log "  packages $($a -join ' ') -> exit $($r.Code): $line"; if ($line) { $line | ConvertFrom-Json } else { $null } }
        $list = & $pk @('list', $State)
        $members = @(@($list.active.members) | Where-Object { $_ })
        $tokens = @($members | ForEach-Object { if ($Retire -contains ([string]$_.strategy).Split('@')[0]) { '{0}=RETIRED' -f $_.strategy } else { '{0}={1}' -f $_.strategy, $_.state } })
        $act = & $pk (@('activate', $State) + $tokens + @('--expected-revision', [string]$list.active.revision))
        if (-not $act -or $act.ok -ne $true) { Fail 'retire refused' }
        $after = & $pk @('list', $State)
        Log ("after retire: revision {0}: {1}" -f $after.active.revision, ((@($after.active.members) | ForEach-Object { "$($_.strategy)=$($_.state)" }) -join ' '))
    }
    'uncache' {
        # The production first Shadow boot reads no regular-session cache (C:\stock\state has none): the next boot
        # here is that one once the scratch cache is moved aside - kept, never deleted, for reading.
        if (@(ScratchProcs).Count -gt 0) { Fail 'scratch processes are up' }
        $d = Join-Path $State 'regular_sessions'
        Log (RegularCache)
        if (Test-Path -LiteralPath $d) {
            $aside = Join-Path (Join-Path $Root 'backup') ('regular_sessions-aside-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
            Move-Item -LiteralPath $d -Destination $aside
            Log "moved aside to $aside; now $(RegularCache)"
        }
    }
    'runner' {
        Log "generations before: $(Generations)"
        $p = Start-Stack $RunnerCfg 'runner'
        $ok = Wait-Serving $RunnerCfg $p
        Stage-Report 'runner-boot'
        if (-not $ok) { [void](Stop-Scratch $RunnerCfg); Fail 'runner not SERVING' }
        $h = Health $RunnerCfg
        Set-Content -LiteralPath (Join-Path $Work 'health-serving.json') -Value ($h | ConvertTo-Json -Depth 20) -Encoding utf8
        $end = (Get-Date).AddMinutes($RunMinutes)
        while ((Get-Date) -lt $end) { Start-Sleep -Seconds 60; $free = Guard-Host $RunnerCfg; Log ("  free {0} MB | {1} | {2}" -f $free, (Brief (Health $RunnerCfg)), (Mem)) }
        Stage-Report 'runner-run'
        $sla = Join-Path $State 'health\sla.json'
        if (Test-Path -LiteralPath $sla) { Copy-Item -LiteralPath $sla -Destination (Join-Path $Work 'sla-runner.json') -Force; Log "sla.json copied" } else { Log 'no sla.json yet' }
        if (-not $LeaveRunning) { [void](Stop-Scratch $RunnerCfg); Log "generations after stop: $(Generations)" }
    }
    'legacy' {
        # The cutover inventory against a scratch legacy root (no repository interpreter runs - AGENTS.md 5): the stack
        # is stopped on entry; host_deployment.json legacy_root -> <root>\legacy for the three experiments, restored after.
        if (@(ScratchProcs).Count -gt 0) { Fail 'stop the rehearsal stack first (phase stop)' }
        $doc = Get-Content -Raw -LiteralPath $HostDeployment | ConvertFrom-Json
        $original = [string]$doc.legacy_root
        Set-DeploymentKey 'legacy_root' ($FakeRoot.Replace('\', '/'))
        Log "legacy_root $original -> $FakeRoot (restored at the end)"
        $fake = { param([int]$seconds) Start-Process -FilePath $FakePy -ArgumentList ('/c ping -n {0} 127.0.0.1 > nul' -f $seconds) -WindowStyle Hidden -PassThru }
        try {
            # A. serving, then a legacy interpreter appears: READY withdrawn at the next host sample, back after it exits
            $p = Start-Stack $RunnerCfg 'legacy-a'
            if (-not (Wait-Serving $RunnerCfg $p)) { Fail 'not SERVING over the scratch legacy root' }
            $script:Offset = LogSize
            $py = & $fake $LegacySeconds
            Log "A: fake legacy interpreter pid $($py.Id) ($FakePy) for about $LegacySeconds s"
            $t = Get-Date; $lostAt = $null; $backAt = $null
            while (((Get-Date) - $t).TotalSeconds -lt ($LegacySeconds + 120)) {
                Start-Sleep -Seconds 5; [void](Guard-Host $RunnerCfg)
                $h = Health $RunnerCfg; $serving = CoreServing $h; $s = ((Get-Date) - $t).TotalSeconds
                if (-not $serving -and -not $lostAt) { $lostAt = $s }
                if ($serving -and $lostAt -and $py.HasExited -and -not $backAt) { $backAt = $s }
                Log ("  A +{0:n0} s interpreter {1} | {2}" -f $s, $(if ($py.HasExited) { 'exited' } else { 'alive' }), (Brief $h))
                if ($backAt) { break }
            }
            Log ("A: READY lost at +{0} s, back at +{1} s (interpreter lived ~{2} s)" -f $lostAt, $backAt, $LegacySeconds)
            Stage-Report 'legacy-a'
            # B. serving, then a legacy manifest names a live process that is not ours (this shell): the reused-pid case
            $script:Offset = LogSize
            $manifest = Join-Path $Auth 'active_runtime.json'
            $m = [ordered]@{ schema = 'active_runtime.v2'; mode = 'shadow'; pid = $PID; process_started_at_utc = '2026-09-25T07:21:26.478110+00:00' }
            [System.IO.File]::WriteAllText($manifest, ($m | ConvertTo-Json), (New-Object System.Text.UTF8Encoding($false)))
            Log "B: scratch manifest names pid $PID (this shell, created $((Get-Process -Id $PID).StartTime)), recorded start 2026-09-25T07:21:26Z"
            $t = Get-Date; $lostAt = $null
            while (((Get-Date) - $t).TotalSeconds -lt 75) {
                Start-Sleep -Seconds 5; $h = Health $RunnerCfg; $s = ((Get-Date) - $t).TotalSeconds
                if (-not (CoreServing $h) -and -not $lostAt) { $lostAt = $s }
                Log ("  B +{0:n0} s manifest present | {1}" -f $s, (Brief $h))
            }
            Remove-Item -LiteralPath $manifest -Force
            $t = Get-Date; $backAt = $null
            while (((Get-Date) - $t).TotalSeconds -lt 120) {
                Start-Sleep -Seconds 5; $h = Health $RunnerCfg; $s = ((Get-Date) - $t).TotalSeconds
                Log ("  B +{0:n0} s manifest gone | {1}" -f $s, (Brief $h))
                if (CoreServing $h) { $backAt = $s; break }
            }
            Log ("B: READY lost at +{0} s with the manifest, back {1} s after it went" -f $lostAt, $backAt)
            Stage-Report 'legacy-b'
            [void](Stop-Scratch $RunnerCfg)
            # C. a legacy interpreter alive at the start: the runtime's boot is refused, the supervisor retries
            $py = & $fake 300
            Log "C: fake legacy interpreter pid $($py.Id) alive before the start"
            Start-Sleep -Seconds 2
            $p = Start-Stack $RunnerCfg 'legacy-c'
            $t = Get-Date
            while (((Get-Date) - $t).TotalSeconds -lt 150) { Start-Sleep -Seconds 10; [void](Guard-Host $RunnerCfg); Log ("  C +{0:n0} s interpreter alive | {1}" -f ((Get-Date) - $t).TotalSeconds, (Brief (Health $RunnerCfg))); if ($p.HasExited) { Log "C: stockctl exited $($p.ExitCode)"; break } }
            [void](Native 'C:\Windows\System32\taskkill.exe' @('/PID', [string]$py.Id, '/T', '/F'))
            Log 'C: fake interpreter stopped'
            # The retry is a whole runner boot (2026-10-12: 272 s to SHADOW_RUNNER_BOOTED, 4 GB+): Wait-Serving's bound
            # and its host guard, not the 300 s of the 2026-10-11 boot.
            $t = Get-Date
            while (((Get-Date) - $t).TotalSeconds -lt (($StartTimeoutMs + 180000) / 1000) -and -not $p.HasExited) {
                Start-Sleep -Seconds 10; [void](Guard-Host $RunnerCfg); $h = Health $RunnerCfg
                Log ("  C after +{0:n0} s | {1}" -f ((Get-Date) - $t).TotalSeconds, (Brief $h))
                if (CoreServing $h) { Log 'C: SERVING after the interpreter went'; break }
            }
            Stage-Report 'legacy-c'
            $restarts = @(Events (LogFrom $script:Offset) 'exited with code|restart').Count
            Log "C: exit/restart lines since the start: $restarts"
            [void](Stop-Scratch $RunnerCfg)
        } finally {
            Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq $FakePy } | ForEach-Object { [void](Native 'C:\Windows\System32\taskkill.exe' @('/PID', [string]$_.ProcessId, '/T', '/F')) }
            if (Test-Path -LiteralPath (Join-Path $Auth 'active_runtime.json')) { Remove-Item -LiteralPath (Join-Path $Auth 'active_runtime.json') -Force }
            Set-DeploymentKey 'legacy_root' $original
            Log "legacy_root restored to $original"
        }
    }
    'stop' { [void](Stop-Scratch $RunnerCfg); Log "generations: $(Generations)" }
    'restart' {
        $p = Start-Stack $RunnerCfg 'restart'
        $ok = Wait-Serving $RunnerCfg $p
        Stage-Report 'restart'
        $pk = Native $Ctl @('packages', 'list', $State)
        Log "packages list (while serving): $($pk.Text -replace '\s+', ' ')"
        if (-not $LeaveRunning) { [void](Stop-Scratch $RunnerCfg) }
        if (-not $ok) { Fail 'restart not SERVING' }
    }
    'status' {
        Log "scratch processes: $(Mem)"
        if (Test-Path -LiteralPath $RunnerCfg) { Log (Brief (Health $RunnerCfg)) }
        if (Test-Path -LiteralPath (Join-Path $State 'runtime.sqlite')) { Log "generations: $(Generations)" }
        Log (RegularCache)
        Log "free $(FreeMb) MB"
    }
    'cleanup' {
        if (@(ScratchProcs).Count -gt 0) { if (Test-Path -LiteralPath $RunnerCfg) { [void](Stop-Scratch $RunnerCfg) } }
        if (@(ScratchProcs).Count -gt 0) { Fail "scratch processes remain: $(Mem)" }
        $bytes = (Get-ChildItem -LiteralPath $Root -Recurse -File -Force | Measure-Object -Property Length -Sum).Sum
        $keep = $Evidence
        New-Item -ItemType Directory -Force -Path $keep | Out-Null
        Copy-Item -Path (Join-Path $Logs '*.log') -Destination $keep -Force -ErrorAction SilentlyContinue
        Copy-Item -Path (Join-Path $Work '*') -Destination $keep -Force -ErrorAction SilentlyContinue
        Write-Host ("removing {0} ({1:n2} GB)" -f $Root, ($bytes / 1GB))
        Remove-Item -LiteralPath $Root -Recurse -Force
        Write-Host ("removed; evidence kept in {0}" -f $keep)
    }
}
Log "==== phase $Phase done"
