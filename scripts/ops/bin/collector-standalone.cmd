@echo off
rem The collector alone, without the runner (owner 2026-10-06): stock-standalone.exe (Rust, lead 6e 2026-10-14 -
rem it replaced scripts\ops\collector_standalone.py) keeps stock-stream's stdin open with the [collector] args of
rem C:\stock\deploy\stockctl.toml (minus --rest-tape and the tape-only --ranks/--tape-keys), so the desk's live
rem minute view works while stockctl is stopped. It yields to `stockctl start` by itself (STOP, wait), and refuses
rem to start next to another stock-stream.exe. Task: "\STOCK\STOCK Collector standalone"
rem (register-collector-standalone.ps1). Log: C:\stock\logs\collector-standalone.log.
setlocal
"C:\stock\bin\stock-standalone.exe" "C:\stock\state" --config "C:\stock\deploy\stockctl.toml" --child collector --log-dir "C:\stock\logs"
exit /b %ERRORLEVEL%
