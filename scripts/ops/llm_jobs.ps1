<#
.SYNOPSIS
  Pause or resume the local-model (LLM) jobs, and mark the pause where the desk reads it.

.DESCRIPTION
  -Pause   disables the LLM scheduled tasks (\STOCK\ Brief *, Sem *, Data outlook_summaries) and
           writes data\state\semantic\llm_paused.json {since, why, tasks}: the report data's
           disclosure digest then says DIGEST_PAUSED{since, why} instead of leaving the waiting
           digests unexplained (G11, report::bundle::sources::DIGEST_PAUSE_MARKER).
  -Mark    writes the marker only, for a pause already made by hand (-Since says when it began).
  -Resume  enables the tasks and removes the marker.
  -DryRun  prints what would change and changes nothing.

  The marker is the only thing the desk reads; the tasks are what the operator changes. Keeping
  both in one command keeps them from disagreeing. ASCII only (Windows PowerShell 5.1 reads a
  script in the system code page).

.EXAMPLE
  .\scripts\ops\llm_jobs.ps1 -Mark -Since 2026-10-05T02:10:04Z -Why 'development pause (owner 2026-10-05)'
#>
param(
    [switch]$Pause,
    [switch]$Resume,
    [switch]$Mark,
    [string]$Why = '',
    [string]$Since = '',
    [string]$RepoRoot = '',
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'

if (@($Pause, $Resume, $Mark | Where-Object { $_ }).Count -ne 1) {
    throw 'choose exactly one of -Pause, -Resume, -Mark'
}
if (-not $RepoRoot) {
    $RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
}
# The local-model tasks (the owner's 2026-10-05 development pause turned off exactly these).
$Tasks = @(
    'STOCK Brief ALL close', 'STOCK Brief ALL intraday', 'STOCK Brief ALL pre',
    'STOCK Brief KR close', 'STOCK Brief KR intraday', 'STOCK Brief KR pre',
    'STOCK Brief US close', 'STOCK Brief US intraday', 'STOCK Brief US pre',
    'STOCK Data outlook_summaries',
    'STOCK Sem calendar', 'STOCK Sem disclosures', 'STOCK Sem figures', 'STOCK Sem news'
)
$Marker = Join-Path $RepoRoot 'data\state\semantic\llm_paused.json'

function Write-Marker {
    if (-not $Why) { throw '-Why is required: the desk shows it' }
    $at = $Since
    if (-not $at) { $at = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ') }
    $body = [ordered]@{ since = $at; why = $Why; tasks = $Tasks } | ConvertTo-Json -Depth 3
    if ($DryRun) { Write-Output "would write $Marker (since $at)"; return }
    New-Item -ItemType Directory -Force -Path (Split-Path $Marker) | Out-Null
    $tmp = "$Marker.tmp"
    [IO.File]::WriteAllText($tmp, $body, (New-Object Text.UTF8Encoding $false))
    Move-Item -Force -Path $tmp -Destination $Marker
    Write-Output "marked $Marker (since $at)"
}

if ($Pause -or $Resume) {
    foreach ($name in $Tasks) {
        $task = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $name -ErrorAction SilentlyContinue
        if (-not $task) { Write-Warning "no scheduled task \STOCK\$name"; continue }
        $verb = if ($Pause) { 'disable' } else { 'enable' }
        if ($DryRun) { Write-Output "would $verb $name ($($task.State))"; continue }
        if ($Pause) { Disable-ScheduledTask -InputObject $task | Out-Null }
        else { Enable-ScheduledTask -InputObject $task | Out-Null }
        Write-Output "$verb $name"
    }
}
if ($Pause -or $Mark) { Write-Marker }
if ($Resume -and (Test-Path $Marker)) {
    if ($DryRun) { Write-Output "would remove $Marker" }
    else { Remove-Item -Path $Marker; Write-Output "removed $Marker" }
}
