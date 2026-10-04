@echo off
rem Runs `python -m <module> <args...> --env-file env\trade.env` for a stockbot_io job on the interpreter
rem OUTSIDE the repository (cutover inventory rule). The job reads only the names it needs from the file.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONPATH=%REPO%\python;%REPO%
set PYTHONUTF8=1
cd /d %REPO%
set MOD=%1
shift
set ARGS=
:collect
if "%~1"=="" goto run
set ARGS=%ARGS% %1
shift
goto collect
:run
"C:\stock\venv-desk\Scripts\python.exe" -m %MOD% %ARGS% --env-file env\trade.env
exit /b %ERRORLEVEL%
