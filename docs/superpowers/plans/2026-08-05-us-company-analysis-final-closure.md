# US Company Analysis Final Closure Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the final US company-analysis placeholders with PIT-safe SEC filing metadata and 10-K Item 1 source text, correct stale semantic copy, and prove durable/runtime adoption without inventing unavailable KR-equivalent data.

**Architecture:** A shared read-only SEC submissions client will parse issuer filing metadata once per analysis and feed disclosure, Form 4, Schedule 13D/G, and latest-10-K discovery. A separate pure HTML parser will extract the actual Item 1 Business section into bounded source excerpts. Existing market-neutral contracts gain only additive provenance fields; unavailable per-symbol US margin and daily investor-flow axes remain explicit unsupported capabilities.

**Tech Stack:** Python 3.11 dataclasses and stdlib `HTMLParser`, SEC EDGAR submissions JSON and archive HTML, pytest, Ruff, vanilla dashboard JavaScript.

---

### Task 1: Freeze market-neutral filing provenance contracts

**Files:**
- Modify: `trade/shared/contracts/company_analysis.py`
- Modify: `tests/unit/test_company_analysis.py`

- [x] Add failing round-trip tests proving business and disclosure facts can carry an SEC accession/form/source URL without weakening existing DART receipt validation.
- [x] Run the exact tests and observe missing additive fields.
- [x] Add optional `source_url`, `form_type`, and filing item provenance with strict HTTP(S)/tuple validation.
- [x] Re-run contract tests to green.

### Task 2: Build one PIT-safe SEC submissions authority

**Files:**
- Create: `us_trade/observe/providers/sec_submissions.py`
- Create: `tests/unit/test_sec_submissions.py`
- Modify: `us_trade/observe/providers/sec_form4.py`
- Modify: `us_trade/observe/providers/sec_schedule13.py`

- [x] Add failing tests for acceptance-time fencing, filing form/item preservation, archive URLs, and newest-first ordering.
- [x] Add failing reuse tests showing Form 4 and Schedule 13D/G share the submissions payload used by disclosure/10-K discovery.
- [x] Implement typed filing parsing over SEC recent submissions with exact accession-directory URLs.
- [x] Inject the shared client into Form 4 and Schedule 13 clients without changing their raw-document semantics.
- [x] Re-run provider tests to green.

### Task 3: Add SEC disclosures and 10-K Item 1 business facts

**Files:**
- Create: `us_trade/observe/providers/sec_company_filing.py`
- Create: `tests/fixtures/sec_10k_item1_aapl.html`
- Create: `tests/unit/test_sec_company_filing.py`
- Modify: `trade/application/produce_us_company_analysis.py`

- [x] Add failing tests for deterministic 8-K item labels/risk levels and periodic/proxy filing titles.
- [x] Add failing HTML tests that reject the table-of-contents Item 1 and extract the substantive Item 1 section only, stopping at Item 1A.
- [x] Implement bounded, full-span source excerpts with accession, form, filed timestamp, and SEC archive URL provenance; do not LLM-summarize or manufacture Korean facts.
- [x] Wire disclosures and SEC business as primary; use Finnhub profile only as a labelled fallback when no PIT-valid 10-K is available.
- [x] Re-run parser and US producer tests to green.

### Task 4: Correct US dashboard semantics

**Files:**
- Modify: `dashboard/templates/desk.html`
- Modify: `tests/unit/test_dashboard_routes.py`

- [x] Add failing render tests for SEC business/disclosure source links and USD `CAP_ONLY` peer semantics.
- [x] Render source provenance without changing KR DART links.
- [x] Remove stale SEC/동종순위 placeholder copy; retain only the narrower filing-native approval/full-potential-dilution boundary.
- [x] Re-run route and inline JavaScript parse tests.

### Task 5: Prove live, durable, and runtime closure

**Files:**
- Modify: `flow_V2/PLAN.md`
- Modify: `us_flow/observe/README.md`
- Modify: `aibrain/state/STATUS.md`
- Generated: `data/observe/company_analysis/US_AAPL.json`
- Generated: `data/observe/surface_snapshot.json`

- [x] Run affected tests, the 005930/005380 economic no-regression gate, Ruff, `git diff --check`, cursor sync, and aibrain validation.
- [x] Run live AAPL analysis and assert SEC disclosures/business are LIVE, all existing US live axes remain LIVE, and order calls remain zero.
- [x] Verify every remaining unsupported section is an intentional no-public-equivalent capability rather than an implementation placeholder.
- [x] Restart only `dashboard.app` with `--ensure --no-runner`; verify PID 72491→5824, HTTP 200, code stale false, durable analysis identity parity, and runner still off.
- [x] Update SSOT documents with observed counts and source-level limitations; do not claim missing official data exists.
