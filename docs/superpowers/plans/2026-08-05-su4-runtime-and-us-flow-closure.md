# SU-4 Runtime and US Flow Closure Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the verified SU-4 gaps with regression-proof currency rendering, durable KR no-regression evidence, and honest US FINRA/SEC flow wiring without inventing unavailable 13F data.

**Architecture:** Keep `CompanyAnalysis` as the shared market-neutral contract. Add pure, injection-tested US provider adapters under `us_trade/observe/providers/`, translate them into existing `ShortInterestSnapshot`, `ShortFlowSeries`, and `GovernanceEvents` in the US producer, and leave structurally unavailable 13F investor flow explicitly `UNSUPPORTED`. The dashboard continues to consume only durable analysis snapshots.

**Tech Stack:** Python 3.11 dataclasses, urllib-based read-only clients with injected fetch functions, pytest, inline dashboard JavaScript, Ruff.

---

### Task 1: Lock KR currency and chart-unit regressions

**Files:**
- Modify: `tests/unit/test_company_analysis.py`
- Modify: `tests/unit/test_produce_kr_company_analysis.py`
- Modify: `tests/unit/test_dashboard_routes.py`
- Modify: `dashboard/templates/desk.html`

- [ ] **Step 1: Write a failing chart-source test**

Assert that `drawQuarterSeries` scales both revenue and operating profit through `periodKRW(p, value)` before axis calculations, rather than formatting raw contract values.

- [ ] **Step 2: Verify RED**

Run:

```bash
.venv/bin/python -m pytest tests/unit/test_dashboard_routes.py -k quarter_chart -q
```

Expected: failure because `drawQuarterSeries` currently maps raw `p.revenue` and `p.operating_profit`.

- [ ] **Step 3: Apply the minimal chart fix**

Change the chart data maps to:

```javascript
var revs=qs.map(function(p){ return periodKRW(p,p.revenue); });
var ops=qs.map(function(p){
  return p.operating_profit==null?null:periodKRW(p,p.operating_profit);
});
```

Use these normalized values for both scale and drawing coordinates.

- [ ] **Step 4: Add KR currency-gate regression cases**

Cover KRW match, USD mismatch, missing legacy currency, and KR producer `price_currency="KRW"` stamping. Assert PBR/BPS/PER/net-debt/interest-coverage values, not whole-file byte identity after additive schema fields.

- [ ] **Step 5: Verify GREEN**

Run the exact chart and KR selectors, then the complete affected test files.

### Task 2: Add FINRA pure parsers and read-only client

**Files:**
- Create: `us_trade/observe/providers/finra_short.py`
- Create: `tests/fixtures/finra_regsho_aapl.txt`
- Create: `tests/fixtures/finra_short_interest_aapl.csv`
- Create: `tests/unit/test_finra_short.py`

- [ ] **Step 1: Write failing parser tests**

Cover pipe-delimited RegSHO rows, FINRA consolidated short-interest CSV rows, malformed/non-finite rows, symbol filtering, date normalization, ascending deduplication, and partial-source failure.

- [ ] **Step 2: Verify RED**

```bash
.venv/bin/python -m pytest tests/unit/test_finra_short.py -q
```

Expected: import failure because the provider does not exist.

- [ ] **Step 3: Implement pure normalized records**

Expose typed records and parsers that preserve settlement/trade date, short quantity, total volume, and revision identity. Compute ratios only when the denominator is present and positive.

- [ ] **Step 4: Implement an injected read-only client**

The default transport is fixed-host GET only; tests inject byte/text fetchers. Network errors return source-specific absence to the producer and never fabricate zeroes.

- [ ] **Step 5: Verify GREEN**

Run the provider test file and Ruff for the new module.

### Task 3: Normalize SEC Form 4 without pretending 13F exists

**Files:**
- Modify: `us_trade/observe/providers/sec_edgar_client.py`
- Modify: `tests/unit/test_sec_edgar_client.py`
- Add fixtures only if an existing inline SEC fixture cannot represent submissions/XML cleanly.

- [ ] **Step 1: Write failing submissions/Form 4 tests**

Pin issuer submissions accession/document discovery, Form 4 XML ownership parsing, newest-first ordering, transaction sign, post-transaction shares, reporter identity, and explicit blank reasons for unavailable major-holder/treasury/dilution axes.

- [ ] **Step 2: Verify RED**

Run only the new SEC selectors and confirm the missing API/parser failure.

- [ ] **Step 3: Implement the smallest SEC extension**

Reuse the existing SEC contact/throttle/fetch injection. Do not add 13F or infer issuer-level institutional ownership from filer submissions.

- [ ] **Step 4: Verify GREEN**

Run the new selectors followed by all `test_sec_edgar_client.py` tests.

### Task 4: Wire US flow loaders into the producer

**Files:**
- Modify: `trade/application/produce_us_company_analysis.py`
- Modify: `scripts/analyze_stock.py`
- Modify: `tests/unit/test_produce_us_company_analysis.py`
- Modify: `tests/unit/test_analyze_stock_script.py`

- [ ] **Step 1: Write failing producer tests**

Inject FINRA and SEC clients. Assert `short`, `short_flow`, and Form 4-backed `governance` become pinned `LIVE` or honestly `STALE`; `ownership` and `investor_flow` remain `UNSUPPORTED` with a precise 13F corpus reason.

- [ ] **Step 2: Verify RED**

Run the new producer selectors and confirm current `UNSUPPORTED` output causes failure.

- [ ] **Step 3: Implement loader translation**

Translate FINRA short interest to `ShortInterestSnapshot`, RegSHO to `ShortFlowSeries.sale_rows`, and SEC Form 4 to `GovernanceEvents.insider_trades`. Preserve source dates, revisions, and normal reporting delay in evidence health.

- [ ] **Step 4: Wire default clients in the CLI**

Construct only read-only clients. Keep all transports injectable and keep order/account capabilities structurally absent.

- [ ] **Step 5: Verify GREEN**

Run producer and CLI tests; confirm no tests perform a real network request.

### Task 5: Make the dashboard and authority documents truthful

**Files:**
- Modify: `dashboard/templates/desk.html`
- Modify: `tests/unit/test_dashboard_routes.py`
- Modify: `flow_V2/PLAN.md`
- Modify: `aibrain/state/STATUS.md`
- Regenerate: `CLAUDE.md` cursor using the repository-owned sync command

- [ ] **Step 1: Write failing surface assertions**

Require US labels to distinguish FINRA daily short volume, FINRA semimonthly short interest, SEC Form 4, and unavailable 13F investor flow.

- [ ] **Step 2: Verify RED and update the renderer**

Use existing fields only; do not introduce a second US-only dashboard contract.

- [ ] **Step 3: Correct governance status**

Mark only implemented slices complete. State that real-provider smoke and service restart remain approval-gated and unverified in this session.

### Task 6: Final verification

**Files:**
- Verify all modified files and affected consumers.

- [ ] **Step 1: Run focused RED/GREEN evidence commands**
- [ ] **Step 2: Run complete affected test files**
- [ ] **Step 3: Run the relevant `aibrain/CHECKS.md` gate**
- [ ] **Step 4: Run Ruff on all changed Python files**
- [ ] **Step 5: Run `git diff --check` and inspect the full diff**
- [ ] **Step 6: Report runtime adoption separately**

Do not claim live adoption until a separately approved AAPL/005930 provider smoke, durable artifact regeneration, desk refresh, and runtime readback are all observed.
