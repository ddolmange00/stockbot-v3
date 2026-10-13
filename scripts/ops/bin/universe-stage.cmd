@echo off
rem The universe stage (universe-stage.ps1, beside this file) for a .cmd caller: kr-morning-chain.cmd step 8.
rem Arguments pass through (-Caller <name>); the exit code is the script's (0 staged / 3 refused / 4 check failed /
rem 6 promote refused / 7 skipped for memory). No trading authority; never starts or stops a process.
C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0universe-stage.ps1" %*
exit /b %ERRORLEVEL%
