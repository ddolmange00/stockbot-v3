@echo off
rem Rust desk read models (plan/UI.md sec 14-16) over the runner's state, read-only. 127.0.0.1:9120.
rem Runs its own copy of stock-surface (C:\stock\bin\desk\) so the desk can be updated without stopping the
rem runner, whose supervised read model locks C:\stock\bin\stock-surface.exe (lead, 2026-09-28).
rem Source of C:\stock\bin\desk-serve.cmd (84, 2026-10-15): stdout is dropped; stderr (a panic, a startup
rem refusal) appends to C:\stock\logs\desk-serve.err.log between start and exit lines, so a crash leaves a
rem trace. Slow request-time work and DESK_BUSY refusals go to <repo>\data\state\logs\desk\serve-<KST date>.log
rem (surface_http::blocking). Install this copy only while the desk is stopped: cmd.exe re-reads a running
rem .cmd file by byte offset.
setlocal
if not exist "C:\stock\bin\desk\stock-surface.exe" copy /y "C:\stock\bin\stock-surface.exe" "C:\stock\bin\desk\stock-surface.exe" >nul
rem Desk commands from the owner's phone through Tailscale serve (owner 2026-10-22): the owner's tailnet login
rem is kept out of the repo in C:\stock\etc\tailnet-operator.txt (one line); absent = local operator only.
set "TAILNET_OP="
set "TAILNET_ARGS="
if exist "C:\stock\etc\tailnet-operator.txt" set /p TAILNET_OP=<"C:\stock\etc\tailnet-operator.txt"
if defined TAILNET_OP set "TAILNET_ARGS=--tailnet-operator %TAILNET_OP%"
>> "C:\stock\logs\desk-serve.err.log" echo ==== %date% %time% +09:00 desk serve start
"C:\stock\bin\desk\stock-surface.exe" serve --repo-root C:/Users/ddolm/orca/stockbot-v3 --runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json --stockctl-config C:/stock/deploy/stockctl.toml --allow-host node.tail9d635c.ts.net %TAILNET_ARGS% > NUL 2>> "C:\stock\logs\desk-serve.err.log"
set RC=%ERRORLEVEL%
>> "C:\stock\logs\desk-serve.err.log" echo ==== %date% %time% +09:00 desk serve exit=%RC%
exit /b %RC%
