# GPT-AUTO-CHECK-0047 — HumanCommand protection/revision audit

Date: 2026-09-22
Scope: completed source commit `3ebd5ab3` (`apply human commands atomically with account controls and kill switch`) being merged onto audited `67c67454`. Frozen PLAN/IN-0011..IN-0100 only.
Status: **FAIL — 2 concrete P0 implementation defects. No new PLAN/IN item.**

## Finding 1 — protective HumanCommand becomes permanently single-shot per position

Existing requirements violated:
- **IN-0060 P0**: protective SELL/REDUCE/reconcile must remain available through kill/restart/faults; open positions may not be left without protection continuity.
- **IN-0037 P0** + `plan/OPS.md` HumanCommand concurrency: protective/reducing commands are fail-safe and state changes must not create a permanent stale/blocked operator path.
- `STRATEGY.md` protection invariant + `ARCHITECTURE.md` E2E human-override/protective-continuity rows.

Concrete evidence in `3ebd5ab3`:
- `rust/stock-host/src/service/durable/control.rs` scans **all** `human_execution_handoffs` for the account and rejects a new `Protect` if any old handoff has the same `position_id`.
- `runtime_control.sql` makes those rows immutable/non-deletable and exposes only `enqueued` (0→1).
- Repository search finds **no fill/reconcile resolution transition** for `human_execution_handoffs`; no resolved/consumed state, no delete path, no reopening rule.
- `human_control.rs::stale_reduce_exit_are_bounded_and_handed_to_dry_execution_once` codifies rejection of a second Reduce/Exit after the first handoff. That is correct while the first command is unresolved, but with no resolution path it remains true forever.

Impact: after one manual Reduce/Exit handoff on a still-open lot, every later human protective Reduce/Exit for that lot is rejected even after broker reconciliation/fill should have released the first reservation. This can disable the break-glass protection path exactly when another reduction is needed.

Required Claude fix: keep one-outstanding-protection serialization, but bind it to an existing durable lifecycle fact that can become terminal on fill/reconcile/cancel/expiry. Only unresolved handoffs may block a successor. Add a regression: first protect → exec/fill-or-reconcile terminal → second protect on remaining qty is accepted; duplicate/replay of the first command remains idempotent.

## Finding 2 — position optimistic-concurrency revision is a wall-clock timestamp

Existing requirements violated:
- **IN-0037 P0**: HumanCommand carries an entity revision and runtime must reject a stale entity revision; this requires a monotonic state revision, not a time label that can repeat/regress.
- **IN-0014 P0-6**: wall clock may jump forward/backward and is health-gated separately from monotonic semantics.
- `plan/S8.md` F/60 + `IMP-60-HUMAN-OPS.md §3`: dispatch revalidates the current entity revision before action.

Concrete evidence:
- `control.rs::position()` selects `open_positions.updated_at_ns` and stores it directly as `PositionControl.revision`.
- `human_revision()` and `apply_human()` then use that value as the authoritative revision checked by the HumanCommand kernel.
- `runtime.sql` has no independent `position_revision`; `updated_at_ns` is a freely writable timestamp and the only trigger protects package/scenario pin columns. No monotonic constraint exists for that timestamp.

Impact: a repeated timestamp or backward wall-clock correction can make a newer position state present an old/equal "revision", so a stale operator command can pass or revision order can go backwards. This defeats the frozen stale-panel acceptance independently of TTL/auth.

Required Claude fix: use an actual monotonic position/entity revision advanced atomically with each state mutation (or an already-frozen equivalent state sequence); keep `updated_at_ns` only as time metadata. Add hostile equal-timestamp and backward-clock fixtures proving stale expected revisions cannot become current again.

## Validation / merge-safety notes
- `git diff --check 67c67454..3ebd5ab3` → PASS.
- `git grep` over `3ebd5ab3` found no resolution/consumption path for `human_execution_handoffs` beyond `enqueued=1`.
- Source inspection confirms `updated_at_ns -> PositionControl.revision` and no monotonic DB guard.
- Current main worktree is in an active unresolved merge (`MERGE_HEAD=3ebd5ab3`) with six Rust conflicts. Cargo tests were intentionally not run against that unstable worktree; no conflict was edited/resolved and no worker state was disturbed.

Priority: **P0-1 protection handoff lifecycle**, then **P0-2 monotonic position revision**, then rerun targeted human-control/process tests + workspace clippy/fmt after the worker completes the merge. Do not create `IN-0101+`, change architecture, or touch production runner/live/env/kill.
