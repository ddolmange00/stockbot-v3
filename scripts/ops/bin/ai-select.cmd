@echo off
rem The AI final selection of one market's next session (DESK-1101-RUN P1-4/P1-5, owner 2026-11-01: the candidate
rem pipeline's step 4 - stock-grade S/A candidates reviewed by Claude, only the final candidates traded; once before
rem the session automatically, the desk's call manual). `stock-surface ai-select` reads the runner's candidate rows
rem read-only, holds the one LLM key (env\llm.env, ANTHROPIC_API_KEY only), and writes
rem data\state\ai_selection\<M>-<session>.json (the runner's ai_selection.v1 input) and data\state\ai_selection.sqlite.
rem Budget: $10 a KST day of selection calls, $200 a KST month of every call (config\ai_selection.v1.json). Its JSON
rem lines go to C:\stock\logs\ai-select-<M>.log, the exit code to data-job-exits.log as data-job.cmd does:
rem 0 every candidate has a verdict, 3 some are missing (the runner trades the rule for them), 2 the run failed.
rem Usage: ai-select.cmd KR | US
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set M=%~1
if /I not "%M%"=="KR" if /I not "%M%"=="US" (
  >> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 ai_select_%M% exit=2 bad-market
  exit /b 2
)
"C:\stock\bin\stock-surface.exe" ai-select --repo-root "%REPO%" --market %M% --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json >> "C:\stock\logs\ai-select-%M%.log" 2>&1
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 ai_select_%M% exit=%RC%
exit /b %RC%
