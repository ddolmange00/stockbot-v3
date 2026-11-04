<#
.SYNOPSIS
  설치 20261104b 뒤 점검 — aibrain/state/INSTALL-20261104b.md '확인할 것' · 알려진 문제 표(#3·#4·#5·#6·#7·#8·#9·#12·#13·#14·#15)를
  명령 하나로. 기본은 읽기 전용(로그 grep · 프로세스 메모리). -MergerReread 를 줄 때만 현금 합병 소급 판독(순서 4번)을 돌린다.

.DESCRIPTION
  -Phase 로 시점을 고른다(기본 all = 지금 볼 수 있는 것 전부).
    boot    설치 직후: 부팅 시간(daily facts … built in · SHADOW_SEED_DONE drain_parts_ms) · serve 메모리 · 느린 API(SLOW_PARTS)
    merger  -MergerReread 와 함께: merger_reread_us dry-run → 반영. 300 s US 폴과 같은 잠금이라 'skip — another run holds the lock'
            이면 30초 뒤 다시(최대 -Retries 번). -MergerReread 없으면 dry-run 만.
    us      23:30 미장 첫 틱 뒤: SHADOW_EXECD_TICK submissions · PREFLIGHT_UNOBSERVED 원문 · 259960 거부 원문(#3)
    kr      국장 첫 공시 폴 뒤: D/D004 kept 수(#6) · KR_CASH_MERGER_UNJUDGED(#7)
    legs    11-05 세션 뒤: MNST · IBM 다리 LADDER_REARM(#9) · 미장 새 판 로트 종가 판정(#8, X_CONFIRM_NOT_READY · x_line)
  판정 = 합격 · 확인 필요 · 미확인(로그에 아직 없음). 마지막에 표로 낸다. 쓰는 파일 없음(-Out 을 주면 그 경로에 md 한 벌).

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\install_20261104b_checks.ps1 -Phase boot
  powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\install_20261104b_checks.ps1 -Phase merger -MergerReread
#>
param(
    [ValidateSet('all', 'boot', 'merger', 'us', 'kr', 'legs')]
    [string]$Phase = 'all',
    [switch]$MergerReread,
    [int]$Retries = 10,
    [string]$Logs = 'C:\stock\logs',
    [string]$Bin = 'C:\stock\bin',
    [string]$State = 'C:\stock\state',
    [string]$UsSince = '2026-01-01',
    [string]$Stamp = '20261104b',
    [string]$Out = '',
    [string[]]$DeskLogDirs = @('C:\stock\data\state\logs\desk', 'C:\Users\ddolm\orca\stockbot-v3\data\state\logs\desk')
)
$ErrorActionPreference = 'Stop'
$rows = New-Object System.Collections.Generic.List[object]
function Row([string]$item, [string]$verdict, [string]$seen) {
    $rows.Add([pscustomobject]@{ 항목 = $item; 판정 = $verdict; 실측 = $seen })
}
function Lines([string[]]$names, [string]$pattern, [int]$max = 20) {
    $hit = @()
    foreach ($n in $names) {
        $files = Get-ChildItem -Path $Logs -Filter $n -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime
        foreach ($f in $files) {
            $hit += Select-String -Path $f.FullName -Pattern $pattern -Encoding UTF8 -ErrorAction SilentlyContinue |
                ForEach-Object { $_.Line }
        }
    }
    return @($hit | Select-Object -Last $max)
}
function Cut([string]$s, [int]$n = 220) { if ($null -eq $s) { return '' }; if ($s.Length -le $n) { return $s }; return $s.Substring(0, $n) + ' …' }
$stack = @('stack.log', 'stack.log.*')
$serve = @('desk-serve*.log', 'desk-serve*.log.*', 'stack.log', 'stack.log.*')
$all = $Phase -eq 'all'

if ($all -or $Phase -eq 'boot') {
    $deploy = Join-Path $Logs "deploy-$Stamp.log"
    if (Test-Path $deploy) {
        $tail = (Get-Content $deploy -Tail 5 -Encoding UTF8) -join ' | '
        Row '설치 로그' '확인 필요' (Cut $tail)
    } else { Row '설치 로그' '미확인' "$deploy 없음 — 설치가 아직 안 돌았음" }
    $facts = Lines $serve 'daily facts .* built in' 4
    if ($facts.Count) { Row '#14 부팅 일봉 장부(daily facts … built in)' '확인 필요' (Cut ($facts -join ' | ')) }
    else { Row '#14 부팅 일봉 장부(daily facts … built in)' '미확인' '줄 없음' }
    $seed = Lines $stack 'SHADOW_SEED_DONE' 2
    if ($seed.Count) {
        $last = $seed[-1]
        $m = [regex]::Match($last, '"?drain_parts_ms"?\s*[:=]\s*(\{[^}]*\})')
        Row '#13 부팅 seed(SHADOW_SEED_DONE drain_parts_ms)' '확인 필요' (Cut ($(if ($m.Success) { "drain_parts_ms $($m.Groups[1].Value)" } else { $last })))
    } else { Row '#13 부팅 seed(SHADOW_SEED_DONE)' '미확인' '줄 없음 — 러너 부팅 전' }
    $procs = Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -match '^stock' } |
        Sort-Object WorkingSet64 -Descending | Select-Object -First 6
    if ($procs) {
        Row '#14 stock* 프로세스 메모리(MB)' '확인 필요' (($procs | ForEach-Object { "$($_.ProcessName) $([math]::Round($_.WorkingSet64 / 1MB))" }) -join ' · ')
    } else { Row '#14 stock* 프로세스 메모리' '미확인' '프로세스 없음' }
    $ra = Get-Process -Name 'rust-analyzer' -ErrorAction SilentlyContinue
    Row '순서 1 rust-analyzer 꺼짐' $(if ($ra) { '확인 필요' } else { '합격' }) $(if ($ra) { "PID $($ra.Id -join ',') 떠 있음 — taskkill //PID <pid> //T //F" } else { '없음' })
    # The desk writes SLOW_PARTS as JSON lines to <its root>\data\state\logs\desk\serve-<KST day>.log
    # (surface_http/blocking.rs write_log), not to C:\stock\logs: {"event":"SLOW_PARTS","route":…,"ms":…}.
    $slow = @()
    foreach ($d in $DeskLogDirs) {
        Get-ChildItem -Path $d -Filter 'serve-*.log' -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 2 |
            ForEach-Object { $slow += Select-String -Path $_.FullName -Pattern '"SLOW_PARTS"' -Encoding UTF8 | ForEach-Object { $_.Line } }
    }
    if (-not $slow.Count) { Row '#12 느린 API 로그 위치' '미확인' ("serve-*.log 없음 — 찾은 곳: " + ($DeskLogDirs -join ' · ')) }
    if ($slow.Count) {
        $by = @{}
        foreach ($l in $slow) {
            $route = [regex]::Match($l, '"route"\s*:\s*"([^"]+)"').Groups[1].Value
            $ms = [regex]::Match($l, '"ms"\s*:\s*([0-9]+)').Groups[1].Value
            if ($route -and $ms) { if (-not $by.ContainsKey($route)) { $by[$route] = @() }; $by[$route] += [int]$ms }
        }
        $top = $by.GetEnumerator() | ForEach-Object {
            $v = $_.Value | Sort-Object; [pscustomobject]@{ r = $_.Key; n = $v.Count; p50 = $v[[int][math]::Floor(($v.Count - 1) / 2)]; max = $v[-1] }
        } | Sort-Object max -Descending | Select-Object -First 6
        Row '#12 느린 API(SLOW_PARTS, 경로별 n · p50 · 최대 ms)' '확인 필요' (($top | ForEach-Object { "$($_.r) n$($_.n) p50 $($_.p50) max $($_.max)" }) -join ' · ')
    } else { Row '#12 느린 API(SLOW_PARTS)' '미확인' '줄 없음' }
}

if ($all -or $Phase -eq 'merger') {
    $job = Join-Path $Bin 'data-job.cmd'
    $base = @('runner_inputs', '--phase', 'merger_reread_us', '--hot-demand', 'C:/stock/state/hot_demand.v1.json', '--us-since', $UsSince)
    if (-not (Test-Path $job)) { Row '#4·#5 현금 합병 소급 판독' '미확인' "$job 없음" }
    elseif ($all -and -not $MergerReread) { Row '#4·#5 현금 합병 소급 판독' '미확인' '-Phase merger [-MergerReread] 로 따로 실행' }
    else {
        $runs = @(, ($base + '--dry-run'))
        if ($MergerReread) { $runs += , $base }
        foreach ($argv in $runs) {
            $label = $(if ($argv -contains '--dry-run') { 'dry-run' } else { '반영' })
            for ($i = 1; $i -le $Retries; $i++) {
                # PowerShell 5.1: a native command's stderr line under 2>&1 is an ErrorRecord, and with 'Stop' it throws —
                # the job logs to stderr, so this call runs under 'Continue'.
                $prev = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
                $text = (& $job @argv 2>&1 | ForEach-Object { "$_" } | Out-String)
                $code = $LASTEXITCODE
                $ErrorActionPreference = $prev
                if ($text -match 'another run holds the lock') {
                    Write-Host "[$label] US 폴이 잠금을 쥐고 있음 — 30초 뒤 다시 ($i/$Retries)"; Start-Sleep -Seconds 30; continue
                }
                break
            }
            $verdict = $(if ($code -eq 0 -and $text -notmatch 'another run holds the lock') { '합격' } else { '확인 필요' })
            $key = ($text -split "`r?`n" | Where-Object { $_ -match 'merger|1\.01|2\.01|kept|8-K|error|Error' } | Select-Object -Last 6) -join ' | '
            Row "#4·#5 merger_reread_us $label (exit $code)" $verdict (Cut $key 400)
        }
        foreach ($t in 'ITGR', 'SAFT', 'BWMN', 'ARX', 'DV', 'MKTX', 'LNTH', 'LXP') {
            $h = Lines $stack "\b$t\b.*(CASH_MERGER|현금 합병)|(CASH_MERGER|현금 합병).*\b$t\b" 1
            if ($h.Count) { Row "#5 $t 현금 합병 표지" '확인 필요' (Cut $h[-1]) }
        }
    }
}

if ($all -or $Phase -eq 'us') {
    # A paper account's broker sends are its own `report.paper[]` entry (drives, events_applied), never the Shadow
    # venue's `submissions`; and an exit held shows in `exits_held` (11-05 00:4x: the old count read 0 while
    # SHOP's and CVS's stops filled at 23:30:21). Every tick line of the file, parsed as JSON.
    $ticks = @(Lines $stack '"SHADOW_EXECD_TICK"' 100000 | ForEach-Object { try { $_.Substring($_.IndexOf('{')) | ConvertFrom-Json } catch {} })
    if ($ticks.Count) {
        $papers = @($ticks | ForEach-Object { $_.report.paper } | Where-Object { $_ })
        foreach ($g in ($papers | Group-Object account_id)) {
            $sent = ($g.Group | Measure-Object drives -Sum).Sum
            $applied = ($g.Group | Measure-Object events_applied -Sum).Sum
            $faults = @($g.Group | ForEach-Object { $_.faults } | Where-Object { $_ })
            Row "O-30 $($g.Name) 전송 · 증권사 이벤트" $(if ($sent -gt 0) { '합격' } else { '확인 필요' }) "전송 $sent · 이벤트 반영 $applied · 장애 $($faults.Count)$(if ($faults.Count) { ' — ' + (Cut $faults[-1] 160) })"
        }
        $held = @($ticks | Select-Object -Last 1 | ForEach-Object { $_.report.exits_held } | Where-Object { $_ })
        Row 'O-30 못 나간 청산(exits_held, 최근 틱)' $(if ($held.Count) { '확인 필요' } else { '합격' }) $(if ($held.Count) { Cut ($held | ConvertTo-Json -Depth 4 -Compress) 300 } else { '없음' })
        $refused = @($ticks | ForEach-Object { $_.report.refused } | Where-Object { $_ })
        Row 'O-30 실행기 거부(refused)' $(if ($refused.Count) { '확인 필요' } else { '합격' }) $(if ($refused.Count) { "$($refused.Count)건 · 마지막: $(Cut ($refused[-1].intent_id + ' => ' + $refused[-1].reason) 200)" } else { '없음' })
    } else { Row 'O-30 SHADOW_EXECD_TICK' '미확인' '줄 없음 — 23:30 전' }
    $old = Lines $stack 'adapter preflight observation unavailable' 3
    Row 'O-30 옛 거부 문구 사라짐' $(if ($old.Count) { '확인 필요' } else { '합격' }) $(if ($old.Count) { Cut $old[-1] } else { '없음' })
    $un = Lines $stack 'PREFLIGHT_UNOBSERVED' 5
    if ($un.Count) { Row 'O-30 PREFLIGHT_UNOBSERVED 원문' '확인 필요' (Cut ($un[-1])) } else { Row 'O-30 PREFLIGHT_UNOBSERVED' '미확인' '줄 없음(거부 없었으면 정상)' }
    $g = Lines $stack '259960.*(PREFLIGHT|REJECT|refus)|(PREFLIGHT|REJECT|refus).*259960' 3
    if ($g.Count) { Row '#3 259960 거부 원문' '확인 필요' (Cut $g[-1] 400) } else { Row '#3 259960 거부 원문' '미확인' '거부 줄 없음' }
    $esc = Lines $stack '(EXIT|PROTECTIVE).*(blocked|held|못 나감|ESCALAT)' 3
    if ($esc.Count) { Row 'O-30 보호 청산·손절 막힘 알림' '확인 필요' (Cut $esc[-1]) }
}

if ($all -or $Phase -eq 'kr') {
    $files = @('data-job*.log', 'data-job*.log.*', 'stack.log', 'stack.log.*', 'adverse*.log')
    $d = Lines $files 'D/D004: ' 5
    if ($d.Count) {
        $kept = [regex]::Match($d[-1], '(\d+) kept').Groups[1].Value
        Row '#6 국장 공개매수 D/D004' $(if ([int]$kept -gt 0) { '합격' } else { '확인 필요' }) "$(Cut $d[-1]) — 계속 0 kept 면 DART 문서로 유형 코드 확인"
    } else { Row '#6 국장 공개매수 D/D004' '미확인' '폴 요약 줄 없음' }
    $u = Lines $stack 'KR_CASH_MERGER_UNJUDGED' 5
    Row '#7 KR_CASH_MERGER_UNJUDGED' $(if ($u.Count) { '확인 필요' } else { '합격' }) $(if ($u.Count) { "$($u.Count)줄 · 마지막: $(Cut $u[-1])" } else { '없음(판단 불가 공시 없음)' })
}

if ($all -or $Phase -eq 'legs') {
    foreach ($t in 'MNST', 'IBM') {
        $r = Lines $stack "LADDER_REARM.*\b$t\b|\b$t\b.*LADDER_REARM" 3
        if ($r.Count) { Row "#9 $t 다리 재무장(LADDER_REARM)" '합격' (Cut $r[-1]) } else { Row "#9 $t 다리 재무장" '미확인' '줄 없음 — 11-05 미장 세션 뒤 다시' }
    }
    foreach ($t in 'OMCL', '008930', 'GCT', 'SHOP', 'WDS') {
        $r = Lines $stack "LADDER_REARM.*\b$t\b|\b$t\b.*LADDER_REARM" 1
        if ($r.Count) { Row "#9 $t 재무장(걸리면 안 됨)" '확인 필요' (Cut $r[-1]) }
    }
    $x = Lines $stack 'X_CONFIRM_NOT_READY|on_close_unprinted|x_close_break' 5
    if ($x.Count) { Row '#8 미장 새 판 로트 종가 판정' '확인 필요' (Cut $x[-1]) } else { Row '#8 미장 새 판 로트 종가 판정' '미확인' '줄 없음 — 미장 새 판 로트가 없거나 15:55 전' }
    $p = Lines @('desk-serve*.log', 'stack.log') 'pre_open|BATCH' 3
    if ($p.Count) { Row '#15 장전 일괄 시각' '확인 필요' (Cut $p[-1]) } else { Row '#15 장전 일괄 시각' '미확인' '08:45 데스크 화면으로 확인' }
}

$rows | Format-Table -AutoSize -Wrap
if ($Out) {
    $md = @('| 항목 | 판정 | 실측 |', '|---|---|---|') + ($rows | ForEach-Object { "| $($_.항목) | $($_.판정) | $(($_.실측) -replace '\|', '/') |" })
    [IO.File]::WriteAllLines($Out, $md, (New-Object Text.UTF8Encoding($true)))
    Write-Host "결과 사본: $Out"
}
