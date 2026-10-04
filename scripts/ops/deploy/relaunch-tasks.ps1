<#
.SYNOPSIS
  Re-points the \STOCK\ scheduled tasks from `conhost.exe --headless cmd.exe /c <wrapper>.cmd ...` to
  `C:\stock\bin\stock-launch.exe <wrapper>.cmd ...`, so a task's LastTaskResult is the wrapper's exit code.

.DESCRIPTION
  `conhost --headless` exits 0 whatever its child returned (a job that failed with 3 was recorded as 0,
  lead 2026-10-04). stock-launch.exe (rust/stock-host/src/bin/stock-launch.rs) opens no window either: it is a
  GUI-subsystem program that starts the wrapper with CREATE_NO_WINDOW and exits with the wrapper's code.

  Converted: a task whose only action is conhost.exe with arguments `--headless cmd[.exe] /c <path>.cmd [args]`
  and whose args hold none of & | < > " % (the launcher passes them as separate arguments, so a cmd chain or
  a quoted argument would not survive unchanged). Everything else is listed and left as it is.
  Each converted task's XML is exported to -ArchiveDir first; the action keeps its working directory; the
  trigger, settings and principal are not touched. Read back after the change.

  -Rollback <ArchiveDir> re-registers every exported XML as it was.
  Run as the account that owns the tasks (an elevated shell if a task runs with highest privileges).
  -WhatIf lists what would change and changes nothing.
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$TaskPath = '\STOCK\',
    [string]$Launcher = 'C:\stock\bin\stock-launch.exe',
    [string]$ArchiveDir = ('C:\stock\bin\archive-relaunch-{0}' -f (Get-Date -Format 'yyyyMMdd-HHmmss')),
    [string]$Rollback = ''
)
$ErrorActionPreference = 'Stop'

if ($Rollback) {
    $files = @(Get-ChildItem -LiteralPath $Rollback -Filter '*.xml' -File)
    if ($files.Count -eq 0) { throw "no task XML in $Rollback" }
    foreach ($f in $files) {
        $name = [System.IO.Path]::GetFileNameWithoutExtension($f.Name)
        if ($PSCmdlet.ShouldProcess("$TaskPath$name", 're-register from the archive')) {
            Register-ScheduledTask -TaskPath $TaskPath -TaskName $name -Xml ([System.IO.File]::ReadAllText($f.FullName)) -Force | Out-Null
            $a = (Get-ScheduledTask -TaskPath $TaskPath -TaskName $name).Actions[0]
            Write-Output ("restored  {0}: {1} {2}" -f $name, $a.Execute, $a.Arguments)
        }
    }
    return
}

if (-not (Test-Path -LiteralPath $Launcher)) { throw "$Launcher is missing - install stock-launch.exe first" }
$pattern = '^--headless\s+cmd(\.exe)?\s+/c\s+(?<rest>\S+\.cmd(\s.*)?)$'
$converted = 0
$skipped = 0
foreach ($task in @(Get-ScheduledTask -TaskPath $TaskPath)) {
    $name = $task.TaskName
    $actions = @($task.Actions)
    $why = $null
    $rest = $null
    if ($actions.Count -ne 1) { $why = "$($actions.Count) actions" }
    elseif (-not ([string]$actions[0].Execute).ToLower().EndsWith('conhost.exe')) { $why = "executes $($actions[0].Execute)" }
    else {
        $m = [regex]::Match([string]$actions[0].Arguments, $pattern)
        if (-not $m.Success) { $why = "arguments are not '--headless cmd /c <wrapper>.cmd ...': $($actions[0].Arguments)" }
        else {
            $rest = $m.Groups['rest'].Value.Trim()
            if ($rest -match '[&|<>"%]') { $why = "arguments hold a cmd metacharacter: $rest"; $rest = $null }
        }
    }
    if (-not $rest) {
        Write-Output ("unchanged {0}: {1}" -f $name, $why)
        $skipped++
        continue
    }
    if ($PSCmdlet.ShouldProcess("$TaskPath$name", "action -> $Launcher $rest")) {
        if (-not (Test-Path -LiteralPath $ArchiveDir)) { New-Item -ItemType Directory -Force -Path $ArchiveDir | Out-Null }
        $xml = Export-ScheduledTask -TaskPath $TaskPath -TaskName $name
        [System.IO.File]::WriteAllText((Join-Path $ArchiveDir "$name.xml"), $xml, [System.Text.Encoding]::Unicode)
        $workDir = [string]$actions[0].WorkingDirectory
        $new = if ($workDir) {
            New-ScheduledTaskAction -Execute $Launcher -Argument $rest -WorkingDirectory $workDir
        } else {
            New-ScheduledTaskAction -Execute $Launcher -Argument $rest
        }
        Set-ScheduledTask -TaskPath $TaskPath -TaskName $name -Action $new | Out-Null
        $a = (Get-ScheduledTask -TaskPath $TaskPath -TaskName $name).Actions[0]
        if ($a.Execute -ne $Launcher -or $a.Arguments -ne $rest) { throw "$name reads back as: $($a.Execute) $($a.Arguments)" }
        Write-Output ("converted {0}: {1} {2}" -f $name, $a.Execute, $a.Arguments)
    } else {
        Write-Output ("would convert {0}: {1} {2}" -f $name, $Launcher, $rest)
    }
    $converted++
}
Write-Output ("{0} task(s) {1}, {2} left as they are; archive {3}" -f $converted,
    $(if ($WhatIfPreference) { 'to convert' } else { 'converted' }), $skipped, $ArchiveDir)
