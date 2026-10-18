@echo off
rem One-off (T4.11): the gated switch of the rebuilt US D1 lanes - only lanes the newest parity report calls PASS.
rem   oneoff-rebuild-us-d1-switch.cmd dry-run   (default) plan per month, nothing written; read the log first
rem   oneoff-rebuild-us-d1-switch.cmd write     one generation per live month partition, newest month first
rem The commit refuses (exit 1, nothing written) unless the report's rule, its stage digest and the live ledger
rem generations (corporate_actions, break_verdicts, symbol_master US) still match - after a ledger commit, rerun the
rem parity step of oneoff-rebuild-us-d1.cmd first. --only-passed: FAIL / INSUFFICIENT / NOT_FETCHED lanes stay as read.
rem Rows = KIS raw over the Yahoo r0 (kept byte for byte, revision 1), MISSING markers for Yahoo sessions KIS did not
rem return inside a lane's span, coverage markers per day. Takes ingest_daily.US.lock per partition; no KIS call, no key.
rem Run outside the US regular session; the runner reads the new generations at its next D1 read.
set MODE=--dry-run
if /i "%~1"=="write" set MODE=
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase commit --lake-root data\lake\canonical --state-dir data\state --only-passed %MODE%
exit /b %ERRORLEVEL%
