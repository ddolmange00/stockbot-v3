<#
  커널 풀 누수 추적기 — 10분마다 1줄 CSV 적재.
  기준선(2026-09-20 16:19 재부팅 직후): nonpaged 1.39GB / paged 0.63GB / 물리여유 15.63GB
  nonpaged 가 3GB 를 넘으면 누수 재발 -> PoolMonX 를 관리자로 실행해 태그 확인.
  실행:  pwsh -NoProfile -File scripts\mem_watch.ps1
#>
param(
  [int]$IntervalSec = 600,
  [string]$Log = "$env:USERPROFILE\orca\stockbot-v3\data\observe\mem_watch.csv"
)
New-Item -ItemType Directory -Force -Path (Split-Path $Log) | Out-Null
if(-not (Test-Path $Log)){
  'ts,uptime_min,nonpaged_gb,paged_gb,phys_used_gb,phys_free_gb,commit_gb,procs,top1,top2,top3' |
    Out-File -FilePath $Log -Encoding utf8
}
while($true){
  try{
    $os = Get-CimInstance Win32_OperatingSystem
    $c  = Get-Counter '\Memory\Pool Nonpaged Bytes','\Memory\Pool Paged Bytes','\Memory\Committed Bytes' -ErrorAction Stop
    # 카운터는 요청 순서대로 반환된다: nonpaged, paged, committed (경로 문자열 파싱 회피)
    $np = $c.CounterSamples[0].CookedValue/1GB
    $pp = $c.CounterSamples[1].CookedValue/1GB
    $cm = $c.CounterSamples[2].CookedValue/1GB
    $all = Get-CimInstance Win32_Process
    $top = $all | Group-Object Name | ForEach-Object {
             # PageFileUsage 단위 = KB -> GB 는 /1MB
             [pscustomobject]@{ n=$_.Name; gb=(($_.Group|Measure-Object PageFileUsage -Sum).Sum/1MB) }
           } | Sort-Object gb -Descending | Select-Object -First 3
    $row = '{0},{1:F0},{2:N2},{3:N2},{4:N2},{5:N2},{6:N2},{7},{8},{9},{10}' -f `
      (Get-Date -Format 'yyyy-MM-ddTHH:mm:ss'),
      ((Get-Date)-$os.LastBootUpTime).TotalMinutes,
      $np, $pp,
      (($os.TotalVisibleMemorySize-$os.FreePhysicalMemory)/1MB), ($os.FreePhysicalMemory/1MB),
      $cm, $all.Count,
      ("$($top[0].n):$([math]::Round($top[0].gb,2))"),
      ("$($top[1].n):$([math]::Round($top[1].gb,2))"),
      ("$($top[2].n):$([math]::Round($top[2].gb,2))")
    Add-Content -Path $Log -Value $row -Encoding utf8
  } catch { Add-Content -Path $Log -Value ("{0},ERR,{1}" -f (Get-Date -Format 's'), ($_.Exception.Message -replace ',',';')) -Encoding utf8 }
  Start-Sleep -Seconds $IntervalSec
}
