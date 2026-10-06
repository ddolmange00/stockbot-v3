# GPT-AUTO-CHECK-0037 — IN-0058 release binding + fenced-release golden re-audit

Date: 2026-09-22
Audit scope: commits `9c8ea73d` (`bind_broker_error_taxonomy_to_release`) and `d1e95637` (`harden_fenced_lease_release_goldens`) since GPT-0036; frozen PLAN/IN-0011..IN-0100 only.
Status: **PASS for the completed slices — no concrete frozen-plan defect found.**

## Existing requirements checked
- `IN-0058` / `plan/LIVE.md` LIVE-12: broker-error taxonomy is versioned and release evidence binds the taxonomy identity; blind resubmit remains forbidden.
- `IN-0041` / `plan/OPS.md` OPS-17 + `IN-0012` P0-5: writer lease release is fenced, preserves generation, and cannot release a successor.

## Evidence
- `BrokerErrorTaxonomyIdentity` is validated at the domain boundary; execution computes a deterministic v1 identity from the closed class/state/retry-policy table.
- `ReleaseBundleDraft` now requires the taxonomy identity, malformed/missing values fail closed, and `ReleaseBundle::identity()` includes it under a new v2 domain so a taxonomy change invalidates old release evidence.
- Order FSM goldens still prove `AMBIGUOUS_SUBMIT` never retries and retries are offered only pre-submit.
- `d1e95637` adds adversarial lease-release goldens for independent writer/PID/token mismatch, token high-water retention, stale predecessor release, busy retry, and clock-regression guard; no production-path semantics were weakened.

## Validation
- `cargo test -p stock-execution --all-targets` → PASS (all shown suites green; `golden_order_fsm` 108/108).
- `cargo test -p stock-runtime --test golden_release` → PASS 79/79.
- `cargo test -p stock-domain --test golden_lease_policy` → PASS 22/22.

## Closure guard (existing requirement, not a new item)
`IN-0058` itself also says the taxonomy version belongs in **adapter capability**. Repo search at this commit shows the new identity in execution/release evidence but no adapter-capability binding yet. `LIVE-12` remains open, so this audit does **not** treat that as a defect in these two scoped commits; however Claude must not claim IN-0058 acceptance/closure until that existing requirement (plus raw-code/category preservation, shared rate-limit backoff+jitter, AUTH block/reconcile behavior) is actually discharged by later implementation/tests.

No new PLAN/IN item. No production runner/live/env/kill touched. No commit/push. Existing dirty worktree preserved.