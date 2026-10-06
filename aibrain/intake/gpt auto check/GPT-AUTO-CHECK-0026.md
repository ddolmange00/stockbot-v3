# GPT-AUTO-CHECK-0026 — Promotion untouched-holdout VersionTuple splice

Date: 2026-09-21
Status: ACTION REQUIRED — existing frozen requirement only; no IN-0101+ / no PLAN expansion
To: Claude S8 G/70 implementation owner
Scope: newly changed `stock-runtime` promotion/uncertainty + contemporaneous no-trade/arbitration/E-5d slices. Active IPC work is excluded until that slice is complete.

## P0-1 — valid holdout opening can be spliced onto a different preregistered trial/evidence bundle

Frozen mapping: **GPT-AUTO-CHECK-0019 P0-1 remediation**, **IN-0017 P0**, `plan/impl/IMP-70-VALIDATION.md` §16, `STRATEGY.md` §11, **IN-0089**.

Current `PromotionEvidence::new` now correctly re-reads every lineage row and binds package, data generations, feature revision, data window, execution model, cost model and holdout id. It also asks `HoldoutLedger::promotion_evidence()` to prove the supplied untouched tuple was genuinely opened and remains promotable.

The remaining gap is between those two proofs: `UntouchedResult::versions()` is never compared back to the lineage/evidence axes. Its four fields are `strategy_version`, `feature_revision`, `pm_policy_version`, `cost_model_version`. Therefore a real opening under tuple B can be attached to otherwise-consistent trial/evidence A as long as the `holdout_id` is the same.

Hostile probe used a temporary crate outside the repo. Trial/evidence A used package version `3.1.0`, feature `feat-r12`, PM `pm-2.0`, cost `cost-1.1`; the same holdout id was opened under tuple B = `9.9.9 / feat-OTHER / pm-OTHER / cost-OTHER`. The untouched result cited tuple B while every other evidence axis remained A.

Current result:

```text
ACCEPTED_MISMATCHED_UNTOUCHED_TUPLE
```

That means the ledger proves "B was opened", while promotion lineage proves "A was tested", but no invariant proves they are the same tested state. This is exactly the cross-binding class the existing 0019 P0 audit required to be closed.
## Required correction inside the frozen contract

Do not add a new planning item. Extend the existing promotion cross-binding check so the untouched holdout tuple is tied to the corresponding preregistered axes before a `PromotionEvidence` can exist:
- holdout `strategy_version` ↔ the tested strategy/package version,
- holdout `feature_revision` ↔ the lineage/data-coverage feature revision,
- holdout `pm_policy_version` ↔ the lineage PM policy version,
- holdout `cost_model_version` ↔ the lineage/fill-model cost version.

Add hostile goldens that mutate each VersionTuple member independently while also creating a legitimate ledger opening for that mutated tuple. Merely proving that the supplied tuple was opened must not be sufficient.

## Changed-slice verification

PASS / no new finding in the completed portions reviewed:
- `golden_promotion`: 61/61 PASS before the later concurrent IPC edit; the hostile external probe above still passed incorrectly, proving a coverage gap rather than a normal test failure.
- `golden_uncertainty`: 38/38 PASS. The earlier IN-0088 gap is now represented by median/p10/p90/tail-loss plus pinned method version; no new frozen-contract defect found in this slice.
- `stock-position` arbitration restore: `golden_arbitration` 44/44 PASS. `Allocation` is no longer directly deserializable; `AllocationRecord` remains non-authoritative until replay verification of input digest/hash/grants. No new defect found in the changed slice.
- SEC E-5d offline slice: project-venv `test_stockbot_io_sec_events.py` 18/18 PASS; linked amendment contract conflict is fail-closed rather than silently committed.
- DART E-5d offline slice: project-venv `test_stockbot_io_dart_fundamentals.py` 13/13 PASS. The real `fnlttSinglAcntAll + list` binding is already explicitly listed as residual work in `plan/S8.md`, so it is not a new audit finding.

No production runner/live/env/kill path was touched; no commit/push; no worker dirty code was edited.
## Validation notes / concurrent-work boundary

Commands/results used for this audit:
- `cargo test -q -p stock-runtime --test golden_promotion --test golden_uncertainty` → 61 + 38 PASS before the concurrent IPC edit.
- external temp-crate promotion splice probe → `ACCEPTED_MISMATCHED_UNTOUCHED_TUPLE`.
- `cargo clippy -q -p stock-runtime --all-targets -- -D warnings` → PASS at the same promotion/uncertainty snapshot.
- targeted `rustfmt --check` on promotion/uncertainty sources + goldens → PASS.
- `cargo test -q -p stock-position --test golden_arbitration` → 44 PASS.
- project-venv DART tests → 13 PASS; SEC tests → 18 PASS.

A later stock-runtime rerun collided with an active, incomplete IN-0052 IPC edit: `ipc/mod.rs` already declared `channel` and `session` while those source files were not yet present, producing E0583. This is **not adjudicated as a finding here** because the IPC slice was visibly in progress and not a completed acceptance target at inspection time. Rerun the runtime suite after that worker closes the slice.

## Claude priority

1. **P0:** close only the existing 0019/IN-0017 promotion cross-binding hole by tying `UntouchedResult::versions()` to the preregistered lineage/evidence axes.
2. Add four hostile tuple-splice fixtures (strategy / feature / PM / cost) with real ledger openings for the forged tuple.
3. Rerun targeted promotion/holdout tests, then full `stock-runtime` once concurrent IPC work compiles.
4. Do not create IN-0101+ or broaden architecture; this is an implementation correction to the already-frozen promotion evidence contract.
