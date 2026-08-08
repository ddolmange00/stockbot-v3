# SU-4b US Ownership and Operational Closure Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close every verifiable US company-analysis ownership/capital axis, preserve explicit unsupported results where no per-symbol public source exists, then regenerate AAPL and restart the read-only desk with runtime evidence.

**Status (2026-08-05): COMPLETED.** All seven tasks below were implemented and verified; the unchecked boxes are the original execution checklist retained as the plan record. Final evidence is recorded in `flow_V2/PLAN.md`, `us_flow/observe/README.md`, and `aibrain/state/STATUS.md`.

**Architecture:** SEC and FINRA remain fixed-host read-only providers with injected transports and pure parsers. Form 4 and structured Schedule 13D/G feed governance; SEC companyfacts feeds actual repurchase and dilution-proxy observations. Form 13F is a quarterly bulk corpus with a separate institutional-ownership contract and cache, never an investor-flow substitute. Per-symbol margin credit remains typed UNSUPPORTED because FINRA only publishes market aggregates.

**Tech Stack:** Python 3.11 dataclasses, urllib, SEC EDGAR JSON/XML/TSV ZIP, FINRA public files, pytest, Ruff, vanilla dashboard JavaScript.

---

### Task 1: Freeze the live failures and raw-document rule

**Files:**
- Modify: `tests/unit/test_finra_short.py`
- Modify: `tests/unit/test_sec_form4.py`
- Modify: `us_trade/observe/providers/finra_short.py`
- Modify: `us_trade/observe/providers/sec_form4.py`

- [ ] Add a failing test proving a latest RegSHO HTTP 403 may be skipped only when an older completed-session file succeeds; all-403 must remain a provider failure.
- [ ] Add a failing test with `primaryDocument=xslF345X06/form4.xml` and assert the archive request ends in `/form4.xml`, not the rendered XSL path.
- [ ] Run the two exact tests and record the expected failures.
- [ ] Normalize SEC primary documents to their basename and verify the parsed root is `ownershipDocument`.
- [ ] Distinguish an unavailable latest FINRA CDN file from persistent access denial without swallowing arbitrary errors.
- [ ] Re-run the provider tests to green.

### Task 2: Add structured Schedule 13D/G governance

**Files:**
- Create: `us_trade/observe/providers/sec_schedule13.py`
- Create: `tests/unit/test_sec_schedule13.py`
- Create: `tests/fixtures/sec_schedule13g_aapl.xml`
- Modify: `trade/shared/contracts/company_analysis.py`
- Modify: `trade/application/produce_us_company_analysis.py`

- [ ] Write parser tests for issuer CIK/CUSIP/security class, reporting person, aggregate shares, class percentage, voting/dispositive powers, event date and previous accession.
- [ ] Write amendment-chain tests proving absent amendment elements inherit prior state rather than becoming zero.
- [ ] Run the tests and observe import/API failures.
- [ ] Extend `MajorHolderChange` additively with event date, issuer CIK, CUSIP, security title, previous accession and rule/power provenance.
- [ ] Implement issuer-submissions discovery with `acceptanceDateTime <= pit_cutoff`, raw XML basename normalization, and modern structured Schedule 13D/G parsing.
- [ ] Merge Form 4 and Schedule 13 rows into one governance revision while leaving legacy unstructured schedules explicitly unsupported.
- [ ] Re-run the focused tests and producer round-trip tests.

### Task 3: Add actual repurchase and dilution-proxy observations

**Files:**
- Modify: `trade/shared/contracts/company_analysis.py`
- Modify: `us_trade/observe/providers/sec_edgar_client.py`
- Modify: `trade/application/produce_us_company_analysis.py`
- Modify: `tests/unit/test_company_analysis.py`
- Modify: `tests/unit/test_sec_edgar_client.py`
- Modify: `tests/unit/test_produce_us_company_analysis.py`

- [ ] Add failing contract tests for `RepurchasePeriod` and `DilutionProxy` round trips and currency/provenance validation.
- [ ] Add failing SEC fixture tests for `PaymentsForRepurchaseOfCommonStock`, repurchased-and-retired shares, basic/diluted weighted-average shares and anti-dilutive exclusions.
- [ ] Run the exact tests and confirm the new contracts/functions are absent.
- [ ] Add market-neutral, additive governance fields without changing KR DART event meanings.
- [ ] Preserve accession/filed provenance in `SecFact` and normalize quarter/YTD values without presenting cumulative amounts as a single quarter.
- [ ] Build actual repurchase observations and clearly labelled EPS dilution proxies; do not claim full CB/warrant/RSU potential dilution.
- [ ] Re-run contract, SEC and producer tests.

