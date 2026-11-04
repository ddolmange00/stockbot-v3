<#
.SYNOPSIS
  Shadow 첫 1시간 점검 — 판정표 §5.4(docs/research/2026-10-11-shadow-readiness.md)를 명령 하나로. 읽기 전용.

.DESCRIPTION
  §5.4 표의 행과 '행별 읽기 명령과 합격 기준'을 그대로 옮겼다. 행마다 실측·기대·판정을 표로 낸다.
  판정 = 합격 · 불합격 · 미확인(사람이 읽거나 아직 값이 없음) · 미기동(러너가 아직 안 떠서 볼 수 없음).

  쓰는 것: -OutDir(기본 C:\stock\tmp\shadow-first-hour)의 결과 사본(json·md) 하나뿐이다(-NoSave 면 그것도 없음).
  읽는 것: stockctl health · packages list(둘 다 읽기 전용), health\*.json, stack.log(step h 가 deploy 로그에 적은
  offset 뒤만 — h 뒤에 회전했으면 h 때의 파일(h 뒤 첫 회전 파일)부터 그 뒤 회전 파일 · 지금 파일까지), stack.err.log(같은 줄의
  launcher log offset 뒤 — log_capture 가 패닉 · 치명 오류 · 자식 종료 줄을 여기에 한 벌 더 적는다, 회전 없음), sqlite(venv-dev python, mode=ro), deploy-init.txt, shadow_config.json, deploy.toml, sla.json,
  예약 작업 3개, 데스크 GET 두 개, 성능 카운터, 공시 폴의 작업 로그·DART 호출 원장·lake events(dart_list_poll).
  env 파일은 열지도 존재를 보지도 않는다.

  러너가 아직 안 떴으면(deploy 로그에 step h 의 'stack log: … (offset N)' 줄이 없으면) 러너 쪽 행은 '미기동'이다.
  이 스크립트가 정한 판정 규칙(97 확인 2026-10-12):
  - 미리보기 스위치: h 전 두 파일 불일치는 정상(step o 의 deploy init 이 shadow_config.json 을 다시 쓴다), h 뒤 불일치는 불합격.
  - SLOW_STEP: runner_tick 1초 초과 줄 ÷ loop.runner_tick 관측 ≥ 0.5 면 불합격.
  - sla.json: sla_report.v4 이상을 새 릴리스 표본으로 본다(v5 = stages 에 max_ns, 33 SB-11).
  exit 1 = 불합격 행이 하나라도 있음.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\shadow_first_hour.ps1 -Stamp 20261012b
#>
param(
    [string]$Stamp = '20261012b',
    [string]$State = 'C:\stock\state',
    [string]$Bin = 'C:\stock\bin',
    [string]$CtlConfig = 'C:\stock\deploy\stockctl.toml',
    [string]$Operator = 'C:\stock\etc\deploy.toml',
    [string]$ShadowConfig = 'C:\stock\deploy\shadow_config.json',
    [string]$Python = 'C:\stock\venv-dev\Scripts\python.exe',
    [string]$Logs = 'C:\stock\logs',
    [string]$Tmp = 'C:\stock\tmp',
    [string]$RepoVenv = 'C:\Users\ddolm\orca\stockbot-v3\.venv',
    # 데이터 작업(data-job.cmd)의 data/ — 작업 로그·DART 호출 원장·lake events.
    [string]$RepoData = 'C:\Users\ddolm\orca\stockbot-v3\data',
    [string]$DeskUrl = 'http://127.0.0.1:9120',
    [int]$EntryMinutes = 30,
    # §5.4 '세대·패키지' 행의 기대: 13개 ACTIVE(V3 등급표 설치 세트 2026-10-26, 그 전 FIX-1025 세트 2026-10-25 — stockctl packages list 그대로), RETIRED 없음.
    [string[]]$ExpectActive = @('HUMAN_MANUAL@1.0.0', 'S03S_SWING_PULLBACK_BUY@1.10.0', 'S04_SWING_BREAKOUT@1.14.0',
        'S04_SWING_RETEST@1.9.0', 'S06_SWING_TREND_FOLLOW@1.9.0', 'S07_EVENT_GAP_FILL@1.5.0',
        'S08_EVENT_CONTINUATION@1.5.0', 'S09_VALUE_PULLBACK_BUY@1.11.0', 'S10_WYCKOFF_SPRING@1.8.0',
        'S11_INTRADAY_MOMENTUM@1.6.0', 'S12_STRUCTURE_PULLBACK@1.7.0', 'S13_EARLY_UPTREND@1.6.0',
        'S14_ADVERSE_ABSORB@1.5.0'),
    [string[]]$ExpectRetired = @(),
    # FIX-1025 C6(c): older versions held NO_NEW beside their strategy's ACTIVE member while they
    # still own open lots (stockctl packages list `held: true`); empty = none expected, any held
    # version is still listed and must be NO_NEW.
    [string[]]$ExpectHeld = @(),
    # The release's generations (runtime 31 since the account closes' corrections, 2026-10-28 - 30 was
    # the FILL_PRICE restatement and the closes' corrections; execution 10 - plan/FIX-1025.md B7).
    [int]$ExpectRuntimeGen = 32,
    [int]$ExpectExecGen = 10,
    # 결과 사본 — 저장소 밖(실행이 저장소에 추적 안 된 파일을 남기지 않게).
    [string]$OutDir = 'C:\stock\tmp\shadow-first-hour',
    [switch]$NoSave
)

$ErrorActionPreference = 'Continue'
try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false) } catch { }

$PASS = '합격'; $FAIL = '불합격'; $UNKNOWN = '미확인'; $DOWN = '미기동'
$rows = New-Object System.Collections.Generic.List[object]
function Add-Row([string]$No, [string]$Check, [string]$Verdict, [string]$Measured, [string]$Expected) {
    $rows.Add([pscustomobject]@{ '번호' = $No; '확인' = $Check; '판정' = $Verdict; '실측' = $Measured; '기대' = $Expected })
}

# ── helpers ──────────────────────────────────────────────────────────────────

function Invoke-Native([string]$Exe, [string[]]$Arguments) {
    $text = & $Exe @Arguments 2>&1 | ForEach-Object { "$_" }
    [pscustomobject]@{ Code = $LASTEXITCODE; Text = ($text -join "`n") }
}

# Python (venv-dev) fed on stdin; the code prints one JSON line. ASCII-only code.
function Invoke-PyJson([string]$Code) {
    $env:PYTHONIOENCODING = 'utf-8'
    $text = $Code | & $Python -I - 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $last = @($text | Where-Object { $_ -match '^\s*[\{\[]' }) | Select-Object -Last 1
    if ($code -ne 0 -or -not $last) { return [pscustomobject]@{ Ok = $false; Error = (($text | Select-Object -Last 3) -join ' | ') } }
    try { return [pscustomobject]@{ Ok = $true; Value = ($last | ConvertFrom-Json) } }
    catch { return [pscustomobject]@{ Ok = $false; Error = "json: $last" } }
}

# A file Read-Json found but could not read as JSON, with why (G3 8th A-1 F-D): $null from Read-Json
# is "no file" only when Json-Unread says nothing - a file that is there and does not parse is UNKNOWN
# with its cause, never "absent, so not applicable" (AGENTS §3: an unknown value is never normal).
$script:JsonUnread = @{}
function Read-Json([string]$Path) {
    $script:JsonUnread.Remove($Path)
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    try {
        $doc = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($null -eq $doc) { $script:JsonUnread[$Path] = '빈 파일' }
        return $doc
    } catch {
        $script:JsonUnread[$Path] = "JSON 아님: $($_.Exception.Message)"
        return $null
    }
}
function Json-Unread([string]$Path) {
    if ($script:JsonUnread.ContainsKey($Path)) { return "$(Split-Path -Leaf $Path) 읽기 실패($($script:JsonUnread[$Path]))" }
    return $null
}

# Bytes of $Path from $Offset on, the writer left writing (FileShare ReadWrite).
function Read-From([string]$Path, [int64]$Offset) {
    $fs = [IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
    try {
        if ($Offset -gt $fs.Length) { return '' }
        [void]$fs.Seek($Offset, 'Begin')
        return [IO.StreamReader]::new($fs).ReadToEnd()
    } finally { $fs.Dispose() }
}

# ── 0. the stack log after step h ───────────────────────────────────────────

# stockctl.toml [log] keep: the rotated stack.log files log_capture keeps (older ones are deleted).
function Get-LogKeep {
    $text = if (Test-Path -LiteralPath $CtlConfig) { Get-Content -LiteralPath $CtlConfig -Raw -Encoding UTF8 } else { '' }
    if ($text -match '(?ms)^\[log\][^\[]*?^keep\s*=\s*(\d+)') { return [int]$Matches[1] }
    return $null
}

# The rotated files of $Path (log_capture.rs: <stem>.<yyyyMMdd-HHmmss>[-N].log, stamped with the local time of the
# rotation), oldest first.
function Get-RotatedLogs([string]$Path) {
    $dir = Split-Path -Parent $Path
    $stem = [IO.Path]::GetFileNameWithoutExtension($Path)
    $shape = '^{0}\.(?<s>\d{{8}}-\d{{6}})(?:-(?<n>\d+))?\.log$' -f [regex]::Escape($stem)
    @(Get-ChildItem -LiteralPath $dir -File -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_.Name -match $shape) {
            [pscustomobject]@{
                File = $_
                At   = [datetime]::ParseExact($Matches['s'], 'yyyyMMdd-HHmmss', $null)
                N    = $(if ($Matches['n']) { [int]$Matches['n'] } else { 0 })
            }
        }
    } | Sort-Object At, N)
}

