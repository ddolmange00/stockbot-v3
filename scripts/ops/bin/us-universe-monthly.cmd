@echo off
rem STRATEGY 2 US universe, monthly (owner 2026-10-05): the 1st of each month at 08:00 KST. us-universe-refresh.ps1
rem -SkipWait builds the version (us-universe.cmd), points deploy.toml's [markets.US] universe at the version valid on
rem the next US session and stages the deployment on it (universe-stage.ps1) - us-universe.cmd alone left deploy.toml
rem on the old version (2026-10-06). With the stack up the stage waits for the next restart's promote (exit 5); a
rem stage skipped for memory is exit 7. Exit = the refresh's (its header). Log:
rem C:\stock\logs\us-universe-refresh.log.
C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\stock\bin\us-universe-refresh.ps1 -SkipWait
exit /b %ERRORLEVEL%
