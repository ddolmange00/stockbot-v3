#Requires -Version 5.1
# STOCKBOT V3 Windows setup
# - Create .venv
# - Install dependencies
# - Scaffold data/env dirs
# - Smoke: import
#
# The desk is the Rust stock-surface (127.0.0.1:9120, C:\stock\bin\desk-serve.cmd) and the runner
# is stockctl; neither is installed here. The legacy Python desk (9101) and its native shell
# (desktop/) were retired 2026-09-28 and deleted (STR-25).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File .\Setup-Windows.ps1
param(
    [switch]$SkipDataWarmup,
    [switch]$SkipSmoke
)

$ErrorActionPreference = "Stop"
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = $Utf8NoBom
[Console]::OutputEncoding = $Utf8NoBom
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $Root

function Write-Step([string]$Msg) {
    Write-Host ""
    Write-Host "==> $Msg" -ForegroundColor Cyan
}

function Find-Python {
    $candidates = New-Object System.Collections.Generic.List[string]

    try {
        $pyOut = & py -0p 2>$null
        if ($LASTEXITCODE -eq 0 -and $pyOut) {
            foreach ($line in ($pyOut -split "`n")) {
                if ($line -match "([A-Za-z]:\\.+?python\.exe)") {
                    [void]$candidates.Add($Matches[1].Trim())
                }
            }
        }
    } catch {}

    foreach ($name in @("python", "python3")) {
        $cmd = Get-Command $name -ErrorAction SilentlyContinue
        if ($cmd -and $cmd.Source -notmatch "WindowsApps") {
            [void]$candidates.Add($cmd.Source)
        }
    }

    foreach ($p in @(
        "$env:LOCALAPPDATA\Programs\Python\Python312\python.exe",
        "$env:LOCALAPPDATA\Programs\Python\Python311\python.exe",
        "C:\Python312\python.exe",
        "C:\Python311\python.exe"
    )) {
        if (Test-Path $p) { [void]$candidates.Add($p) }
    }

    foreach ($path in $candidates) {
        if (-not (Test-Path $path)) { continue }
        if ($path -match "WindowsApps") { continue }
        try {
            $verText = & $path -c "import sys; print('%d.%d' % (sys.version_info[0], sys.version_info[1]))" 2>$null
            if (-not $verText) { continue }
            $parts = $verText.Trim().Split(".")
            $major = [int]$parts[0]
            $minor = [int]$parts[1]
            if ($major -gt 3 -or ($major -eq 3 -and $minor -ge 11)) {
                return $path
            }
        } catch {}
    }
    return $null
}

Write-Host "STOCKBOT V3 - Windows setup" -ForegroundColor Yellow
Write-Host "Root: $Root"

Write-Step "Python 3.11+"
$SystemPython = Find-Python
if (-not $SystemPython) {
    Write-Host "Python 3.11+ not found." -ForegroundColor Red
    Write-Host "Install from https://www.python.org/downloads/ (check Add to PATH), then re-run."
    exit 1
}
$pyVer = & $SystemPython -c "import sys; print(sys.version.split()[0])"
Write-Host "  using: $SystemPython ($pyVer)"

Write-Step "venv .venv"
$VenvPython = Join-Path $Root ".venv\Scripts\python.exe"
if (-not (Test-Path $VenvPython)) {
    & $SystemPython -m venv (Join-Path $Root ".venv")
    if (-not (Test-Path $VenvPython)) {
        throw "venv create failed: $VenvPython"
    }
    Write-Host "  created .venv"
} else {
    Write-Host "  reuse existing .venv"
}

Write-Step "pip install"
& $VenvPython -m pip install --upgrade pip setuptools wheel
if ($LASTEXITCODE -ne 0) { throw "pip upgrade failed ($LASTEXITCODE)" }
# Quote extras so PowerShell does not treat [dev] as a wildcard.
& $VenvPython -m pip install -e '.[dev,desktop]'
if ($LASTEXITCODE -ne 0) { throw "pip install -e .[dev,desktop] failed ($LASTEXITCODE)" }

