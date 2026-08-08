@echo off
REM STOCK DESK — double-click launcher (Windows)
REM Setup-Windows.ps1 creates a Desktop shortcut that points here.
setlocal
cd /d "%~dp0\.."

set "EXE=%CD%\desktop\dist\STOCK-DESK.exe"
if exist "%EXE%" (
  start "" "%EXE%"
  exit /b 0
)

set "PY=%CD%\.venv\Scripts\python.exe"
if not exist "%PY%" (
  echo [STOCK DESK] .venv 이 없습니다. 먼저 Setup-Windows.ps1 을 실행하세요.
  echo   powershell -ExecutionPolicy Bypass -File "%CD%\Setup-Windows.ps1"
  pause
  exit /b 1
)

start "" "%PY%" "%CD%\desktop\stock_desk_windows.py"
exit /b 0
