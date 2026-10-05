@echo off
rem The Toss account reader alone, without the runner (2026-10-06): scripts\ops\collector_standalone.py --child
rem broker_view keeps stock-broker-view's stdin open with the [broker_view] args of C:\stock\deploy\stockctl.toml
rem (read only, no order), so the desk's account view keeps its Toss observations while stockctl is stopped. It
rem yields to `stockctl start` by itself. Task: "\STOCK\STOCK Broker view standalone"
rem (register-collector-standalone.ps1 -Child broker_view). Log: C:\stock\logs\broker-view-standalone.log.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONUTF8=1
cd /d %REPO%
"C:\stock\venv-desk\Scripts\python.exe" scripts\ops\collector_standalone.py --child broker_view
exit /b %ERRORLEVEL%