# The stack log from step h on. The file live at h is the first one rotated at or after h: it is read from h's
# offset, each later rotated file whole, then the live file whole. No rotation since h = the live file from the
# offset. Complete = $false when h's file may be gone (all $Keep kept rotations are from after h - the oldest were
# pruned) or h's instant is unknown.
function Read-StackSince([string]$Path, [int64]$Offset, $Since, $Keep) {
    $parts = @()
    $text = ''
    $complete = $true
    $after = @()
    if ($null -eq $Since) {
        $complete = $false
    } else {
        $all = @(Get-RotatedLogs $Path)
        $after = @($all | Where-Object { $_.At -ge $Since })
        if ($after.Count -gt 0 -and $after.Count -eq $all.Count -and $null -ne $Keep -and $all.Count -ge $Keep) { $complete = $false }
    }
    for ($i = 0; $i -lt $after.Count; $i++) {
        $from = if ($i -eq 0) { $Offset } else { 0 }
        $text += Read-From $after[$i].File.FullName $from
        $parts += ('{0} {1} 뒤' -f $after[$i].File.Name, $from)
    }
    if (Test-Path -LiteralPath $Path) {
        $from = if ($after.Count -gt 0) { 0 } else { $Offset }
        $text += Read-From $Path $from
        $parts += ('{0} {1} 뒤' -f (Split-Path -Leaf $Path), $from)
    } else {
        $parts += ('{0} 없음' -f (Split-Path -Leaf $Path))
    }
    [pscustomobject]@{ Text = $text; Note = ($parts -join ' + '); Complete = $complete }
}

$deployLog = Join-Path $Logs "deploy-$Stamp.log"
$hLine = $null
if (Test-Path -LiteralPath $deployLog) {
    $hLine = Select-String -LiteralPath $deployLog -Pattern 'stack log: (?<p>\S+) \(offset (?<o>\d+)\)' | Select-Object -Last 1
}
$started = $null -ne $hLine
$lines = @()
$errLines = @()
$errNote = 'step h 전'
$hAt = $null
$sliceNote = 'step h 전(deploy 로그에 stack log 줄 없음)'
$sliceComplete = $true
if ($started) {
    $stackLog = $hLine.Matches[0].Groups['p'].Value
    $offset = [int64]$hLine.Matches[0].Groups['o'].Value
    if ($hLine.Line -match '^(?<t>\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})') { $hAt = [datetime]::ParseExact($Matches['t'], 'yyyy-MM-dd HH:mm:ss', $null) }
    $slice = Read-StackSince $stackLog $offset $hAt (Get-LogKeep)
    $sliceNote = $slice.Note
    $sliceComplete = $slice.Complete
    if (-not $sliceComplete) { $sliceNote += ' — h 때의 파일이 지워졌을 수 있음(보관 회전 파일이 모두 h 뒤)' }
    $lines = $slice.Text -split "`r?`n" | Where-Object { $_ }
    # The launcher's file (runner-start.cmd's redirect, never rotated): the error stream log_capture copies there.
    if ($hLine.Line -match 'launcher log (?<p>\S+) \(offset (?<o>\d+)\)') {
        $errLog = $Matches['p']
        $errOffset = [int64]$Matches['o']
        if (Test-Path -LiteralPath $errLog) {
            $errLines = (Read-From $errLog $errOffset) -split "`r?`n" | Where-Object { $_ }
            $errNote = '{0} {1} 뒤 {2}줄' -f (Split-Path -Leaf $errLog), $errOffset, @($errLines).Count
        } else {
            $errNote = "$errLog 없음"
        }
    } else {
        $errNote = 'step h 줄에 launcher log offset 없음'
    }
}
function Events([string]$Name) {
    $needle = '"event":"' + $Name + '"'
    @($lines | Where-Object { $_.Contains($needle) } | ForEach-Object { try { $_ | ConvertFrom-Json } catch { } })
}
$v0 = if (-not $started) { $DOWN } elseif ($sliceComplete) { $PASS } else { $UNKNOWN }
Add-Row '0' '스택 로그(h 뒤)' $v0 $sliceNote 'deploy 로그의 step h `stack log: … (offset N)` 뒤 — h 뒤 회전이면 h 뒤 첫 회전 파일의 offset 뒤 · 그 뒤 회전 파일 · 지금 파일'

# ── 1. 스택 상태 ─────────────────────────────────────────────────────────────