Write-Step "data dirs"
foreach ($d in @(
    "data\state",
    "data\ledger",
    "data\learning",
    "data\observe",
    "data\inbox\reports",
    "logs",
    ".run",
    "env"
)) {
    $path = Join-Path $Root $d
    if (-not (Test-Path $path)) {
        New-Item -ItemType Directory -Path $path | Out-Null
        Write-Host "  mkdir $d"
    }
}

Write-Step "env scaffold (no secrets)"
$TradeEnv = Join-Path $Root "env\trade.env"
$TradeExample = Join-Path $Root "env\trade.env.example"
if (-not (Test-Path $TradeEnv)) {
    if (Test-Path $TradeExample) {
        Copy-Item $TradeExample $TradeEnv
        Write-Host "  copied env/trade.env.example -> env/trade.env"
    } else {
        $scaffold = @(
            "# STOCKBOT V3 trade env - Windows scaffold (empty secrets)"
            "# Desk works without keys; trade runner needs this file filled by owner."
            ""
            "KIS_ENV=paper"
            "TRADE_MODE=shadow"
            "ENABLE_TRADING=false"
            "# CONFIRM_LIVE_TRADING="
            ""
            "# KIS_APP_KEY="
            "# KIS_APP_SECRET="
            "# KIS_ACCOUNT_NO="
            "# KIS_BASE_URL=https://openapivts.koreainvestment.com:29443"
            ""
            "# KIS_QUOTE_APP_KEY="
            "# KIS_QUOTE_APP_SECRET="
            "# KIS_QUOTE_ENV=paper"
            "# KIS_QUOTE_BASE_URL="
            ""
            "# DART_API_KEY="
            "# FINNHUB_API_KEY="
            ""
            "# Polymarket macro probabilities stay off until provider data permission is documented."
            "POLYMARKET_MACRO_ENABLED=false"
            "# POLYMARKET_DATA_LICENSE_ACK=I_HAVE_WRITTEN_POLYMARKET_AND_ICE_PERMISSION"
            ""
        )
        # Windows PowerShell 5.1's ``-Encoding UTF8`` writes a BOM.  The strict env parser reads
        # UTF-8 without stripping a BOM, so the first comment would be treated as a malformed key.
        [System.IO.File]::WriteAllLines($TradeEnv, $scaffold, $Utf8NoBom)
        Write-Host "  wrote env/trade.env scaffold"
    }
} else {
    Write-Host "  env/trade.env already exists (left untouched)"
}

if (-not $SkipDataWarmup) {
    Write-Step "research data warmup (read-only market data)"
    foreach ($market in @("KOSPI", "KOSDAQ")) {
        & $VenvPython (Join-Path $Root "scripts\warmup_regime_index.py") --market $market
        if ($LASTEXITCODE -ne 0) {
            Write-Host "  $market warmup skipped/failed ($LASTEXITCODE); Desk remains honest-blank until data is available." -ForegroundColor Yellow
        }
    }
}

if (-not $SkipSmoke) {
    Write-Step "smoke (import)"
    & $VenvPython -c "import stockbot.shared.utils.env_loader; import stockbot.shared.legacy_retirement; print('imports OK')"
    if ($LASTEXITCODE -ne 0) { throw "import smoke failed ($LASTEXITCODE)" }
}

Write-Host ""
Write-Host "========================================" -ForegroundColor Green
Write-Host "DONE." -ForegroundColor Green
Write-Host "  Desk  = Rust stock-surface on 127.0.0.1:9120 (C:\stock\bin\desk-serve.cmd)"
Write-Host "  Runner = stockctl (C:\stock\bin\runner-start.cmd); it does NOT start with this setup."
Write-Host "Fill env\trade.env for live quotes / analysis keys."
Write-Host "========================================" -ForegroundColor Green
