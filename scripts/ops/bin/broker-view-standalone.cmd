@echo off
rem The Toss account reader alone, without the runner (2026-10-06): stock-standalone.exe --child broker_view (Rust,
rem lead 6e 2026-10-14) keeps stock-broker-view's stdin open with the [broker_view] args of
rem C:\stock\deploy\stockctl.toml (read only, no order), so the desk's account view keeps its Toss observations while
rem stockctl is stopped. It yields to `stockctl start` by itself. Task: "\STOCK\STOCK Broker view standalone"
rem (register-collector-standalone.ps1 -Child broker_view). Log: C:\stock\logs\broker-view-standalone.log.
setlocal
"C:\stock\bin\stock-standalone.exe" "C:\stock\state" --config "C:\stock\deploy\stockctl.toml" --child broker_view --log-dir "C:\stock\logs"
exit /b %ERRORLEVEL%
