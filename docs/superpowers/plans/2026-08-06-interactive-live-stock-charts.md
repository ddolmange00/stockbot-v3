# Interactive Live Stock Charts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the STOCK DESK static analysis canvas with a free interactive chart and add guarded KIS live one-minute candles for both KR and US symbols without moving credentials into the dashboard.

**Architecture:** The analysis worker owns KIS WebSocket credentials and writes a typed live-bar snapshot; the dashboard remains keyless and only reads that snapshot. A market-neutral minute-bar aggregator enforces identity, ordering, session, duplicate, partial-bar, and freshness rules. Lightweight Charts renders pinned historical bars plus live updates, while a separate optional TradingView widget remains a visual reference and never becomes decision evidence.

**Tech Stack:** Python 3.11, FastAPI, KIS REST/WebSocket, atomic JSON state, vanilla JavaScript, TradingView Lightweight Charts 4.x, pytest.

---

### Task 1: Lock the shared live-bar contract

**Files:**
- Create: `trade/application/live_chart_bars.py`
- Modify: `trade/shared/paths.py`
- Test: `tests/unit/test_live_chart_bars.py`

- [ ] **Step 1: Write failing tests** for KR/US minute bucketing, same-tick de-duplication, out-of-order rejection, session rejection, OHLCV aggregation, partial/completed state, and stale status.
- [ ] **Step 2: Run** `.venv/bin/python -m pytest tests/unit/test_live_chart_bars.py -q` and confirm failures are caused by the missing contract.
- [ ] **Step 3: Implement** `TradeTick`, `LiveMinuteBar`, `LiveChartBook`, atomic snapshot persistence, and `live_chart_bars_path()` with explicit market/timezone/session metadata.
- [ ] **Step 4: Re-run** the test file and confirm all cases pass.

### Task 2: Add verified KIS KR/US WebSocket parsing and reconnect policy

**Files:**
- Create: `trade/application/kis_live_chart_stream.py`
- Test: `tests/unit/test_kis_live_chart_stream.py`

- [ ] **Step 1: Write failing tests** from official `H0STCNT0` and `HDFSCNT0` field layouts for identity validation, timestamps, cumulative-volume deltas, heartbeat echo, subscription keys, and capped exponential reconnect delay.
- [ ] **Step 2: Run** `.venv/bin/python -m pytest tests/unit/test_kis_live_chart_stream.py -q` and confirm expected failures.
- [ ] **Step 3: Implement** pure parsers and subscription/reconnect helpers first, then the credential-bearing async client. Never log keys or approval tokens; malformed and cross-symbol frames are discarded with reasons.
- [ ] **Step 4: Re-run** parser and policy tests.

### Task 3: Wire the live stream into the existing analysis worker and keyless dashboard

**Files:**
- Modify: `scripts/ops/stock_analysis_worker.py`
- Modify: `dashboard/app.py`
- Test: `tests/unit/test_quote_routes.py`
- Test: `tests/unit/test_stock_desk_launcher.py`

- [ ] **Step 1: Write failing route and lifecycle tests** proving `/api/stock/chart/live` only reads disk, worker startup remains orderless, missing credentials degrade honestly, and the stream thread cannot block report/analysis work.
- [ ] **Step 2: Run the selectors** and confirm expected failures.
- [ ] **Step 3: Start one daemon stream supervisor** from the analysis worker, subscribe only to active-view markers, and expose the typed snapshot through the keyless route.
- [ ] **Step 4: Re-run route and worker lifecycle tests.

### Task 4: Replace the desk canvas with Lightweight Charts

**Files:**
- Modify: `dashboard/templates/desk.html`
- Test: `tests/unit/test_dashboard_routes.py`

- [ ] **Step 1: Write failing HTML/JavaScript contract tests** requiring Lightweight Charts, a chart container, zoom/scroll, crosshair, volume, MA series, price lines, live update polling, and KR/US color separation.
- [ ] **Step 2: Run the desk selectors** and confirm they fail against the Canvas implementation.
- [ ] **Step 3: Replace only the analysis chart**; retain the existing level/scenario assembly and historical `bar_set_id` route. Resample 1-minute data to 5/15 minutes without treating a partial bar as completed.
- [ ] **Step 4: Add an optional TradingView reference tab** clearly labeled external/visual-only, with no values fed back into decisions.
- [ ] **Step 5: Run the inline JavaScript syntax gate and affected dashboard tests.

### Task 5: Prove KR/US regression safety and measure free-feed quality

**Files:**
- Create: `scripts/probe_kis_live_chart_quality.py`
- Modify: `us_flow/observe/README.md`
- Modify: `flow_V2/observe/README.md`
- Test: `tests/unit/test_produce_kr_company_analysis.py`
- Test: `tests/unit/test_produce_us_company_analysis.py`

- [ ] **Step 1: Add an offline quality-probe test** for gap, duplicate, stale, and partial-bar metrics. The live probe itself is read-only and writes evidence; it never places orders.
- [ ] **Step 2: Run focused KR 005930 and US AAPL producer/chart tests**, quote route tests, dashboard JS syntax, and `git diff --check`.
- [ ] **Step 3: If credentials and the market session are available**, run a bounded read-only live probe and report observed coverage separately from offline test success. If unavailable, report live verification as pending rather than inferred.
- [ ] **Step 4: Record the implemented consumer path and the remaining SIP comparison gate; do not recommend a paid feed until measured free-feed quality fails a documented threshold.
