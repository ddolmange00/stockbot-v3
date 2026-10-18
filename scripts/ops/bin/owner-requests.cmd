@echo off
rem The owner-request ledger settled in Rust (lead 2026-10-14, Python memory inventory #15): one run of
rem `stock-surface owner-requests` every five minutes replaces `data-job.cmd owner_requests` (the Python job,
rem 31 MB a run) once the task is switched. It reads files only: the KRX short-balance ledger's listing, the desk
rem store's kr_calendar row; from env\trade.env, for the one notice of a new ACTION/URGENT request, exactly
rem TELEGRAM_BOT_TOKEN, TELEGRAM_CHAT_ID (every other line is dropped before its value is parsed; no value is
rem printed). The AAII / SPDR terms requests and their two collection gates (--gate-env-file) went with their
rem collectors (lead 2026-10-18, source-terms addendum C9 / C10); their old open requests resolve on the next
rem run, stored data stays (owner decision). The run's one stdout line is not kept (the ledger holds its
rem outcome); errors append to C:\stock\logs\owner-requests.err.log, the exit code to
rem C:\stock\logs\data-job-exits.log as data-job.cmd does.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
"C:\stock\bin\stock-surface.exe" owner-requests --observe-dir "%REPO%\data\observe" --state-dir "%REPO%\data\state" --notify-env-file "%REPO%\env\trade.env" > NUL 2>> "C:\stock\logs\owner-requests.err.log"
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 owner_requests_rust exit=%RC%
exit /b %RC%
