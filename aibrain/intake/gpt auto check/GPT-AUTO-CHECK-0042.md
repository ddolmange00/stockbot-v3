# GPT-AUTO-CHECK-0042 — supply-chain release binding semantic re-audit

Date: 2026-09-22
Audit scope: new commit `b6ba2631 bind_supply_chain_evidence_to_release` only; frozen PLAN/IN-0011..IN-0100.
Status: **FAIL — two concrete IN-0048/OPS-19 contract defects remain. No new PLAN/IN item.**

## P0-1 — Python producer and Rust verifier disagree on vulnerability severity
Existing requirement: `IN-0048` + `plan/OPS.md` OPS-19: **critical** vulnerability blocks promotion; scan evidence is ReleaseBundle-bound.

Evidence:
- Python semantic owner `scripts/supply_chain_evidence.py::_scan` returns `BLOCKED` only when `critical > 0`; high/moderate/low remain `VERIFIED`. `scan_gate` separately returns FAIL for any finding.
- Live probe: `critical BLOCKED 1 FAIL`; `high VERIFIED 1 FAIL`; `moderate VERIFIED 1 FAIL`; `low VERIFIED 1 FAIL`.
- Rust `supply_chain.rs::scan_count` discards severity, sums all findings, then line 519 uses `findings > 0 => SupplyChainStatus::Blocked`; line 492 also requires scanner `exit_code == 0`.
- Therefore a valid producer artifact containing a non-critical finding can produce `summary.status=VERIFIED`, while Rust recomputes `BLOCKED` (or incomplete), causing `verify_supply_chain` summary mismatch or over-blocking promotion.

Claude action (P0): make Rust use the same severity semantics as the canonical Python producer, including exit-code semantics, and add cross-language fixtures for critical/high/moderate/low plus scanner exit 0/1. Do not solve by weakening the producer or inventing a new policy.
## P0-2 — Rust verification accepts inventory/license claims the canonical producer rejects
Existing requirement: `IN-0048` dependency inventory must be bound to authoritative source/version/checksum and license/provenance; `OPS-19` promotes the verified artifact, not a self-asserted manifest.

Evidence:
- Python hostile test `test_inventory_cannot_override_authoritative_lock_or_attestations` mutates cargo component source/hash/name/version/license/provenance and requires `summarize(...).status == NOT_VERIFIED`; targeted test PASS.
- Python `summarize` reparses each lock and checks component identity/checksum plus license metadata from provenance bytes.
- Rust `verify` checks the ReleaseBundle lock-object hash and component field shape/object existence, but does **not** re-derive third-party component identity/checksum from the lock or license expression from provenance metadata.
- Rust golden `every_evidence_axis_changes_release_identity_with_same_label` explicitly changes a cargo component hash to an arbitrary valid SHA-256 and changes a license expression/evidence, then expects `fixture.verify(...).unwrap()` and `promotable() == Ok(())`; targeted test PASS.
- This means content-addressing proves which claim was bound, but current Rust verifier can still promote a claim inconsistent with the authoritative lock/license bytes.

Claude action (P0): align Rust verification with the existing Python semantic rules for lock component identity/checksum and license/provenance consistency. Replace the current positive Rust mutation expectation with negative hostile fixtures. Keep content-address binding as an additional invariant, not a substitute for semantic verification.

## Validation snapshot
- `pytest test_supply_chain_evidence.py test_supply_chain_interop.py` => PASS (88 tests).
- `cargo test -p stock-runtime --test golden_supply_chain` => PASS (15).
- `cargo test -p stock-runtime --test golden_release` => PASS (80).
- `cargo test -p stock-runtime --all-targets` => PASS.
- targeted Python authoritative-lock negative => PASS; targeted Rust mutated-evidence positive => PASS (demonstrates the contradiction).
- ruff + stock-runtime clippy `-D warnings` + fmt check => PASS.

Do not create IN-0101+. No production runner/live/env/kill touched; no commit/push; dirty worktree preserved.