### Task 4: Add Form 13F bulk ownership without fabricating flow

**Files:**
- Create: `us_trade/observe/providers/sec_13f.py`
- Create: `scripts/ingest_sec_13f.py`
- Create: `tests/unit/test_sec_13f.py`
- Create: `tests/fixtures/sec_13f_submission.tsv`
- Create: `tests/fixtures/sec_13f_infotable.tsv`
- Modify: `trade/shared/contracts/company_analysis.py`
- Modify: `trade/application/produce_company_analysis.py`
- Modify: `trade/application/build_company_analysis.py`
- Modify: `trade/application/produce_us_company_analysis.py`

- [ ] Add failing parser tests for accession joins, PIT filing cutoff, `RESTATEMENT` replacement, `NEW HOLDINGS` supplementation, common-share filtering and manager aggregation by CUSIP.
- [ ] Add a failing contract test for a separate `InstitutionalOwnershipSnapshot` containing report period, publication cutoff, aggregate shares/value, manager count and top managers.
- [ ] Run the tests and observe the missing implementation.
- [ ] Implement a quarterly bulk ZIP cache with URL, downloaded-at, ETag/Last-Modified and SHA-256 manifest; never download the corpus inside a one-symbol request.
- [ ] Resolve target CUSIP only from verified structured Schedule 13D/G or an explicit cached identifier mapping; otherwise return a typed unsupported reason.
- [ ] Add a separate institutional-ownership loader/evidence section; keep `InvestorFlowSeries` empty because quarterly holdings changes are not trades.
- [ ] Ingest the current official corpus once and verify AAPL if a PIT-valid CUSIP and quarter are available.

### Task 5: Correct US UI semantics and explicit unsupported axes

**Files:**
- Modify: `dashboard/templates/desk.html`
- Modify: `tests/unit/test_dashboard_routes.py`

- [ ] Add failing render tests for structured 13D/G, 13F quarterly holdings, actual repurchase periods, dilution proxy and US credit-balance unsupported copy.
- [ ] Add a failing KR regression assertion that the dashboard reads `shares_vs_total_pct`, not nonexistent `dilution_pct`.
- [ ] Run the tests and observe the missing labels/field mismatch.
- [ ] Render each US axis with its real period/source and show 13F as holdings, not daily net buying.
- [ ] State that FINRA margin statistics are market aggregates and cannot populate a per-symbol credit series.
- [ ] Re-run dashboard route and inline JavaScript parse tests.

### Task 6: Verify code and regenerate live AAPL

**Files:**
- Modify: `flow_V2/PLAN.md`
- Modify: `us_flow/observe/README.md`
- Modify: `aibrain/state/STATUS.md`
- Generated: `data/observe/company_analysis/US_AAPL.json`
- Generated: `data/observe/surface_snapshot.json`

- [ ] Run all affected pytest files, Ruff, import smoke, `git diff --check`, cursor sync and `validate_state.py`.
- [ ] Run `.venv/bin/python scripts/analyze_stock.py --env-file env/trade.env --symbol AAPL --name 'Apple Inc.' --market US`.
- [ ] Assert order calls are zero and durable evidence is LIVE/STALE or carries a precise unsupported reason for each axis.
- [ ] Confirm short interest denominator provenance, RegSHO latest-public-date recovery, non-empty real Form 4 P/S when the source contains qualifying trades, and governance/capital observations.
- [ ] Update documents with code, live, and unsupported boundaries; never call the system a complete source for data that does not publicly exist.

### Task 7: Restart and verify the desk consumer

**Files:**
- Runtime only: `dashboard.app` process on `127.0.0.1:9101`

- [ ] Resolve the listening PID and verify its command is `python -m dashboard.app`.
- [ ] Send TERM, wait boundedly for exit, and fail if the old process remains.
- [ ] Run `.venv/bin/python scripts/ops/stock_desk.py --ensure --no-runner`; do not start the trading runner.
- [ ] Verify a new PID, port 9101 LISTEN, `/desk` HTTP 200 and `/api/ops` code-stale false.
- [ ] Verify `/api/surface` carries the same AAPL analysis ID/revision and source revisions as the durable file.
- [ ] Record the final runtime evidence and unresolved source-level limits.
