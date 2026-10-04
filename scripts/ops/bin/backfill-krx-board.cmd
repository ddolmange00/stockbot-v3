@echo off
rem One-off (2026-09-27): KRX full-board D1 history backfill (P8, ~520 sessions, resumable, idempotent),
rem then the KR fear-greed history rebuild that reads it (DAT-22 3.0.0: 52-week highs/lows + up/down volume).
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONPATH=%REPO%\python;%REPO%
set PYTHONUTF8=1
cd /d %REPO%
if not exist data\state\logs\backfill_krx_board mkdir data\state\logs\backfill_krx_board
"C:\stock\venv-desk\Scripts\python.exe" scripts\ops\backfill_krx_board.py --lake-root data\lake\canonical --state-dir data\state --env-file env\trade.env --sessions 520 --pause-seconds 1.0 >> data\state\logs\backfill_krx_board\run.log 2>&1
set RC=%ERRORLEVEL%
echo backfill exit=%RC% >> data\state\logs\backfill_krx_board\run.log
if not "%RC%"=="0" exit /b %RC%
call C:\stock\bin\data-job.cmd market_context --phase krx --history-sessions 270
exit /b %ERRORLEVEL%
