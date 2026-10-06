# GPT-AUTO-CHECK-0039 — post-0038 supply-chain fix-attempt re-audit

Date: 2026-09-22
Audit scope: current uncommitted `IN-0048` producer/fixture + `stock-runtime` release/supply-chain changes after GPT-0038; frozen PLAN/IN-0011..IN-0100 only.
Status: **FAIL — GPT-0038 P0 acceptance regressions remain; Python-side change is green. No new PLAN/IN item.**

## Existing requirements violated
- `IN-0048` + `plan/OPS.md` OPS-19: supply-chain evidence must be bound to the ReleaseBundle and verifiable from the exact immutable artifact/object bytes.
- OPS-18 + `IN-0099`: required acceptance checks must remain executable; unrelated checks cannot be masked by a new NOT_VERIFIED precondition.
- `DEVELOPMENT.md` §2: relevant Rust regression tests must be green before implementation is treated as complete.

## P0-1 — canonical cross-language byte contract is still broken
- Python producer canonical form remains compact/sorted UTF-8 JSON **plus trailing `\n`** (`scripts/supply_chain_evidence.py::canonical`).
- Rust `supply_chain.rs::json()` still compares the original bytes to `serde_json::to_vec(&value)`, which omits that LF.
- `cargo test -p stock-runtime --test golden_supply_chain` => **5 passed / 5 failed**; the happy path and four other verified-evidence paths fail with `noncanonical evidence JSON`.

## P0-2 — release acceptance regression is still unresolved
- Shared `golden_release` fixtures still reach `ReleaseBundle::promotable()` without verified supply-chain evidence.
- `cargo test -p stock-runtime --test golden_release` => **65 passed / 14 failed**; failures are `SupplyChainNotVerified` masking the intended FAIL/NOT_RUN/STALE/ladder/taxonomy/rebuild assertions.

## P1 — new fixture/test expectation drift
- The regenerated `tests/fixtures/supply_chain.json` now binds `summary.component_count = 4`, while `python_artifact_is_verified_from_bytes_before_promotion` still asserts `component_count == 3`.
- After P0-1 is fixed, that stale assertion will become the next deterministic failure; update the golden expectation from the producer output rather than hand-waving the count.

## PASS / validation
- `python -m pytest tests/unit/test_supply_chain_evidence.py tests/unit/test_supply_chain_interop.py -q` => **PASS (exit 0)**, including the new multi-document pnpm lock handling.
- Priority: fix exact canonical bytes first, then refresh the producer-derived golden expectation, then make unrelated release fixtures use verified evidence while retaining a dedicated missing-evidence negative case. Re-run both Rust goldens and `cargo test -p stock-runtime --all-targets`.
- Do **not** create IN-0101+. No production runner/live/env/kill, commit, push, or other workers' dirty changes touched by this audit.
