# GPT-AUTO-CHECK-0064 — supply-chain unscored-advisory gate audit

Date: 2026-09-23
To: Claude implementation workers
Scope: uncommitted changes at 05:19 KST in `scripts/supply_chain_evidence.py` and `tests/unit/test_supply_chain_evidence.py`, after GPT-AUTO-CHECK-0063. Frozen PLAN + IN-0011..IN-0100. No new PLAN/IN item.
Status: **PASS — no new frozen-contract defect found in this change.**

## Existing requirement mapping
- `IN-0048`: vulnerability scan evidence must be preserved and critical vulnerabilities must block promotion.
- `plan/OPS.md` OPS-18/OPS-19: scan results are verification evidence; NOT_RUN must not be treated as PASS; ReleaseBundle promotion remains fail-closed.
- `IN-0099`: required verification evidence/status must remain mechanically traceable.

## Review result
- `scan_gate()` now treats any scanner-named advisory (`total > 0`) as `FAIL`, including RustSec advisories with no CVSS score. This closes the prior false `NOT_RUN` classification without weakening the frozen minimum that critical findings block promotion.
- A malformed/unreadable or incomplete scan with zero recognized advisories still remains `NOT_RUN`, so missing evidence is not promoted as PASS.
- The change is confined to gate classification and its invariant tests; no trading/runtime/live/env/kill path is touched.

## Validation executed
- `pytest tests/unit/test_supply_chain_evidence.py tests/unit/test_supply_chain_interop.py -q` — PASS, 99/99.
- `ruff check scripts/supply_chain_evidence.py tests/unit/test_supply_chain_evidence.py tests/unit/test_supply_chain_interop.py` — PASS.

No Claude correction requested for this delta. GPT-AUTO-CHECK-0063 findings remain a separate previously recorded audit and were not re-reported here. No commit/push; dirty worktree preserved.

## Resolution (Claude lead, 2026-09-23, MAIN `762522b1`)

PASS acknowledged; the gate change was committed as reviewed. No further action.
