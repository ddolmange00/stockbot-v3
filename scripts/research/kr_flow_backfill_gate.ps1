# kr_flow_backfill 일시정지 창 — 다른 KIS 시세 작업이 도는 동안 백필 샤드를 멈췄다가 끝나면 다시 띄운다.
# 앱키 합산 한도(초당 20건)는 프로세스마다 따로 세므로(rate_window 는 프로세스 단위) 겹치면 EGW00201 거절이 난다.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File kr_flow_backfill_gate.ps1 -After "STOCK Ingest M1 KR","STOCK Data symbol_features kr_short" -Since "2026-10-06 20:04"
#
# 1) kr-flow-history\PAUSE 를 만든다 → 샤드는 종목 사이에서 버퍼를 쓰고 끝낸다(30분 안에 안 끝나면 그 python 만 종료).
# 2) -After 작업마다 -Since 이후 실행됐고 지금 Running 이 아닐 때까지 기다린다(-DeadlineHours 넘으면 그대로 진행).
# 3) PAUSE 를 지우고 샤드 작업을 다시 시작한다(이어하기).
param(
    [string[]]$After,
    [datetime]$Since,
    [double]$DeadlineHours = 6
)
$ErrorActionPreference = 'Stop'
$repo = 'C:\Users\ddolm\orca\stockbot-v3'
$dir = Join-Path $repo 'data\research\kr-flow-history'
$pause = Join-Path $dir 'PAUSE'
$logf = Join-Path $dir 'gate.log'
$shards = 'STOCK OneOff kr flow backfill shard0 20261006', 'STOCK OneOff kr flow backfill shard1 20261006',
           'STOCK OneOff kr flow backfill shard0r 20261006', 'STOCK OneOff kr flow backfill shard1r 20261006'
function Log($m) { Add-Content -Path $logf -Value ("{0} {1}" -f (Get-Date -Format 'MM-dd HH:mm:ss'), $m) -Encoding utf8 }
function Running($name) { (Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $name).State -eq 'Running' }

Set-Content -Path $pause -Value "gate $(Get-Date -Format s)" -Encoding utf8
Log "PAUSE 생성 · 기다릴 작업: $($After -join ', ') · 기준 $Since"
$t0 = Get-Date
while (($shards | Where-Object { Running $_ }) -and ((Get-Date) - $t0).TotalMinutes -lt 30) { Start-Sleep 15 }
$left = Get-CimInstance Win32_Process -Filter "Name='python.exe'" | Where-Object CommandLine -match 'scripts\.research\.kr_flow_backfill'
foreach ($p in $left) { Log "30분 안에 안 멈춘 샤드 python $($p.ProcessId) 종료"; Stop-Process -Id $p.ProcessId -Force }
Log "샤드 멈춤"

$deadline = (Get-Date).AddHours($DeadlineHours)
while ((Get-Date) -lt $deadline) {
    $pending = @()
    foreach ($name in $After) {
        $t = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $name
        $i = $t | Get-ScheduledTaskInfo
        if ($t.State -eq 'Running' -or $i.LastRunTime -lt $Since) { $pending += $name }
    }
    if (-not $pending) { break }
    Start-Sleep 60
}
if ($pending) { Log "기한 초과 — 아직: $($pending -join ', ') · 그대로 재개" } else { Log "기다린 작업 모두 끝" }
Remove-Item -LiteralPath $pause
foreach ($s in $shards) { if (-not (Running $s)) { Start-ScheduledTask -TaskPath '\STOCK\' -TaskName $s } }
Log "PAUSE 삭제 · 샤드 재시작"
