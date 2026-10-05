@echo off
rem The collector alone, without the runner (owner 2026-10-06): scripts\ops\collector_standalone.py keeps
rem stock-stream's stdin open with the [collector] args of C:\stock\deploy\stockctl.toml (minus --rest-tape), so the
rem desk's live minute view works while stockctl is stopped. It yields to `stockctl start` by itself (STOP, wait),
rem and refuses to start next to another stock-stream.exe. Task: "\STOCK\STOCK Collector standalone"
rem (register-collector-standalone.ps1). Log: C:\stock\logs\collector-standalone.log.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONUTF8=1
cd /d %REPO%
"C:\stock\venv-desk\Scripts\python.exe" scripts\ops\collector_standalone.py
exit /b %ERRORLEVEL%
