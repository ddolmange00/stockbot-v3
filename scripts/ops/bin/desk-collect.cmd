@echo off
rem The desk's network axes and fast market-data axes in Rust (lead 6e 2026-10-14 - they replaced the Python
rem desk_sections axes): one run of `stock-surface desk-collect` every minute (task "\STOCK\STOCK Data desk_collect",
rem registered by deploy step i, through stock-launch.exe). The KIS quote names and the token cache as the collector
rem reads them (stockctl.toml [collector]); from the same env file exactly the five producer names NAVER_CLIENT_ID,
rem NAVER_CLIENT_SECRET, DART_API_KEY, FINNHUB_API_KEY, FRED_API_KEY (every other line is dropped before its value is
rem parsed); the runner's holdings (runtime.sqlite, read-only) head kr_earnings. The run's one stdout line is not
rem kept (the desk store and desk_source_health.sqlite3 hold its outcome); errors append to
rem C:\stock\logs\desk-collect.err.log, the exit code to C:\stock\logs\data-job-exits.log as data-job.cmd does.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
"C:\stock\bin\stock-surface.exe" desk-collect --observe-dir "%REPO%\data\observe" --state-dir "%REPO%\data\state" --config-dir "%REPO%\config" --producer-env-file "%REPO%\env\trade.env" --env-file "%REPO%\env\trade.env" --token-cache-dir "%REPO%\data\state" --runtime-state "C:\stock\state" --shadow-config "C:\stock\deploy\shadow_config.json" > NUL 2>> "C:\stock\logs\desk-collect.err.log"
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 desk_collect exit=%RC%
exit /b %RC%
