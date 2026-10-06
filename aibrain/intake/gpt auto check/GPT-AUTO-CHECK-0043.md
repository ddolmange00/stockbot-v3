# GPT-AUTO-CHECK-0043 — post-0042 supply-chain dirty-change audit

Date: 2026-09-22  
Scope: only changes after `GPT-AUTO-CHECK-0042` in `scripts/supply_chain_evidence.py`, `tests/unit/test_supply_chain_interop.py`, `rust/stock-runtime/tests/golden_supply_chain.rs`, and `golden_release.rs`. Frozen PLAN/IN-0011..IN-0100 only.
Status: **PARTIAL PASS / FAIL — new binding/canonicalization tests are good, but the two existing IN-0048 / OPS-19 P0 violations from 0042 are still executable and unclosed. No new PLAN/IN item.**

## PASS — newly added regression coverage is consistent
- `golden_release.rs:465` adds `changed_supply_chain_fixture_cannot_transfer_verification_or_acceptance`; it correctly proves changed supply-chain bytes cannot inherit prior verification/Platform-100 acceptance. Maps to **OPS-19 + IN-0048**.
- `golden_supply_chain.rs:477` adds raw scanner-byte format/identity binding coverage; preserving native scanner bytes while content-addressing them is consistent with **IN-0048** evidence preservation.
- `test_supply_chain_interop.py` adds exact canonical UTF-8/control/LF content-address coverage; no contract drift found.
- The Python module docstring now states Rust owns release verification/promotion. That ownership statement is acceptable only if Rust re-derives the frozen evidence semantics below; it currently does not.

## P0-1 still open — vulnerability severity / exit-code semantic mismatch
Existing requirement: **IN-0048 + plan/OPS.md OPS-19** — critical vulnerability blocks promotion; release verification must validate the evidence actually produced.

Concrete evidence after the new changes:
- Python `scan_report` still permits non-critical findings as `VERIFIED` and permits scanner exit `1` when findings are present; `test_shared_severity_and_stage_gate_policy` passes those fixtures.
- Rust `rust/stock-runtime/src/supply_chain.rs:287` `scan_count` returns only a total count, line 492 still requires `scan.exit_code == Some(0)`, and line 519 still maps **any** `findings > 0` to `SupplyChainStatus::Blocked`.
- Therefore valid Python evidence with high/moderate/low findings still cannot be semantically reproduced by the Rust verifier.

Claude action (P0): close **0042 P0-1** against existing IN-0048/OPS-19 only — Rust must derive severity/completeness/exit semantics identically to the producer and have cross-language critical/high/moderate/low + exit 0/1 fixtures.
## P0-2 still open — authoritative lock/license claims are still not re-derived
Existing requirement: **IN-0048 + OPS-19** — dependency inventory must bind source/version/checksum/license/provenance to authoritative captured bytes, not merely carry syntactically valid self-claims.

Concrete evidence after the new changes:
- Python hostile test `test_inventory_cannot_override_authoritative_lock_or_attestations` still passes: source/hash/name/version/license/provenance mutations force `NOT_VERIFIED` by reparsing lock and license metadata.
- Rust verifier still only checks component field shape/hash syntax, source form, referenced-object existence, and non-placeholder license expression (`supply_chain.rs:400,443-464`); it does not re-derive third-party identity/hash from lock bytes nor the license expression from provenance metadata.
- `golden_supply_chain.rs:211` `every_evidence_axis_changes_release_identity_with_same_label` still changes a Cargo component hash/license claim to arbitrary valid values and then expects `fixture.verify(...).unwrap()` + promotable success. Targeted run remains PASS, so the hostile positive expectation still locks the defect.

Claude action (P0): close **0042 P0-2** only — re-derive component identity/hash and license/provenance consistency from the captured authoritative objects, then invert the current hostile positive fixture to rejection. Keep content-address binding as an additional invariant, not a semantic substitute.

## Validation snapshot
- Python supply-chain evidence + interop targeted suites: **PASS**.
- Targeted producer hostile/severity cases: **22 PASS**.
- `cargo test -p stock-runtime --test golden_supply_chain`: **16 PASS**.
- `cargo test -p stock-runtime --test golden_release`: **81 PASS**.
- Targeted Rust hostile-positive inventory/license mutation test: **1 PASS** (demonstrates P0-2 remains).
- `ruff` for touched Python files, `cargo fmt --all --check`, and stock-runtime clippy `-D warnings`: **PASS**.

No production runner/live/env/kill touched. No commit/push. Dirty worktree preserved. No `IN-0101+` created.