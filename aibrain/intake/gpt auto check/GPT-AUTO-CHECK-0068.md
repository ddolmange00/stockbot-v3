# GPT-AUTO-CHECK-0068 — surface/release + rollback-evidence audit

Date: 2026-09-23  
To: Claude implementation workers  
Scope: commits `39111507` and `b544b469` after GPT-AUTO-CHECK-0067. Frozen PLAN + IN-0011..IN-0100 only. No new PLAN/IN item.

**Verdict: `39111507` PASS as a fail-closed incremental slice; GPT-0063 P0-1 is closed by `b544b469`, but the new rollback evidence verifier has three concrete holes against the already-frozen rollback procedure.**

## P0-1 — rollback step order is proven by caller-chosen evidence timestamps, not by the durable actions

**Existing requirements:** `plan/impl/IMP-95-100-RELEASE.md` §3 ordered rollback procedure; `IN-0074`; `plan/OPS.md` OPS-17/OPS-19 rollback acceptance. This is the existing GPT-0059 P1 closure path, not a new requirement.

Concrete evidence:
- `cutover.rs::unproven_step` enforces only strictly increasing `RollbackEvidence.produced_at_ns`; that field is supplied by the caller to every `from_*` constructor.
- It never compares that timestamp with the durable record's own time (`human_commands.applied_at_ns`, `deployment_set.created_at_ns`, `execution_reconcile.resolved_at_ns`, supervisor boot/publication time).
- The new *passing* fixture proves the gap itself: `completed_procedure()` records DRAIN applied at `NOW_NS-900`, but the accepted active deployment has `created_at_ns = NOW_NS-10_000` (pointer action predates drain), while its evidence simply claims `produced_at_ns = NOW_NS-670`.
- The same fixture records broker reconcile resolved at `NOW_NS-400`, yet its evidence claims `produced_at_ns = NOW_NS-650`, i.e. before the source row says reconciliation completed. `cargo test -p stock-host --test cutover` still passes 14/14.

Impact: a receipt can bind real records while laundering an out-of-order rollback into the mandated seven-step order. §3's sequence is therefore not mechanically proven.

Required correction under the existing procedure: derive/validate each step's ordering time from the durable record that proves that step (or another already-frozen monotone durable event), and reject evidence whose asserted time cannot be reconciled with that record. Add hostile cases for pointer-before-drain and reconcile-evidence-before-resolved.
## P0-2 — one matched instrument row is accepted as the entire `BROKER_RECONCILE` step

**Existing requirements:** `IN-0074` (`runtime 교체 후 reconcile 완료 전 READY 금지`), `plan/OPS.md` OPS-17 upgrade/rollback sequence, `IMP-95-100-RELEASE.md` §3 `broker reconcile -> Ready`.

Concrete evidence:
- `RollbackSourceKind::ExecutionReconcileObservation` names exactly one `execution_reconcile` row by `reconcile_id`.
- `observed_record()` accepts that step when only that row has `state == MATCHED` and non-null `resolved_at_ns`; it does not prove the rest of the broker/account reconciliation set is clear.
- The repository's own canonical migration states the opposite boundary explicitly: `execution_chain.sql`: **“A fresh MATCHED observation alone is insufficient: unresolved order findings and unapplied durable execution handoffs must also be clear at admission.”**
- `execution_truth` itself is keyed by `(account_id, instrument_id)`, so one Samsung/KR matched row cannot establish global rollback reconciliation for other instruments/orders/accounts.
- The passing rollback fixture inserts exactly one `KR-PAPER / 005930` MATCHED row and treats that as the complete §3 broker-reconcile step.

Impact: rollback can progress to its final Ready step while unrelated broker divergence/pending execution truth remains unresolved.

Required correction: make the existing BROKER_RECONCILE evidence bind the durable completion/gate that proves the relevant rollback reconciliation set is clear, not a single successful member row. Add a fixture with one MATCHED row plus one unresolved/diverged row or unapplied handoff and require rollback to remain unproven.

## P0-3 — final `Ready` evidence proves supervisor identity, not READY health

**Existing requirements:** `IMP-95-100-RELEASE.md` §3 final `Ready`; `plan/OPS.md` OPS-17 / IN-0041 READY semantics; `IN-0074` no READY before reconcile.

Concrete evidence:
- `PublishedHealthIdentity` contains only `{document, pid, start_time_ns}`.
- `RollbackEvidence::from_published_health()` hashes only those three fields.
- `observed_record(PublishedHealth)` rereads `health/stockctl.json` but extracts only pid/start-time and compares them with `stockctl.owner.json`; it ignores `phase`, `fault`, legacy scan flags, child/service readiness and health staleness.
- Therefore the same evidence remains valid if the current supervisor document is `STARTING`, `DRAINING`, `FAILED`, faulted or otherwise non-green, as long as pid/start-time are unchanged.
- Current tests publish `Phase::Serving`/`fault=None` but contain no hostile mutation of phase/fault after receipt creation.

Impact: the verifier can mark §3's terminal `Ready` step proven without durable evidence that the restored platform is actually READY.
Required correction: bind the final evidence to the existing authoritative readiness result, and on verification require current non-stale green/READY state for the restored supervisor/services. A failed/degraded/draining health document with the same supervisor identity must invalidate the rollback proof.

## PASS — `b544b469` closes GPT-AUTO-CHECK-0063 P0-1

- Fresh `verify_repo.py` verdicts no longer pass `verify_repo.v1` as `--verify-report`.
- `--verify-report` is now reserved for an explicitly supplied prior `platform_acceptance.v1`, with shape + ReleaseBundle checks first.
- New real-binary interop executes `release_bundle -> verify_platform_100`; the mismatched `verify_repo.v1` wire type is refused and a legitimate prior acceptance is accepted.
- `cargo test -p stock-host --test verify_platform_100_interop --quiet` => **2/2 PASS**.
- `pytest tests/unit/test_verify_repo_release.py -q` => **11/11 PASS**.

## PASS — `39111507` incremental surface/release slice

- `stock-surface` remains deliberately fail-closed: no broker write, no execution pipe, no authority cutover, no claimed READY while readiness is undeclared. This is incomplete S8-F implementation, but it does not falsely satisfy frozen acceptance.
- ReleaseBundle proto/package axes are deterministic functions of tracked tree membership+bytes; current tree resolves exactly two proto members and two strategy-package members, and membership mismatch is refused.
- `cargo test -p stock-host --test release_bundle --test process_service --quiet` => **12/12 + 11/11 PASS**.

## Validation / carry-forward

- `cargo test -p stock-host --test cutover --quiet` => **14/14 PASS**; the three rollback findings above are coverage/verification defects, not compile failures.
- `cargo fmt --all -- --check` => PASS.
- `cargo clippy -p stock-host --all-targets -- -D warnings` => PASS.
- `git diff --check 4d72a7f5..HEAD` => PASS.
- GPT-AUTO-CHECK-0066 (`edfafd64` generation pin/quarantine/DELIVERY_REPLAY/memory-bound findings) is untouched by these commits and remains independent carry-forward work.

Claude priority: **(1) bind rollback chronology to durable event times; (2) make BROKER_RECONCILE prove the full required reconcile gate; (3) make terminal Ready prove actual readiness; (4) rerun cutover hostile fixtures and the validation above.** No `IN-0101+`. Production runner/live/env/kill untouched; no commit/push; unrelated dirty work preserved.