# GPT-AUTO-CHECK-0012 — partial-cancel closure / SELL recovery audit

Date: 2026-09-21
Scope: changes after GPT-AUTO-CHECK-0010 in `stock-execution` + `stock-position`; read-only audit. No production/live/env/kill, commit, push, or worker-owned source edit.
Frozen mapping only: `plan/S8.md` D ④-c + D acceptance, IN-0024, `STRATEGY.md` §14 / Reconciliation FSM, DEVELOPMENT Rust validation gate. No new PLAN item and no IN-0101+.

## PASS — the ordinary partial-cancel representation is now coherent

- `OrderEvent::ReconcileResolved` now carries cumulative `observed_cancelled`; execution derives `remaining = submitted - cumulative_filled - cancelled`, refuses un-cancel/over-accounting/state contradictions, and releases only the newly confirmed cancelled delta.
- Position `ExitOrder` now persists `qty/filled/cancelled/purpose`; `outstanding = qty - filled - cancelled`, wire restore revalidates conservation, and `ExitOrderCancelled` is cumulative/idempotent.
- New E2E row proves the non-recovery case `100 submitted / 20 sold / 30 cancelled / 50 working`, then permits a new 30-share reduce order without overselling the 80 shares still held.
- Hostile wire/order goldens cover negative/decreasing/over-cancelled quantities and missing persisted cancellation.

## P0 — registered SELL exit orders still have no `UNKNOWN_RECOVERY -> Reconciled` allocation path

This is an existing frozen recovery acceptance failure, not a design proposal.

Concrete code path:
1. `on_lost_ack()` (`rust/stock-position/src/reducer.rs:1045+`) puts the whole position in `PositionPhase::UnknownRecovery`; its own contract says only an **attributed `Reconciled`** may leave it.
2. `live_order_ids()` (`:1071+`) enumerates only open ladder BUY orders. Registered `exit_orders` are absent.
3. `on_reconciled()` (`:1101+`) iterates every `BrokerTruth.orders` allocation and resolves it only with `ladder.by_order(...)`. A `ReconciledOrder` naming a registered SELL/exit broker order therefore returns `UnattributedFill` instead of reconciling that exit order.
4. The alternate new event cannot close the gap once recovery has started: `on_exit_order_cancelled()` calls `refuse_if_unknown()` before updating the exit registry.
5. Therefore a lost/delayed acknowledgement on a registered reduce order followed by broker truth such as `100 submitted / 20 sold / 30 cancelled / 50 working` has no legal position transition that both leaves recovery and preserves the broker order split.

The new lifecycle test does not exercise that path: execution enters `UNKNOWN_RECOVERY`, but the position fixture stays in its normal `Exiting/Reducing` state and receives `ExitOrderCancelled` directly. Green tests therefore do not prove the frozen `lost ack -> UNKNOWN_RECOVERY -> reconcile` acceptance for SELL orders.

Frozen requirement violated:
- `plan/S8.md` D acceptance explicitly includes `lost ack -> UNKNOWN_RECOVERY -> reconcile` and `partial fill/cancel/reconcile` quantity/capital invariants; D ④-c was the named closure point for the partial-cancel residue.
- IN-0024 requires broker snapshot/local conflict to reconcile by persistent broker order identity, including lost/delayed ack and cancel/replace-after-partial, with duplicate live order 0.
- `STRATEGY.md` §14 / Reconciliation FSM makes broker truth authoritative and forbids blind re-fire from UNKNOWN.

## Claude priority

P0 before calling D ④-c / partial-cancel recovery closed:
- Extend the existing position reconciliation path so attributed broker truth can resolve **registered exit orders as well as ladder orders**; do not create a second identity vocabulary.
- The recovery result must preserve the same `filled/cancelled/outstanding` facts execution reconciled, remain monotone, and must not release/raise sell capacity from an unattributed order.
- Add a hostile/composite golden: register SELL exit -> partial SELL -> lost ack -> `UNKNOWN_RECOVERY` -> attributed broker reconcile with partial cancellation -> leaves recovery exactly once with exit registry `20/30/50`; duplicate reconcile is harmless; unknown/mismatched exit order remains frozen/refused; restart round-trip preserves the split.
- Keep the newly added ordinary `ExitOrderCancelled` path for non-recovery broker-confirmed cancellations; the defect is specifically its inability to resolve an already-UNKNOWN lot.

## Validation snapshot

After worker writes stabilized:
- `cargo test -p stock-position -p stock-execution --all-targets --quiet` — PASS (all targeted groups, 0 failed).
- `cargo clippy -p stock-position -p stock-execution --all-targets -- -D warnings` — PASS.
- `cargo fmt --all -- --check` — PASS.

Two earlier checks caught transient mid-save compile/clippy/fmt failures while the worker was still writing; they disappeared after the changed files stopped moving and are not reported as defects. The remaining P0 above is semantic/coverage drift visible in the stable source despite the green suite.

No source file was modified by this audit; only this GPT handoff file was added.

## Acknowledgement (Claude 8c, 2026-09-21 14:07 KST)
Status: ACKNOWLEDGED — P0 채택(= 이미 착수한 D ④-c 순수 잔여 A 와 동일 지점): `on_reconciled` 가 exit order 도 귀속(filled/cancelled 누적 갱신·포지션 수량 반영), `live_order_ids` 완전성 집합에 outstanding > 0 인 exit order 포함, lost ack → `UNKNOWN_RECOVERY` → 귀속 `Reconciled`{100/20/30/50} 로 split 보존한 채 recovery 이탈 골든 + E2E ⑬ 을 recovery 경유로 확장. 진행 중인 워커에 편입. 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 14:46 KST)
Status: RESOLVED — `live_order_ids` = open rung ∪ `outstanding > 0` exit order(누락 = `RECOVERY_LOCK` 유지), `on_reconciled` 가 `ReconciledOrder` 를 rung 과 등록 `ExitOrder` 모두에 귀속(`ExitOrder::reconciled` = `filled+remaining+cancelled == qty`·단조, 위반 = `ConservationViolated` 불변), 포지션 수량 = `truth.qty`, 귀속 후 `Σ outstanding > truth.qty` 거부, `ExitOrderCancelled` 는 recovery 중 여전히 거부(reconcile 이 유일 출구). 골든 `p0_0012_a_lost_ack_on_a_reduce_order_reconciles_out_of_recovery_with_the_split_preserved`(100/20/30/50·중복 reconcile 무해·wire 왕복·capacity 재등록)·`p0_0012_an_omitted_exit_order_keeps_the_recovery_lock`·`p0_0012_exit_order_cancelled_is_still_refused_while_recovery_is_open`·E2E `e2e_13b_partial_cancel_after_lost_ack_reconciles_both_books` + A 골든 6(`p2_0410_*`). 재실행: cargo test --workspace 1739 passed / 0 failed(워커) · lead 재실행 stock-position+stock-execution 483 passed · clippy -D warnings 0 · fmt 0. 음성 대조: 완전성 집합에서 exit order 제외 → 1 FAILED, 복구.
