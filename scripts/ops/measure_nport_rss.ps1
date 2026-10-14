# Peak memory of one real N-PORT quarter through the Rust producer (lead 6e 2026-10-15: "the
# measured RSS of a full real quarter next to the 6.4 GB baseline"; the lead runs it in the
# final build slot). Windows PowerShell 5.1; ASCII only.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\measure_nport_rss.ps1 `
#       -FilingsBin C:\stock\bin\stock-filings.exe [-Period 2026q3] [-Zip <held 2026q3_nport.zip>] `
#       [-Lake C:\Users\ddolm\orca\stockbot-v3\data\lake\canonical] [-Scratch C:\tmp\nport-rss]
#
# Isolated: a scratch data root gets a copy of the US symbol master (18 MB) and nothing else, so
# the run writes its relations partition there, never into the live lake. Without -Zip the
# producer downloads the quarter (~460 MB, SEC_USER_AGENT from this process's environment).
# Every second: the producer's working set and peak working set. At the end one JSON line:
# peak working set, peak private bytes, seconds, the producer's exit code and its own JSON line;
# the samples go to <Scratch>\rss.csv. The scratch data root is removed afterwards (the CSV and
# the producer's output stay in <Scratch>).
param(
    [Parameter(Mandatory = $true)][string]$FilingsBin,
    [string]$Period = "2026q3",
    [string]$Zip = "",
    [string]$Lake = "C:\Users\ddolm\orca\stockbot-v3\data\lake\canonical",
    [string]$Scratch = "C:\tmp\nport-rss"
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $FilingsBin)) { throw "no executable: $FilingsBin" }
$data = Join-Path $Scratch "data"
if (Test-Path $data) { throw "$data exists - remove it or pick another -Scratch" }
$master = Join-Path $Lake "symbol_master\market=US"
$copy = Join-Path $data "lake\canonical\symbol_master\market=US"
New-Item -ItemType Directory -Force -Path $copy | Out-Null
Copy-Item -Recurse -Force (Join-Path $master "*") $copy
New-Item -ItemType Directory -Force -Path (Join-Path $data "state") | Out-Null

$arguments = @("sec-nport", "--data-root", "`"$data`"", "--period", $Period)
if ($Zip -ne "") { $arguments += @("--zip", "`"$Zip`"") }
$out = Join-Path $Scratch "producer.out.txt"
$err = Join-Path $Scratch "producer.err.txt"
$csv = Join-Path $Scratch "rss.csv"
"utc,working_set_mb,peak_working_set_mb,private_mb" | Out-File -FilePath $csv -Encoding utf8

$info = New-Object System.Diagnostics.ProcessStartInfo
$info.FileName = $FilingsBin
$info.Arguments = ($arguments -join " ")
$info.UseShellExecute = $false
$info.RedirectStandardOutput = $true
$info.RedirectStandardError = $true
$info.WorkingDirectory = $Scratch
$started = Get-Date
$process = [System.Diagnostics.Process]::Start($info)
$stdout = $process.StandardOutput.ReadToEndAsync()
$stderr = $process.StandardError.ReadToEndAsync()
$peakWs = 0.0
$peakPrivate = 0.0
while (-not $process.HasExited) {
    try {
        $process.Refresh()
        $ws = $process.WorkingSet64 / 1MB
        $pws = $process.PeakWorkingSet64 / 1MB
        $priv = $process.PrivateMemorySize64 / 1MB
        if ($pws -gt $peakWs) { $peakWs = $pws }
        if ($ws -gt $peakWs) { $peakWs = $ws }
        if ($priv -gt $peakPrivate) { $peakPrivate = $priv }
        "{0},{1:N1},{2:N1},{3:N1}" -f (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ"), $ws, $pws, $priv |
            Out-File -FilePath $csv -Append -Encoding utf8
    } catch { }
    Start-Sleep -Seconds 1
}
$process.WaitForExit()
$stdout.Result | Out-File -FilePath $out -Encoding utf8
$stderr.Result | Out-File -FilePath $err -Encoding utf8
$seconds = ((Get-Date) - $started).TotalSeconds
$line = ($stdout.Result -split "`n" | Where-Object { $_.Trim().StartsWith("{") } | Select-Object -Last 1)
$summary = [ordered]@{
    measure = "nport_rss"
    period = $Period
    held_zip = ($Zip -ne "")
    peak_working_set_mb = [math]::Round($peakWs, 1)
    peak_private_mb = [math]::Round($peakPrivate, 1)
    python_baseline_mb = 6400
    seconds = [math]::Round($seconds, 1)
    exit_code = $process.ExitCode
    samples = $csv
}
($summary | ConvertTo-Json -Compress)
if ($line) { $line }
Remove-Item -Recurse -Force $data
