#Requires -Version 5.1
param(
    [switch]$Clean
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$Python = Join-Path $Root ".venv\Scripts\python.exe"
$Entry = Join-Path $Root "desktop\stock_desk_windows.py"
$Icon = Join-Path $Root "desktop\icon_build\AppIcon.ico"
$Dist = Join-Path $Root "desktop\dist"
$Work = Join-Path $Root "desktop\build"
$Spec = Join-Path $Root "desktop"

if (-not (Test-Path $Python)) {
    throw "missing venv python: $Python (run Setup-Windows.ps1 first)"
}
if (-not (Test-Path $Entry)) {
    throw "missing entry point: $Entry"
}

$args = @(
    "-m", "PyInstaller",
    "--noconfirm",
    "--onefile",
    "--windowed",
    "--name", "STOCK-DESK",
    "--distpath", $Dist,
    "--workpath", $Work,
    "--specpath", $Spec,
    "--paths", $Root,
    "--collect-all", "webview",
    "--hidden-import", "webview.platforms.edgechromium"
)
if ($Clean) { $args += "--clean" }
if (Test-Path $Icon) { $args += @("--icon", $Icon) }
$args += $Entry

Write-Host "Building STOCK-DESK.exe..." -ForegroundColor Cyan
& $Python @args
if ($LASTEXITCODE -ne 0) {
    throw "PyInstaller failed ($LASTEXITCODE)"
}

$Exe = Join-Path $Dist "STOCK-DESK.exe"
if (-not (Test-Path $Exe)) {
    throw "build completed without expected EXE: $Exe"
}
Write-Host "Built: $Exe" -ForegroundColor Green