$health = Invoke-Native (Join-Path $Bin 'stockctl.exe') @('health', $State.Replace('\', '/'), '--config', $CtlConfig.Replace('\', '/'))
$okLine = if ($health.Text -match 'ok = (true|false)') { $Matches[1] } else { '?' }
$snap = @{}
$healthUnread = @{}
foreach ($s in 'stock-runtime', 'stock-execd', 'stock-stream', 'stock-broker-view') {
    $hPath = Join-Path $State "health\$s.json"
    $doc = Read-Json $hPath
    $snap[$s] = if ($doc) { $doc.snapshot } else { $null }
    $why = Json-Unread $hPath
    if ($why) { $healthUnread[$s] = $why }
}
$rt = $snap['stock-runtime']; $ex = $snap['stock-execd']; $st = $snap['stock-stream']; $bv = $snap['stock-broker-view']
$m1 = 'exit {0} ok={1} · runtime {2} conn={3} safety={4} · execd {5} conn={6} safety={7} · collector {8} · broker {9}' -f `
    $health.Code, $okLine, $rt.lifecycle_state, $rt.execution_connected, $rt.host_safety_verified,
    $ex.lifecycle_state, $ex.execution_connected, $ex.host_safety_verified, $st.collector_state, $bv.broker_state
$ok1 = ($health.Code -eq 0) -and ($okLine -eq 'true') -and ($rt.execution_connected -eq $true) -and ($rt.host_safety_verified -eq $true) `
    -and ($ex.execution_connected -eq $true) -and ($ex.host_safety_verified -eq $true) `
    -and (@('IDLE', 'STREAMING') -contains $st.collector_state) -and ($bv.broker_state -eq 'SYNCED')
$notRunning = $health.Text -match 'stockctl\.json\s+NOT_RUNNING'
if ($healthUnread.Count -gt 0) { $m1 += ' · ' + (@($healthUnread.Values) -join ' · ') }
# A health file that is there and does not read is UNKNOWN with its cause, not a FAIL of the
# service (nor DOWN) - stockctl's own answer still fails the row.
$v1 = if ($ok1) { $PASS } elseif ($notRunning -or -not $started) { $DOWN }
      elseif ($health.Code -eq 0 -and $okLine -eq 'true' -and $healthUnread.Count -gt 0) { $UNKNOWN }
      else { $FAIL }
Add-Row '1' '스택 상태' $v1 $m1 'exit 0 · ok=true · runtime·execd connected·safety True · collector IDLE/STREAMING · broker SYNCED'

# ── 1b. execd 주행(driver) — 2026-10-13 08:16–14:48 연속 실패가 로그 한 줄뿐이었다(46) ─────────────
# 지금 멈춤(health 의 snapshot.driver_stall.stalled) 또는 h 뒤 SHADOW_DRIVER_STALLED 줄이 하나라도 있으면 불합격.
$stall = if ($ex) { $ex.driver_stall } else { $null }
$stallLines = if ($started) { @(Events 'SHADOW_DRIVER_STALLED') } else { @() }
$m1b = 'driver_stall {0} · STALLED 줄 {1}' -f $(if ($stall) { '{0} 연속 {1}틱 stalled={2} ({3})' -f $stall.code, $stall.failed_ticks, $stall.stalled, $stall.detail } else { '없음' }), $stallLines.Count
if ($healthUnread['stock-execd']) { $m1b += ' · ' + $healthUnread['stock-execd'] }
$v1b = if (-not $ex -and $healthUnread['stock-execd']) { $UNKNOWN } elseif (-not $ex) { $DOWN } elseif (($stall -and $stall.stalled -eq $true) -or $stallLines.Count -gt 0) { $FAIL } elseif ($stall) { $UNKNOWN } else { $PASS }
Add-Row '1b' 'execd 주행' $v1b $m1b 'driver_stall 없음 · SHADOW_DRIVER_STALLED 0줄(연속 20틱 또는 60초 실패 = 멈춤, 경보 execd.driver_stalled) · 실패 중이나 멈춤 전이면 미확인'

# ── 1c. execd 수명 상태 — SB-48 D-6(46 2026-10-13): READY 가 정상 ────────────────────────────
# READY 뒤에 조건을 잃은 DEGRADED 는 세 조건을 모두 만족할 때만 합격, 아니면 불합격:
#   ① 못 채운 조건이 RECONCILE 하나이고, 그 근거의 불일치가 전부 UNKNOWN_RECOVERY 주문(코드가 근거에 적힘)
#   ② 열린 UNKNOWN 수가 30초 사이에 줄었거나, execd 기동 뒤 대조 창($ReconcileWindowMin 분) 안
#   ③ 다른 사유가 섞이지 않음(다른 조건 미충족·진술 없음·UNKNOWN 아닌 불일치·잘린 목록)
# RECOVERING/STARTING(READY 전)은 기동 뒤 대조 창 안이면 미확인, 지나면 불합격.
$ReconcileWindowMin = 15
function Unknown-Recovery-Count($snapshot) {
    # ①·③: 진술 없는 조건 0, 미충족 진술은 RECONCILE 하나, 그 불일치가 전부 'execd UNKNOWN_RECOVERY vs venue …'.
    if (-not $snapshot) { return $null }
    $silent = @($snapshot.missing | Where-Object { $_.reason -eq 'NO_STATEMENT' })
    $notMet = @($snapshot.readiness | Where-Object { $_.status -ne 'MET' })
    if ($silent.Count -ne 0 -or $notMet.Count -ne 1 -or $notMet[0].condition -ne 'RECONCILE') { return $null }
    $evidence = "$($notMet[0].evidence)"
    if ($evidence -notmatch '^SHADOW_BOOK_DIVERGED at \d+: (\d+) divergences: (.*)$') { return $null }
    $count = [int]$Matches[1]
    $listed = $Matches[2]
    if ($listed.EndsWith([string][char]0x2026)) { return $null }  # 잘린 목록: 전부를 볼 수 없음
    $items = @($listed -split '; ')
    if ($items.Count -ne $count) { return $null }
    foreach ($item in $items) {
        if ($item -notmatch 'execd UNKNOWN_RECOVERY vs venue') { return $null }
    }
    return $count
}
$exDoc = Read-Json (Join-Path $State 'health\stock-execd.json')
$exAgeMin = if ($exDoc -and $exDoc.supervisor.started_at_ns) {
    [Math]::Round(((Get-Date).ToUniversalTime() - [DateTimeOffset]::FromUnixTimeMilliseconds([int64]($exDoc.supervisor.started_at_ns / 1000000)).UtcDateTime).TotalMinutes, 1)
} else { $null }
$inWindow = ($null -ne $exAgeMin) -and ($exAgeMin -le $ReconcileWindowMin)
if (-not $ex -and $healthUnread['stock-execd']) {
    $v1c = $UNKNOWN; $m1c = $healthUnread['stock-execd']
} elseif (-not $ex) {
    $v1c = $DOWN; $m1c = 'health\stock-execd.json 없음'
} elseif ($ex.lifecycle_state -eq 'READY') {
    $v1c = $PASS; $m1c = 'READY'
} elseif ($ex.lifecycle_state -eq 'DEGRADED') {
    $first = Unknown-Recovery-Count $ex
    $reasons = (@($ex.readiness | Where-Object { $_.status -ne 'MET' } | ForEach-Object { '{0}: {1}' -f $_.condition, $_.evidence }) +
        @($ex.missing | Where-Object { $_.reason -eq 'NO_STATEMENT' } | ForEach-Object { '{0}: 진술 없음' -f $_.condition })) -join ' | '
    if ($null -eq $first) {
        $v1c = $FAIL; $m1c = 'DEGRADED, UNKNOWN 복구가 아닌 사유 — ' + $reasons
    } else {
        Start-Sleep -Seconds 30
        $againPath = Join-Path $State 'health\stock-execd.json'
        $again = Read-Json $againPath
        $againUnread = Json-Unread $againPath
        $later = if ($again) { $again.snapshot } else { $null }
        $second = Unknown-Recovery-Count $later
        $recovered = $later -and $later.lifecycle_state -eq 'READY'
        $decreasing = ($null -ne $second) -and ($second -lt $first)
        $m1c = 'DEGRADED · UNKNOWN 복구 {0}건 → 30초 뒤 {1} · execd 기동 {2}분 전(창 {3}분)' -f $first,
            $(if ($againUnread) { $againUnread } elseif ($recovered) { 'READY' } elseif ($null -eq $second) { '다른 사유 섞임' } else { "$second 건" }),
            $exAgeMin, $ReconcileWindowMin
        $v1c = if ($againUnread) { $UNKNOWN }
               elseif ($recovered -or $decreasing -or (($null -ne $second) -and $inWindow)) { $PASS }
               else { $FAIL }
    }
} else {
    $m1c = '{0} · execd 기동 {1}분 전(창 {2}분)' -f $ex.lifecycle_state, $exAgeMin, $ReconcileWindowMin
    $v1c = if ($inWindow) { $UNKNOWN } else { $FAIL }
}
Add-Row '1c' 'execd 수명 상태' $v1c $m1c ('READY · DEGRADED 는 ① 미충족이 RECONCILE 하나이고 불일치가 전부 UNKNOWN_RECOVERY ② 30초 사이 감소 또는 기동 뒤 {0}분 안 ③ 다른 사유 없음 — 셋 다일 때만 합격' -f $ReconcileWindowMin)

# ── 2. 부팅 기록 ─────────────────────────────────────────────────────────────

if (-not $started) {
    Add-Row '2' '부팅 기록' $DOWN 'step h 전' 'HOST_OPEN_STAGE runtime·execd · SHADOW_RUNNER_BOOTED 1줄 · 거부 패턴 0 · stack.err.log 패닉·비정상 종료 0'
} else {
    $services = @(Events 'HOST_OPEN_STAGE' | ForEach-Object { "$($_.service)" } | Sort-Object -Unique)
    $booted = @(Events 'SHADOW_RUNNER_BOOTED')  # @(): one match must stay an array (PS 5.1 PSCustomObject has no .Count)
    $refusals = @($lines | Where-Object { $_ -match 'SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED|old Python daemon' })
    # stack.err.log after h: a panic, the runtime's last words, or a child that did not end cleanly
    # (log_capture.rs Mirror — the copy outlives stack.log's rotation).
    $deaths = @($errLines | Where-Object {
        $_ -match "^thread '.*' panicked at |^fatal runtime error|^memory allocation of |has overflowed its stack" -or
        ($_.Contains('"event":"STOCKCTL_CHILD_EXITED"') -and $_.Contains('"clean":false')) })
    $b = $booted | Select-Object -Last 1
    $m2 = 'open stage services [{0}] · BOOTED {1}줄{2} · 거부 {3}줄 · 패닉·비정상 종료 {4}줄({5})' -f ($services -join ', '), $booted.Count,
        $(if ($b) { " (release {0}, config {1})" -f $b.release_identity, ("$($b.config_sha256)".Substring(0, [Math]::Min(12, "$($b.config_sha256)".Length))) } else { '' }),
        $refusals.Count, $deaths.Count, $errNote
    if ($deaths.Count -gt 0) { $m2 += ' — 첫 줄: ' + ("$($deaths[0])".Substring(0, [Math]::Min(160, "$($deaths[0])".Length))) }
    $hasRt = @($services | Where-Object { $_ -match '(?i)runtime' }).Count -gt 0
    $hasEx = @($services | Where-Object { $_ -match '(?i)execd' }).Count -gt 0
    $v2 = if ($hasRt -and $hasEx -and $booted.Count -eq 1 -and $refusals.Count -eq 0 -and $deaths.Count -eq 0) { $PASS }
        elseif (-not $sliceComplete -and $refusals.Count -eq 0 -and $deaths.Count -eq 0) { $UNKNOWN }
        else { $FAIL }
    Add-Row '2' '부팅 기록' $v2 $m2 'HOST_OPEN_STAGE runtime·execd · SHADOW_RUNNER_BOOTED 1줄 · 거부 패턴 0 · stack.err.log 패닉·비정상 종료 0'
}

# ── 3. 세대·패키지 ───────────────────────────────────────────────────────────

$stateFwd = $State.Replace('\', '/')
# execution.sqlite is execd's, in its own state\paper-execd once deploy step p moved it there (item A).
$gen = Invoke-PyJson (@'
import json, os, sqlite3
out = {}
for name in ("runtime.sqlite", "execution.sqlite"):
    path = "@@STATE@@/" + name
    if name == "execution.sqlite" and os.path.isfile("@@STATE@@/paper-execd/" + name):
        path = "@@STATE@@/paper-execd/" + name
    db = sqlite3.connect("file:" + path + "?mode=ro", uri=True)
    out[name] = db.execute("PRAGMA user_version").fetchone()[0]
    db.close()
print(json.dumps(out))
'@).Replace('@@STATE@@', $stateFwd)
$genRt = $null; $genEx = $null
if ($gen.Ok) { $genRt = $gen.Value.'runtime.sqlite'; $genEx = $gen.Value.'execution.sqlite' }
$plist = Invoke-Native (Join-Path $Bin 'stockctl.exe') @('packages', 'list', $stateFwd)
$pjson = $null; try { $pjson = ($plist.Text -split "`n" | Where-Object { $_ -match '^\s*\{' } | Select-Object -Last 1) | ConvertFrom-Json } catch { }
$members = @{}
# FIX-1025 C6(c): an older version held NO_NEW beside its strategy's ACTIVE member keeps its open
# lots on its own rules (`held: true` in packages list) - a version the revision keeps, not an extra member.
$held = @{}
if ($pjson -and $pjson.ok -and $pjson.active) {
    foreach ($mbr in $pjson.active.members) {
        if ($mbr.held) { $held[$mbr.strategy] = $mbr.state } else { $members[$mbr.strategy] = $mbr.state }
    }
}
$missing = @()
foreach ($a in $ExpectActive) { if ($members[$a] -ne 'ACTIVE') { $missing += "$a=$($members[$a])" } }
foreach ($r in $ExpectRetired) { if ($members[$r] -ne 'RETIRED') { $missing += "$r=$($members[$r])" } }
foreach ($h in $ExpectHeld) { if ($held[$h] -ne 'NO_NEW') { $missing += "$h=$($held[$h]) (NO_NEW 유지 기대)" } }
# A held version is NO_NEW or it is wrong; one the caller did not name is listed, not counted as extra.
foreach ($h in $held.Keys) { if ($held[$h] -ne 'NO_NEW') { $missing += "$h=$($held[$h]) (유지 버전은 NO_NEW)" } }
$keptList = @($held.Keys | Sort-Object | ForEach-Object { "$_=$($held[$_])" })
$extra = @($members.Keys | Where-Object { ($ExpectActive -notcontains $_) -and ($ExpectRetired -notcontains $_) } | ForEach-Object { "$_=$($members[$_])" })
$superseded = $null; $activated = $null
if (Test-Path -LiteralPath $deployLog) {
    $s = Select-String -LiteralPath $deployLog -Pattern 'supersede: (\d+) open candidate' | Select-Object -Last 1
    if ($s) { $superseded = $s.Matches[0].Groups[1].Value }
    $a = Select-String -LiteralPath $deployLog -Pattern 'activate: revision (\d+) -> (\d+)' | Select-Object -Last 1
    if ($a) { $activated = "$($a.Matches[0].Groups[1].Value)->$($a.Matches[0].Groups[2].Value)" }
}
$label = (Select-String -LiteralPath $Operator -Pattern '^corporate_action_revision\s*=\s*"(?<v>[^"]*)"' | Select-Object -First 1)
$labelValue = if ($label) { $label.Matches[0].Groups['v'].Value } else { '?' }
$preO = (-not $started) -and ($genRt -lt $ExpectRuntimeGen)
if ($preO) { $missing = @("(o 전 — packages list 는 세대 $ExpectRuntimeGen 에서만 읽는다)") }
$m3 = '세대 runtime {0} · execution {1} · packages list exit {2}{3} · 누락/틀림 [{4}] · 추가 [{5}] · 보유 lot 관리 옛 버전 [{9}] · supersede {6} · activate {7} · 원장 라벨 {8}' -f `
    $genRt, $genEx, $plist.Code, $(if ($pjson -and -not $pjson.ok) { " ($($pjson.reason))" } else { '' }), ($missing -join ', '), ($extra -join ', '),
    $(if ($superseded) { $superseded } else { '0(줄 없음)' }), $(if ($activated) { $activated } else { '-' }), $labelValue, ($keptList -join ', ')
# activate 줄은 필수, supersede 줄은 열린 후보가 없으면 찍히지 않는다 = 0건(33 2026-10-12).
$v3 = if (-not $gen.Ok) { $FAIL }
      elseif ($genRt -eq $ExpectRuntimeGen -and $genEx -eq $ExpectExecGen -and $plist.Code -eq 0 -and $missing.Count -eq 0 -and $activated) { if ($extra.Count -gt 0) { $UNKNOWN } else { $PASS } }
      elseif ($preO) { $DOWN }
      else { $FAIL }
Add-Row '3' '세대·패키지' $v3 $m3 ("runtime $ExpectRuntimeGen · execution $ExpectExecGen · ACTIVE: " + ($ExpectActive -join ', ') + ' · RETIRED: ' + ($ExpectRetired -join ', ') + ' · NO_NEW 유지: ' + ($ExpectHeld -join ', ') + ' · o 로그 activate 필수 · supersede 줄 없으면 0건(있으면 첫 부팅 뒤 수와 같아야)')

# ── 4. 모의 venue ────────────────────────────────────────────────────────────

$initTxt = Join-Path $Tmp "deploy-$Stamp\deploy-init.txt"
$warn = if (Test-Path -LiteralPath $initTxt) { @(Select-String -LiteralPath $initTxt -Pattern 'WARNING \[\[paper\]\]').Count } else { -1 }
$paperKey = if (Test-Path -LiteralPath $ShadowConfig) { @(Select-String -LiteralPath $ShadowConfig -Pattern '"paper"' -SimpleMatch).Count } else { -1 }
# Every declared venue from execd's status file (paper_venue_status.v1, rewritten at every broker read);
# the PAPER_VENUE_STATUS log line is written only when a status changes (FIX-1025 B1(a)), so it is no gauge here.
$venueFile = Join-Path $State 'paper-execd\paper_venue_status.json'
$venueDoc = Read-Json $venueFile
$venues = @(if ($venueDoc) { @($venueDoc.venues) | Where-Object { $_ } })
$acctFile = Join-Path $State 'paper_account_status.json'
$acct = Read-Json $acctFile
# T2.3: a DISABLED venue whose account still holds a lot lists it in manual_intervention
# (PAPER_HOLDINGS_UNPROTECTED): no protective sell can reach it - DISABLED PAPER_ENV_MISSING passes only when that list is empty.
function Venue-Ok($v) {
    $unprotected = @(@($v.manual_intervention) | Where-Object { $_ })
    if ($v.state -eq 'DISABLED' -and $v.reason_code -eq 'PAPER_ENV_MISSING' -and $unprotected.Count -eq 0) { return $true }
    return ($v.state -eq 'ENABLED' -and -not (@($v.degraded) -match 'NOT_READY'))
}
$venueText = if ($venues.Count) {
    ($venues | ForEach-Object {
        $unprotected = @(@($_.manual_intervention) | Where-Object { $_ })
        "{0} {1} {2} degraded=[{3}] 보호 없는 보유 {4}" -f $_.account_id, $_.state, $_.reason_code, (@($_.degraded) -join '; '),
            $(if ($unprotected.Count -gt 0) { '{0}건 [{1}]' -f $unprotected.Count, ($unprotected -join '; ') } else { '0' })
    }) -join ' / '
} elseif (Json-Unread $venueFile) { Json-Unread $venueFile } else { '상태 파일 없음' }
$m4 = 'deploy-init WARNING [[paper]] {0} · shadow_config "paper" {1} · venue {2} · 계좌 상태 파일 {3}' -f $warn, $paperKey, $venueText,
    $(if ($acct) { 'schema ' + $acct.schema } elseif (Json-Unread $acctFile) { Json-Unread $acctFile } else { '없음' })
$v4 = if ($warn -ne 2 -or $paperKey -lt 1) { $FAIL }
      elseif (-not $started) { $DOWN }
      elseif ($venues.Count -eq 0) { $UNKNOWN }
      elseif (@($venues | Where-Object { -not (Venue-Ok $_) }).Count -gt 0) { $FAIL }
      else { $PASS }
Add-Row '4' '모의 venue' $v4 $m4 'WARNING 2 · "paper" ≥1 · 계좌마다(국장·미장): 키 없으면 DISABLED PAPER_ENV_MISSING(설계) - 단 보호 없는 보유(PAPER_HOLDINGS_UNPROTECTED)가 0건일 때만 · 키 있으면 ENABLED, degraded 에 NOT_READY 없음 · 계좌 파일은 첫 틱 뒤'

# ── 5. 프로세스 ──────────────────────────────────────────────────────────────

$procs = Get-CimInstance Win32_Process
function Count-Proc([string]$Name) { @($procs | Where-Object { $_.Name -eq $Name }).Count }
$venvPy = @($procs | Where-Object { $_.Name -eq 'python.exe' -and $_.ExecutablePath -like ($RepoVenv + '\*') }).Count
$cargo = @($procs | Where-Object { @('cargo.exe', 'rustc.exe') -contains $_.Name }).Count
$m5 = 'stock-stream {0} · stock-broker-view {1} · stockctl {2} · stock-runtime {3} · stock-execd {4} · 저장소 .venv python {5} · cargo/rustc {6}' -f `
    (Count-Proc 'stock-stream.exe'), (Count-Proc 'stock-broker-view.exe'), (Count-Proc 'stockctl.exe'), (Count-Proc 'stock-runtime.exe'), (Count-Proc 'stock-execd.exe'), $venvPy, $cargo
$v5 = if ((Count-Proc 'stock-stream.exe') -ne 1 -or (Count-Proc 'stock-broker-view.exe') -ne 1 -or $venvPy -gt 0) { $FAIL }
      elseif ((Count-Proc 'stock-runtime.exe') -lt 1 -or (Count-Proc 'stock-execd.exe') -lt 1) { $DOWN }
      else { $PASS }
Add-Row '5' '프로세스' $v5 $m5 'stock-stream 1 · stock-broker-view 1 · 저장소 .venv python 0 (h 뒤 stockctl·runtime·execd 1)'

# ── 5b. 실거래(토스) 집행 ─────────────────────────────────────────────────────
# 정민님 2026-10-25: 토스 계좌의 국장·미장(KR-LIVE-1·US-LIVE-1)을 같은 사용자 실거래로 연결(deploy.toml live_same_principal).
# 실거래 집행(stock-execd-live.exe)은 stockctl 의 자식으로 뜨고(예약 작업 없음), 계좌마다 켜기 전에는 OFF 다.
# 읽는 것: shadow_config.json 의 live, state\live-execd\live_venue_status.json, 프로세스 수, 옛 실거래 예약 작업의 상태.
$shadowDoc = Read-Json $ShadowConfig
$liveDecl = @(if ($shadowDoc -and $shadowDoc.PSObject.Properties['live']) { @($shadowDoc.live) | Where-Object { $_ } })
$liveFile = Join-Path $State 'live-execd\live_venue_status.json'
$liveDoc = Read-Json $liveFile
$liveVenues = @(if ($liveDoc) { @($liveDoc.venues) | Where-Object { $_ } })
$liveTask = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Live execd' -ErrorAction SilentlyContinue
$liveTaskOn = $liveTask -and [string]$liveTask.State -ne 'Disabled'
$sameUser = @($liveDecl | Where-Object { $_.PSObject.Properties['same_principal'] -and $_.same_principal }).Count -gt 0
$liveText = if ($liveVenues.Count) {
    ($liveVenues | ForEach-Object {
        $caps = $_.caps
        $capText = if ($caps -and $null -ne $caps.per_order_raw) { '1회 상한 raw {0} · 하루 상한 raw {1}' -f $caps.per_order_raw, $caps.daily_raw }
                   elseif ($caps -and $caps.refused_code) { '상한 못 셈 ' + $caps.refused_code } else { '상한 없음' }
        $blockers = @(@($_.on_blockers) | Where-Object { $_ })
        $blockText = if ($blockers.Count) { '켜기 차단 ' + ($blockers -join ',') } else { '켜기 차단 없음' }
        '{0} {1} {2} 켜기 {3} · {4} · {5}' -f $_.account_id, $_.state, $_.reason_code, $_.approval, $blockText, $capText
    }) -join ' / '
} elseif (Json-Unread $liveFile) { Json-Unread $liveFile } else { '상태 파일 없음' }
$liveOn = @($liveVenues | Where-Object { [string]$_.approval -eq 'ON' }).Count
$m5b = '선언 {0}개{1} · stock-execd-live {2} · 예약 작업 {3} · 켜짐 {4}/{5} · {6}' -f $liveDecl.Count,
    $(if ($sameUser) { '(같은 사용자)' } else { '' }), (Count-Proc 'stock-execd-live.exe'),
    $(if ($liveTask) { [string]$liveTask.State } else { '없음' }), $liveOn, $liveVenues.Count, $liveText
$v5b = if ($liveDecl.Count -eq 0) { $PASS }
       elseif ($sameUser -and $liveTaskOn) { $FAIL }
       elseif (-not $started) { $DOWN }
       elseif ((Count-Proc 'stock-execd-live.exe') -ne 1) { $FAIL }
       elseif ($liveVenues.Count -eq 0) { $UNKNOWN }
       elseif (@($liveVenues | Where-Object { $_.state -ne 'ENABLED' }).Count -gt 0) { $FAIL }
       else { $PASS }
Add-Row '5b' '실거래(토스) 집행' $v5b $m5b '선언 없으면 합격 · 선언 있으면 h 뒤 stock-execd-live 1 · 같은 사용자면 옛 예약 작업 없음 또는 사용 안 함 · 계좌마다 ENABLED(켜기는 OFF 가 기본 — 설치 직후 켜짐 0, 켜기는 데스크에서 정민님이; 켜기 차단 = 켜기 전에 풀려야 할 조건) · DISABLED 면 그 사유 코드가 불합격 사유'

# ── 6·7·11 share sla.json ───────────────────────────────────────────────────

$slaPath = Join-Path $State 'health\sla.json'
$sla = Read-Json $slaPath
$slaUnread = Json-Unread $slaPath
function Stage([string]$Name) { if ($sla -and $sla.stages) { $sla.stages | Where-Object { $_.stage -eq $Name } | Select-Object -First 1 } }
$slaAt = $null
if ($sla -and $sla.generated_at_ns) { $slaAt = [DateTimeOffset]::FromUnixTimeMilliseconds([int64]($sla.generated_at_ns / 1000000)).LocalDateTime }
# sla_report.v4 or later (v5 adds stages[].max_ns - 33 SB-11); v3 is the release before STR-31's.
$slaVersion = if ($sla -and "$($sla.schema)" -match '^sla_report\.v(\d+)$') { [int]$Matches[1] } else { 0 }
$slaFresh = $sla -and $slaVersion -ge 4 -and ($null -eq $hAt -or ($slaAt -and $slaAt -gt $hAt))

# ── 6. 틱·지연 ───────────────────────────────────────────────────────────────

if (-not $started) {
    Add-Row '6' '틱·지연' $DOWN 'step h 전' 'refused 0 · 1초 넘는 단계가 매 틱 반복되지 않음'
} else {
    $ticks = @(Events 'SHADOW_RUNNER_TICK')
    $refused = @($ticks | Where-Object { $_.refused }).Count
    $slow = Events 'SHADOW_SLOW_STEP' | Group-Object stage | Sort-Object Count -Descending
    $slowText = ($slow | Select-Object -First 5 | ForEach-Object { '{0} {1}' -f $_.Name, $_.Count }) -join ', '
    $slowTick = ($slow | Where-Object { $_.Name -eq 'runner_tick' } | Select-Object -First 1).Count
    $tickObs = (Stage 'loop.runner_tick').observations
    $ratio = if ($slowFresh = ($slaFresh -and $tickObs -gt 0)) { [double]$slowTick / [double]$tickObs } else { $null }
    $m6 = 'TICK 줄 {0} · refused {1} · SLOW_STEP [{2}] · runner_tick SLOW/관측 {3}' -f $ticks.Count, $refused, $slowText,
        $(if ($null -ne $ratio) { '{0}/{1} = {2:P1}' -f $slowTick, $tickObs, $ratio } elseif ($slaUnread) { $slaUnread } else { '관측 수 없음(sla.json)' })
    $v6 = if ($refused -gt 0) { $FAIL } elseif ($null -eq $ratio) { $UNKNOWN } elseif ($ratio -ge 0.5) { $FAIL } else { $PASS }
    Add-Row '6' '틱·지연' $v6 $m6 'refused 0 · runner_tick 1초 넘는 줄이 틱의 절반 미만(매 틱 반복 아님 — 이 스크립트의 기준)'
}

# ── 7. SLA ───────────────────────────────────────────────────────────────────

if (-not $sla -and $slaUnread) {
    Add-Row '7' 'SLA' $(if ($started) { $UNKNOWN } else { $DOWN }) $slaUnread 'sla_report.v4 이상 · samples ≥ 1 · FAIL 행은 그대로 보고 · NOT_MEASURED 는 gap 있음 · 파일이 있는데 못 읽으면 미확인(원인)'
} elseif (-not $sla) {
    Add-Row '7' 'SLA' $(if ($started) { $FAIL } else { $DOWN }) 'sla.json 없음' 'sla_report.v4 이상 · samples ≥ 1 · FAIL 행은 그대로 보고 · NOT_MEASURED 는 gap 있음'
} else {
    $fails = @($sla.verdicts | Where-Object { $_.status -eq 'FAIL' } | ForEach-Object { '{0}={1}/{2}' -f $_.metric, $_.observed, $_.budget })
    $noGap = @($sla.verdicts | Where-Object { $_.status -eq 'NOT_MEASURED' -and -not $_.gap }).Count
    $m7 = '{0} samples {1} · 쓴 때 {2:MM-dd HH:mm:ss} · FAIL [{3}] · gap 없는 NOT_MEASURED {4}' -f $sla.schema, $sla.samples, $slaAt, ($fails -join ', '), $noGap
    $v7 = if (-not $slaFresh) { if ($started) { $UNKNOWN } else { $DOWN } }
          elseif ($sla.samples -lt 1 -or $noGap -gt 0) { $FAIL }
          else { $PASS }
    Add-Row '7' 'SLA' $v7 $m7 'sla_report.v4 이상(h 뒤 새 표본, v5 = stages 에 max_ns) · samples ≥ 1 · FAIL 행은 그대로 적어 보고 · NOT_MEASURED 는 gap 이름'
}

# ── 8. 데이터 판정 ───────────────────────────────────────────────────────────

# The day's records (runtime generation 29, FIX-1025 B6): each market's newest session of A/B candidate rows and
# C/D names, and the entry grounds written in the last $EntryMinutes minutes. The no-trade ledger is gone (B7).
$nt = Invoke-PyJson (@'
import json, sqlite3, time
db = sqlite3.connect("file:@@STATE@@/runtime.sqlite?mode=ro", uri=True)
since = time.time_ns() - @@MIN@@ * 60 * 10**9
out = {}
for market, session in db.execute("SELECT market, max(session) FROM candidate_day GROUP BY 1").fetchall():
    grades = dict(db.execute("SELECT grade, count(*) FROM candidate_day WHERE market = ? AND session = ? GROUP BY 1",
                             (market, session)).fetchall())
    out[market] = {"session": session, "A": grades.get("A", 0), "B": grades.get("B", 0)}
for market, session, grade, n in db.execute(
        "SELECT n.market, n.session, n.grade, json_array_length(n.symbols_json) FROM candidate_day_names n "
        "WHERE n.session = (SELECT max(session) FROM candidate_day_names m WHERE m.market = n.market)").fetchall():
    row = out.setdefault(market, {"session": session})
    if row.get("session") == session:
        row[grade] = n
entries = dict(db.execute("SELECT market, count(*) FROM lot_note WHERE kind = 'ENTRY' AND at_ns > ? GROUP BY 1",
                          (since,)).fetchall())
db.close()
print(json.dumps({"markets": out, "entries": entries}))
'@).Replace('@@STATE@@', $stateFwd).Replace('@@MIN@@', "$EntryMinutes")
if (-not $nt.Ok) {
    Add-Row '8' '후보·진입 기록' $FAIL ('조회 실패: ' + $nt.Error) "시장별 그날 A·B 후보 행 · C·D 이름 · 최근 $EntryMinutes 분 진입 근거"
} else {
    $parts = foreach ($market in 'KR', 'US') {
        $r = $nt.Value.markets.$market
        $e = $nt.Value.entries.$market
        if ($r) { '{0} {1} A {2} · B {3} · C {4} · D {5} · 진입 {6}' -f $market, $r.session, [int]$r.A, [int]$r.B, [int]$r.C, [int]$r.D, [int]$e }
        else { '{0} 후보 기록 없음 · 진입 {1}' -f $market, [int]$e }
    }
    $m8 = ($parts -join ' / ') + " (진입 = 최근 $EntryMinutes 분)"
    Add-Row '8' '후보·진입 기록' $(if ($started) { $UNKNOWN } else { $DOWN }) $m8 '사람이 읽는다: 장전 배치 뒤 시장마다 그날 A·B 행이 있어야 함 · 장 밖이면 진입 0 이 정상'
}

# ── 9. 입력 작업 ─────────────────────────────────────────────────────────────

$taskNames = @('STOCK Data symbol_features kr_status_hot', 'STOCK Data runner_inputs disclosures_kr', 'STOCK Data runner_inputs disclosures_us')
$tParts = @(); $tDisabled = 0; $tBad = 0; $tWarn = 0
foreach ($name in $taskNames) {
    $t = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $name -ErrorAction SilentlyContinue
    if (-not $t) { $tParts += "$name 없음"; $tBad++; continue }
    $i = $t | Get-ScheduledTaskInfo
    if ("$($t.State)" -eq 'Disabled') { $tDisabled++ }
    $res = [int64]$i.LastTaskResult
    # 4 = 일부만 씀(경고, 46 2026-10-13) — 실패로 세지 않는다. 사유는 그 작업 로그(작업마다 4 의 뜻이 다름: 계약 공백).
    $note = ''
    if ($res -eq 4) { $tWarn++; $note = ' 일부만 씀(경고 — 사유는 작업 로그)' }
    elseif (@(0, 267011, 267009) -notcontains $res) { $tBad++ }
    $tParts += '{0}: {1} result {2}{3} next {4:MM-dd HH:mm}' -f ($name -replace '^STOCK Data ', ''), $t.State, $res, $note, $i.NextRunTime
}
$v9 = if ($tBad -gt 0) { $FAIL } elseif ($tDisabled -gt 0) { if ($started) { $FAIL } else { $DOWN } } elseif ($tWarn -gt 0) { $UNKNOWN } else { $PASS }
Add-Row '9' '입력 작업' $v9 ($tParts -join ' · ') 'Ready/Running(m 전에는 Disabled) · result 0, 아직 안 돌았으면 267011 과 next · 4 = 일부만 씀(경고 = 미확인)'

# ── 10. 데스크 ───────────────────────────────────────────────────────────────

$d1 = try { Invoke-WebRequest -UseBasicParsing -Uri "$DeskUrl/api/v1/health" -TimeoutSec 15 } catch { $null }
$g = try { Invoke-RestMethod -Uri "$DeskUrl/api/v1/runtime/gates?market=KR" -TimeoutSec 20 } catch { $null }
$m10 = 'health {0} · gates {1} preview {2}{3}' -f $(if ($d1) { $d1.StatusCode } else { '응답 없음' }), $(if ($g) { $g.schema } else { '응답 없음' }),
    $(if ($g -and $g.preview) { 'items ' + @($g.preview.items).Count } else { 'null' }), $(if ($g -and $g.blank_reason) { " ($($g.blank_reason))" } else { '' })
$v10 = if (-not $d1 -or -not $g -or $g.schema -ne 'ui.runtime_gates.v1') { $FAIL } elseif (-not $started) { $DOWN } elseif (-not $g.preview) { $UNKNOWN } else { $PASS }
Add-Row '10' '데스크' $v10 $m10 'health 200 · ui.runtime_gates.v1 의 preview(첫 미리보기 뒤) · 화면 ①~⑧ 은 사람이 본다'

# ── 11. 게이트 미리보기 비용과 스위치 ────────────────────────────────────────

$opText = if (Test-Path -LiteralPath $Operator) { [IO.File]::ReadAllText($Operator) } else { '' }
$runnerTable = [regex]::Match($opText, '(?ms)^\[runner\]\s*$(?<body>.*?)(?=^\[|\z)')
$opSwitch = if ($runnerTable.Success -and $runnerTable.Groups['body'].Value -match '(?m)^\s*gate_preview_every_s\s*=\s*(-?\d+)') { [int]$Matches[1] } else { $null }
$sc = Read-Json $ShadowConfig
$scUnread = Json-Unread $ShadowConfig
$scSwitch = $null
if ($sc -and $sc.runner -and ($sc.runner.PSObject.Properties.Name -contains 'gate_preview_every_s')) { $scSwitch = $sc.runner.gate_preview_every_s }
$sameSwitch = ("$opSwitch" -eq "$scSwitch")
$effective = if ($null -eq $scSwitch) { '15(기본)' } elseif ($scSwitch -eq 0) { '0(끔)' } else { "$scSwitch" }
$pv = Stage 'tick.preview'; $cm = Stage 'tick.commit'; $lt = Stage 'loop.runner_tick'
$reaction = if ($sla) { $sla.verdicts | Where-Object { $_.metric -eq 'REACTION_P95_NS' } | Select-Object -First 1 } else { $null }
$ms = { param($ns) if ($null -eq $ns) { '-' } else { '{0:N1}' -f ($ns / 1e6) } }
$hasMax = $pv -and ($pv.PSObject.Properties.Name -contains 'max_ns')
$tailNs = if ($hasMax) { $pv.max_ns } elseif ($pv) { $pv.p99_ns } else { $null }
$tailName = if ($hasMax) { 'max' } else { 'p99' }
$m11 = 'tick.preview n={0} p95 {1} ms p99 {2} ms max {9} ms · tick.commit p95 {3} ms · loop.runner_tick p99 {4} ms · REACTION p95 {5} ms · 스위치 deploy.toml {6} / shadow_config {7} → {8}' -f `
    $(if ($pv) { $pv.observations } else { 0 }), (& $ms $pv.p95_ns), (& $ms $pv.p99_ns), (& $ms $cm.p95_ns), (& $ms $lt.p99_ns),
    $(if ($reaction) { & $ms $reaction.observed } else { '-' }), $(if ($null -eq $opSwitch) { '없음' } else { $opSwitch }), $(if ($null -eq $scSwitch) { '없음' } else { $scSwitch }), $effective,
    $(if ($hasMax) { '{0} ({1} ns, 칸 상한)' -f (& $ms $pv.max_ns), $pv.max_ns } else { '-(v4)' })
# A shadow_config.json that is there and does not read states no switch: UNKNOWN with its cause, never
# the default 15 nor "the same as deploy.toml".
if ($scUnread) { $m11 += ' · ' + $scUnread }
$v11 = if (-not $started) { $DOWN }
       elseif ($scUnread) { $UNKNOWN }
       elseif (-not $sameSwitch) { $FAIL }
       elseif (-not $slaFresh -or -not $pv) { if ($scSwitch -eq 0) { $PASS } else { $UNKNOWN } }
       elseif ($pv.p95_ns -gt 250000000 -or $tailNs -gt 1000000000) { $FAIL }
       else { $PASS }
if (-not $started -and -not $sameSwitch) { $m11 += ' · 지금 다른 것은 정상: step o 의 deploy init 이 deploy.toml 로 shadow_config.json 을 다시 쓴다' }
Add-Row '11' '게이트 미리보기' $v11 $m11 'p95 ≤ 250 ms · 최대 ≤ 1 s(v5 의 max_ns, v4 면 p99 — 넘으면 끈다, §5.4-11; max_ns 는 칸 상한이라 실제보다 1/16 미만 크다: 1,006,632,959 ns 면 실제 0.973~1.0 s 일 수 있음, 판정은 끄는 쪽으로만 틀린다) · h 뒤 두 파일의 스위치가 같다(0 이면 미리보기 없음 = 합격)'

# ── 12. 호스트 ───────────────────────────────────────────────────────────────

$counters = try { (Get-Counter '\Memory\Pool Nonpaged Bytes', '\Memory\Available MBytes' -ErrorAction Stop).CounterSamples } catch { $null }
$nonpaged = if ($counters) { ($counters | Where-Object { $_.Path -like '*nonpaged*' } | Select-Object -First 1).CookedValue } else { $null }
$avail = if ($counters) { ($counters | Where-Object { $_.Path -like '*available mbytes*' } | Select-Object -First 1).CookedValue } else { $null }
$m12 = 'nonpaged {0} GB · 여유 {1} MB' -f $(if ($null -ne $nonpaged) { '{0:N2}' -f ($nonpaged / 1GB) } else { '?' }), $(if ($null -ne $avail) { '{0:N0}' -f $avail } else { '?' })
$v12 = if ($null -eq $avail) { $UNKNOWN } elseif ($avail -ge 3072) { $PASS } else { $FAIL }
Add-Row '12' '호스트' $v12 $m12 '여유 ≥ 3 GB · nonpaged 는 h 직후·+30분·+60분 세 번 적는다(§3.8)'

# ── 13. 공시 폴 KR (46 2026-10-12: 단계 m 에서 켜짐 → 실행 exit 0 → lake events 에 dart_list_poll 행) ──
# 데이터 작업은 저장소에서 돈다(data-job.cmd: cwd = 저장소, data/state · data/lake/canonical).
# 폴은 hot_demand 의 보유·대기 종목만 남긴다 — 대상이 0이면 DART 를 부르지 않고 0행으로 끝난다(설계).

$pollTask = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName 'STOCK Data runner_inputs disclosures_kr' -ErrorAction SilentlyContinue
$pollInfo = if ($pollTask) { $pollTask | Get-ScheduledTaskInfo } else { $null }
$sinceUtc = if ($hAt) { $hAt.ToUniversalTime() } else { (Get-Date).Date.ToUniversalTime() }
$pollRuns = @(); $pollNote = $null
foreach ($day in @((Get-Date).ToUniversalTime().AddDays(-1), (Get-Date).ToUniversalTime())) {
    $f = Join-Path $RepoData ('state\logs\runner_inputs\{0:yyyy-MM-dd}.log' -f $day)
    if (-not (Test-Path -LiteralPath $f)) { continue }
    foreach ($ln in (Get-Content -LiteralPath $f -Encoding UTF8)) {
        if ($ln -notmatch '^(?<t>\S+Z) \[runner_inputs\] disclosures_kr: (?<rest>.*)$') { continue }
        $t = [datetime]::Parse($Matches['t'], $null, [Globalization.DateTimeStyles]::AdjustToUniversal)
        if ($t -lt $sinceUtc) { continue }
        $rest = $Matches['rest']
        if ($rest -match '^collector exit=(?<c>\S+)') { $pollRuns += $Matches['c'] }
        elseif ($rest -notmatch '^names from file') { $pollNote = $rest }
    }
}
$ledgerPath = Join-Path $RepoData ('state\disclosure_poll\KR_{0:yyyy-MM-dd}.json' -f (Get-Date))
$ledger = Read-Json $ledgerPath
$ledgerUnread = Json-Unread $ledgerPath
$sinceNs = if ($hAt) { [int64]([DateTimeOffset]$hAt).ToUnixTimeMilliseconds() * 1000000 } else { 0 }
$pollLake = Invoke-PyJson (@'
import glob, json, os
import pyarrow.parquet as pq
base = "@@LAKE@@/events/market=KR/source=dart_list_poll"
out = {"exists": os.path.isdir(base), "rows": 0, "after_h": 0, "max_avail_ns": 0}
for cur in glob.glob(base + "/period=*/CURRENT"):
    gen = open(cur).read().strip()
    for f in glob.glob(os.path.dirname(cur) + "/gen-" + gen + "/**/*.parquet", recursive=True):
        vals = [v for v in pq.ParquetFile(f).read(columns=["available_at_ns"]).column(0).to_pylist() if v is not None]
        out["rows"] += len(vals)
        out["after_h"] += sum(1 for v in vals if v >= @@SINCE@@)
        out["max_avail_ns"] = max([out["max_avail_ns"]] + vals)
print(json.dumps(out))
'@).Replace('@@LAKE@@', (Join-Path $RepoData 'lake\canonical').Replace('\', '/')).Replace('@@SINCE@@', "$sinceNs")
$lakeText = if (-not $pollLake.Ok) { '읽기 실패: ' + $pollLake.Error }
            elseif (-not $pollLake.Value.exists) { '파티션 없음' }
            else {
                '{0}행(h 뒤 {1}) · 최신 관측 {2}' -f $pollLake.Value.rows, $pollLake.Value.after_h,
                    $(if ($pollLake.Value.max_avail_ns -gt 0) { '{0:MM-dd HH:mm}' -f [DateTimeOffset]::FromUnixTimeMilliseconds([int64]($pollLake.Value.max_avail_ns / 1000000)).LocalDateTime } else { '-' })
            }
$m13 = '작업 {0} result {1} next {2} · h 뒤 실행 {3}회 exit [{4}] · 마지막 요약 {5} · 오늘 DART 호출 {6} · lake dart_list_poll {7}' -f `
    $(if ($pollTask) { $pollTask.State } else { '없음' }), $(if ($pollInfo) { [int64]$pollInfo.LastTaskResult } else { '-' }),
    $(if ($pollInfo -and $pollInfo.NextRunTime) { '{0:MM-dd HH:mm}' -f $pollInfo.NextRunTime } else { '-' }),
    $pollRuns.Count, ($pollRuns -join ','), $(if ($pollNote) { $pollNote.Substring(0, [Math]::Min(120, $pollNote.Length)) } else { '-' }),
    $(if ($ledger) { $ledger.calls } elseif ($ledgerUnread) { $ledgerUnread } else { '0(원장 없음)' }), $lakeText
$v13 = if (-not $pollTask) { $FAIL }
       elseif ("$($pollTask.State)" -eq 'Disabled') { if ($started) { $FAIL } else { $DOWN } }
       elseif (@($pollRuns | Where-Object { $_ -ne '0' -and $_ -ne '4' }).Count -gt 0) { $FAIL }   # 4 = 일부만 씀(경고) — 아래에서 미확인
       elseif (@($pollRuns | Where-Object { $_ -eq '4' }).Count -gt 0) { $UNKNOWN }
       elseif ($pollRuns.Count -eq 0) { $UNKNOWN }
       elseif ($pollLake.Ok -and $pollLake.Value.after_h -gt 0) { $PASS }
       else { $UNKNOWN }
Add-Row '13' '공시 폴 KR' $v13 $m13 'h 뒤 Ready/Running · 실행마다 exit 0 · lake events KR source=dart_list_poll 에 h 뒤 행. 실행 0회면 미확인. 대상 0이면 DART 호출 없이 0행이라(설계) 행이 없으면 미확인 — 오늘 호출 수로 구분'

# ── 14. 분봉 백필 (46 2026-10-13: SB-43b 원주가 대조 거부 = exit 4 를 실패와 구분) ─────────
# scripts/ops/backfill_minute_bars.py 는 1회성 작업으로 돈다(데이터 작업 목록 밖). 시장마다 최근 24시간 안의 마지막 로그
# <data>\state\logs\backfill_minute\<M>-<날짜>.log 의 마지막 'done exit=N {요약}' 줄을 읽는다. exit 4 = 부분(EXIT_PARTIAL)이라
# 기준 불일치만으로 4 가 났는지는 요약(basis_mismatch 수와 그 밖의 부분 사유 수)으로 가린다.

$bfDir = Join-Path $RepoData 'state\logs\backfill_minute'
$bfParts = @(); $bfBad = 0; $bfRefused = 0; $bfSeen = 0
foreach ($m in @('KR', 'US')) {
    $f = Get-ChildItem -LiteralPath $bfDir -Filter "$m-*.log" -ErrorAction SilentlyContinue |
        Where-Object { $_.LastWriteTime -gt (Get-Date).AddHours(-24) } | Sort-Object LastWriteTime | Select-Object -Last 1
    if (-not $f) { $bfParts += "$m 최근 24시간 실행 없음"; continue }
    $done = Select-String -LiteralPath $f.FullName -Pattern '\[backfill_minute\] done exit=(\d+) (\{.*\})\s*$' -Encoding UTF8 | Select-Object -Last 1
    if (-not $done) { $bfParts += "$m $($f.Name) 끝 줄 없음(실행 중이거나 중단)"; continue }
    $bfSeen++
    $code = [int]$done.Matches[0].Groups[1].Value
    $sum = $null; try { $sum = $done.Matches[0].Groups[2].Value | ConvertFrom-Json } catch { }
    $bm = if ($sum -and $null -ne $sum.basis_mismatch) { [int]$sum.basis_mismatch } else { 0 }
    $other = 0
    if ($sum) {
        # recheck_missed (T4.6): a deferred day nobody judged by its recheck instant - one of the exit-4 causes.
        foreach ($k in @('incomplete', 'incomplete_extended', 'empty', 'recheck_missed')) { if ($null -ne $sum.$k) { $other += [int]$sum.$k } }
        if ($sum.left) { $other += @($sum.left).Count }
        if ($sum.unsupported) { $other += @($sum.unsupported).Count }
    }
    $first = if ($sum -and $sum.basis_mismatch_first) { ' (' + ((@($sum.basis_mismatch_first) | Select-Object -First 2) -join '; ') + ')' } else { '' }
    # exit 4 = EXIT_PARTIAL(일부만 씀) — 실패가 아니라 경고. 사유는 요약 JSON 에서 읽고, 못 읽으면 계약 공백으로 적는다(46 정정 2026-10-13).
    $what = if ($code -eq 0) { '정상' }
            elseif ($code -eq 4 -and $sum) {
                $bfRefused++
                $why = @()
                if ($bm -gt 0) { $why += "기준 불일치 $bm 건 — 쓰지 않음$first" }
                if ($other -gt 0) { $why += "그 밖 일부 결손 $other 건(incomplete·empty·left·unsupported·recheck_missed)" }
                '일부만 씀(경고) — ' + $(if ($why) { $why -join ' · ' } else { '사유 수 0(요약 확인)' })
            }
            elseif ($code -eq 4) { $bfRefused++; '일부만 씀(경고) — 사유는 작업 로그(요약 JSON 판독 불가: backend contract gap)' }
            else { $bfBad++; '실패' }
    $bfParts += "$m exit $code $what · $($f.Name)"
}
$v14 = if ($bfBad -gt 0) { $FAIL } elseif ($bfSeen -eq 0 -or $bfRefused -gt 0) { $UNKNOWN } else { $PASS }
Add-Row '14' '분봉 백필' $v14 ($bfParts -join ' · ') 'exit 0 = 합격 · exit 4 = 일부만 씀(경고 = 미확인, 사유는 요약의 basis_mismatch·incomplete 등 — 기준 불일치 종목·날은 쓰지 않음, 보정은 repair_minute_basis.py) · exit 2·3 = 불합격 · 실행 없음 = 미확인'

# ── 15. what the last drain left working (SB-48 3(a), 33 2026-10-13) ────────
# execd_drain_left.json (execd_drain_left.v1): a drain leaves working sells and, past its 60 s window,
# unanswered cancels at the broker; the next execd boot writes how many of them its book took back.
# Safety audit 7 follow-ups (lead 2026-10-15): orders left working BY DESIGN that the next boot adopted
# whole pass, as before. FAIL on DRAIN_BACKUP_RESTORE_TIMEOUT:n or any backup stop not placed again
# (backup_restore_pending), any CANCEL_TIMEOUT_60S / PROTECTION_GAP entry, or orders the next boot did not
# adopt - even with no order listed for the first two. Not adopted yet with the runner down = DOWN; the
# orders unread (DRAIN_LEFT_READ_FAILED) = UNKNOWN.
$dlPath = Join-Path $State 'execd_drain_left.json'
$dl = Read-Json $dlPath
$dlUnreadFile = Json-Unread $dlPath
# No file = no drain left anything (not applicable); a file that is there and does not read says
# nothing of what was left - UNKNOWN with its cause, never a pass (G3 8th A-1 F-D, AGENTS §3).
if ($null -eq $dl -and $dlUnreadFile) { $v15 = $UNKNOWN; $m15 = "$dlUnreadFile - 남긴 주문을 읽지 못함 - 증권사 화면에서 확인" }
elseif ($null -eq $dl) { $v15 = $PASS; $m15 = '파일 없음(해당 없음)' }
else {
    $dlLeft = @(); if ($dl.orders) { $dlLeft = @($dl.orders) }
    $dlRestore = @(); if ($dl.backup_restore_pending) { $dlRestore = @($dl.backup_restore_pending) }
    $dlGaps = @($dlLeft | Where-Object { $_.protection_gap -or $_.reason -eq 'CANCEL_TIMEOUT_60S' }).Count
    $dlResult = [string]$dl.result
    $dlBad = @(); $dlNote = @()
    if ($dlRestore.Count -gt 0 -or $dlResult -match 'DRAIN_BACKUP_RESTORE_TIMEOUT') {
        $dlSyms = @(foreach ($r in $dlRestore) {
            $lots = (@($r.lots) | Where-Object { $_ } | ForEach-Object { "$($_.lot_key) $($_.qty)주 손절 $($_.stop)" }) -join ', '
            "$($r.account_id) $($r.symbol)" + $(if ($lots) { "($lots)" } else { '' })
        })
        $dlNamed = if ($dlSyms.Count -gt 0) { $dlSyms -join ' / ' } else { '(파일에 종목 목록 없음 - 결과 줄만)' }
        $dlBad += "예비 손절을 다시 못 건 종목 $dlNamed - 증권사 화면에서 확인"
    }
    if ($dlGaps -gt 0) { $dlBad += "취소 시한을 넘긴 주문·보호 공백 $($dlGaps)건(CANCEL_TIMEOUT_60S/PROTECTION_GAP) - 증권사 화면에서 확인" }
    $dlDown = $false
    if ($dlLeft.Count -gt 0) {
        if ($null -eq $dl.adoption) {
            if ($started) { $dlBad += '다음 부팅의 인수 기록 없음(DRAIN_LEFT_ADOPTED 없음)' }
            else { $dlDown = $true; $dlNote += '다음 부팅의 인수 기록 없음(DRAIN_LEFT_ADOPTED 없음)' }
        } else {
            $an = [int]$dl.adoption.adopted; $am = [int]$dl.adoption.listed
            if ($an -lt $am) { $dlBad += "DRAIN_LEFT_ADOPTED:$an/$am · 장부에 없는 주문 $($am - $an)개 - 증권사 화면에서 확인" }
            else { $dlNote += "DRAIN_LEFT_ADOPTED:$an/$am" }
        }
    }
    $dlUnread = $dlResult.StartsWith('DRAIN_LEFT_READ_FAILED')
    if ($dlUnread) { $dlNote += '남긴 주문을 읽지 못함 - 증권사 화면에서 확인' }
    $v15 = if ($dlBad.Count -gt 0) { $FAIL } elseif ($dlDown) { $DOWN } elseif ($dlUnread) { $UNKNOWN } else { $PASS }
    $m15 = if ($dlBad.Count -gt 0) { (@("$dlResult") + $dlBad + $dlNote) -join ' · ' }
           elseif ($dlLeft.Count -eq 0 -and -not $dlUnread) { "$dlResult - 남긴 주문 없음" }
           else { (@($dlNote) + "$dlResult") -join ' · ' }
}
Add-Row '15' '정지 때 남긴 주문' $v15 $m15 '파일 없음 = 해당 없음 · 파일이 있는데 못 읽으면 미확인(원인) · 설계대로 남긴 주문은 다음 부팅의 DRAIN_LEFT_ADOPTED n == m 이면 합격(살려 둔 주문 = 이어받은 주문), n < m 이면 불합격(남은 수를 적는다), 러너가 아직 안 떠 인수 기록이 없으면 미기동 · DRAIN_BACKUP_RESTORE_TIMEOUT:n(예비 손절을 다시 못 건 종목)이나 CANCEL_TIMEOUT_60S/PROTECTION_GAP 항목이 하나라도 있으면 남긴 주문이 없어도 불합격 · 남긴 주문을 읽지 못함(DRAIN_LEFT_READ_FAILED) = 미확인'

# ── output ───────────────────────────────────────────────────────────────────

$now = Get-Date
"Shadow 첫 1시간 점검 · 스탬프 $Stamp · {0:yyyy-MM-dd HH:mm:ss} · 러너 {1}" -f $now, $(if ($started) { "h 뒤($hAt)" } else { '미기동' })
function To-Markdown($Rows) {
    $cell = { param($v) ("$v" -replace '\|', '/' -replace "`r?`n", ' ') }
    $out = @('| 번호 | 확인 | 판정 | 실측 | 기대 |', '|---|---|---|---|---|')
    foreach ($r in $Rows) { $out += '| {0} | {1} | {2} | {3} | {4} |' -f (& $cell $r.'번호'), (& $cell $r.'확인'), (& $cell $r.'판정'), (& $cell $r.'실측'), (& $cell $r.'기대') }
    $out -join "`n"
}
$table = To-Markdown $rows
$table
$summary = $rows | Group-Object '판정' | ForEach-Object { '{0} {1}' -f $_.Name, $_.Count }
'요약: ' + ($summary -join ' · ')
if (-not $NoSave) {
    try {
        New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
        $base = Join-Path $OutDir ('shadow-first-hour-{0}-{1:yyyyMMdd-HHmmss}' -f $Stamp, $now)
        $rows | ConvertTo-Json -Depth 3 | Set-Content -LiteralPath "$base.json" -Encoding UTF8
        $table | Set-Content -LiteralPath "$base.md" -Encoding UTF8
        "사본: $base.json"
    } catch { "사본 저장 실패: $($_.Exception.Message)" }
}
if (@($rows | Where-Object { $_.'판정' -eq $FAIL }).Count -gt 0) { exit 1 } else { exit 0 }
