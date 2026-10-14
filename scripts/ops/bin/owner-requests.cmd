@echo off
rem The owner-request ledger settled in Rust (lead 2026-10-14, Python memory inventory #15): one run of
rem `stock-surface owner-requests` every five minutes replaces `data-job.cmd owner_requests` (the Python job,
rem 31 MB a run) once the task is switched. It reads files only: the KRX short-balance ledger's listing, the desk
rem store's kr_calendar row, the AAII / SPDR refresh stamps; from env\trade.env exactly the two gate names
rem AAII_SENTIMENT_ENABLED, SPDR_SECTOR_HOLDINGS_ENABLED and, for the one notice of a new ACTION/URGENT request,
rem exactly TELEGRAM_BOT_TOKEN, TELEGRAM_CHAT_ID (every other line is dropped before its value is parsed; no value
rem is printed). The run's one stdout line is not kept (the ledger holds its outcome); errors append to
rem C:\stock\logs\owner-requests.err.log, the exit code to C:\stock\logs\data-job-exits.log as data-job.cmd does.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
"C:\stock\bin\stock-surface.exe" owner-requests --observe-dir "%REPO%\data\observe" --state-dir "%REPO%\data\state" --gate-env-file "%REPO%\env\trade.env" --notify-env-file "%REPO%\env\trade.env" > NUL 2>> "C:\stock\logs\owner-requests.err.log"
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 owner_requests_rust exit=%RC%
exit /b %RC%
