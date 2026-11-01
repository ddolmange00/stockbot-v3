@echo off
rem KR morning chain (owner + lead 2026-10-06, STRATEGY section 12): the KR main scan runs right after KRX publishes.
rem KRX publishes session S's board the next morning (measured: 18:30 always 0 rows, 07:30 next day still 0, 08:15 there),
rem so every KR job that needs S's D1 runs here, after the D1 ingest, and is ready before the open (the runner reacts when
rem a feed lands, seeds intraday lanes at 08:30, enters from 09:15). Scheduled 08:15 with retries at 08:40 (before the
rem open: a board published after 08:15 still lands before 09:00; lead 46 2026-10-13, C1-5) and 09:20; every run is this
rem same file with no argument. The steps are idempotent and hold their own locks, so a retry redoes only what is missing.
rem A run that finished clean (exit 0) marks the day (%LOG%.done = the day's %DATE%): a later run of the same day ends
rem at once (audit 11-01: the 09:20 retry recomputed every step and the universe seed inside the session, rewrote the
rem day's grade records without the news the session forbids fetching, and wrote same-content generations). A partial
rem board (exit 4) or a failed step leaves no mark, so the retries still run.
rem
rem 1. D1 ingest (ingest-daily.cmd KR). Exit 5 = S not yet published (ingest_daily honest skip, until 09:00 next day):
rem    nothing ran on S, the dependents are skipped and the next run (08:40, then 09:20) retries. Exit 1/2/3 = the D1 failed: the
rem    dependents would compute on S-1 (the runner reads setup facts of another session as Unknown), so they are
rem    skipped too. Exit 0 or 4 (some names missing, the board is in) = go on.
rem 2. The dependents, each run whatever the one before it did (independent inputs), each exit logged:
rem    regular_session_values KR (lake only, the kernels' regular-session volume of S - before setup_facts, which
rem    reads it; owner decision 2026-10-12) - setup_facts KR (~10 s) - screen_inputs KR (~20 s, S's lending settled at 07:00) - market_context krx breadth
rem    (~60 s) - options_chain daily (KOSPI200 option board, 2 KRX Open API calls a session; exit 4 = S's board not out
rem    yet, the next run asks again) - analysis_universe KR (~2 min) - grade_inputs KR (the survivors' stock-grade
rem    records judged again on S's board and on the statements analysis_universe just staged, before the 08:30 order
rem    pass; inside 08:25-15:40 it fetches nothing, only records; owner 2026-10-28) - core_screen KR (seconds) - KR
rem    daily_values (0 KRX calls while every traded bar states its turnover; fills a future gap, DAT-28).
rem 3. The universe stage (universe-stage.cmd -> universe-stage.ps1, C1-4): stockctl deploy init --stage resolves
rem    the deployment's universe from today's board into C:\stock\deploy\staged (the live files untouched),
rem    checks the manifest and the universe diff, and promotes only with the stack down - with it up the runner
rem    reports UNIVERSE_REFRESH_PENDING until the next restart promotes it. Exit 7 = skipped for memory (free
rem    memory under the runner boot peak with the stack up): logged, not a chain failure; the reason is in
rem    C:\stock\logs\universe-stage.log.
rem Exit code = the D1 ingest's, unless a dependent or the stage fails: then the first failing one's.
rem Log = data\state\logs\kr_morning_chain.log (each job keeps its own log too). No trading authority.
setlocal EnableDelayedExpansion
set REPO=C:\Users\ddolm\orca\stockbot-v3
set BIN=C:\stock\bin
set LOG=%REPO%\data\state\logs\kr_morning_chain.log
rem Test seam only (tests/unit/test_kr_morning_chain.py): stub commands and a scratch log.
if defined KR_CHAIN_TEST_BIN set BIN=%KR_CHAIN_TEST_BIN%
if defined KR_CHAIN_TEST_LOG set LOG=%KR_CHAIN_TEST_LOG%
cd /d %REPO%
set RESULT=0
set "DONE=%LOG%.done"
set "TODAY=%DATE%"
if exist "%DONE%" (
    set /p DONE_DAY=<"%DONE%"
    if "!DONE_DAY!"=="!TODAY!" (
        call :say "already done today (!DONE_DAY!) - nothing to redo"
        exit /b 0
    )
)

call :say "start"
call "%BIN%\ingest-daily.cmd" KR
set D1=!ERRORLEVEL!
call :say "1 ingest-daily KR exit !D1!"
if !D1! EQU 5 (
    call :say "S not yet published - dependents skipped, the next run retries"
    exit /b 5
)
if !D1! NEQ 0 if !D1! NEQ 4 (
    call :say "D1 ingest failed - dependents skipped (they would compute on the previous session)"
    exit /b !D1!
)
set RESULT=!D1!

call :step "1b kr regular_session_values" "%BIN%\py-module.cmd" scripts.ops.kr_regular_session_values --lake-root data\lake\canonical --state-dir data\state
call :step "2 setup_facts KR" "%BIN%\data-job.cmd" setup_facts --market KR
call :step "3 screen_inputs KR" "%BIN%\data-job.cmd" screen_inputs --market KR
call :step "4 market_context krx" "%BIN%\data-job.cmd" market_context --phase krx
call :step "4b options_chain" "%BIN%\data-job.cmd" options_chain --mode daily
call :step "5 analysis_universe KR" "%BIN%\analysis-universe.cmd" KR
call :step "5b grade_inputs KR" "%BIN%\data-job.cmd" grade_inputs --market KR --runtime-state C:/stock/state --env-file env\trade.env
call :step "6 core_screen KR" "%BIN%\data-job.cmd" core_screen --market KR --env-file env\trade.env
call :step "7 kr daily_values" "%BIN%\py-module.cmd" scripts.ops.backfill_kr_values --lake-root data\lake\canonical --state-dir data\state
call "%BIN%\universe-stage.cmd" -Caller kr-morning-chain
set STAGE=!ERRORLEVEL!
call :say "8 universe stage exit !STAGE!"
if !STAGE! EQU 7 call :say "8 universe stage skipped for memory - the deployment keeps its universe (universe-stage.log)"
if !STAGE! NEQ 0 if !STAGE! NEQ 7 if !FAILED!.==. (
    set "FAILED=8 universe stage"
    set RESULT=!STAGE!
)

call :say "done exit !RESULT!"
if !RESULT! EQU 0 > "%DONE%" echo !TODAY!
exit /b !RESULT!

:step
rem %1 = label, %2.. = the command. A failure is logged and remembered (first one wins); the chain goes on.
set LABEL=%~1
shift
set CMD=
:collect
if "%~1"=="" goto run
set CMD=!CMD! %1
shift
goto collect
:run
call !CMD!
set CODE=!ERRORLEVEL!
call :say "!LABEL! exit !CODE!"
if !CODE! NEQ 0 if !FAILED!.==. (
    set FAILED=!LABEL!
    set RESULT=!CODE!
)
exit /b 0

:say
>> "%LOG%" echo [%DATE% %TIME%] [kr_morning_chain] %~1
exit /b 0
