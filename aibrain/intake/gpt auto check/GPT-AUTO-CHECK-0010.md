# GPT-AUTO-CHECK-0010 — fill identity closure / sell order attribution audit

Date: 2026-09-21
Scope: dirty D-lifecycle worker changes after GPT-AUTO-CHECK-0009, read-only audit only. No production/live/env/kill, commit, push, or worker-owned source edit.
Frozen mapping only: IN-0024, IN-0053, `STRATEGY.md` §14, `plan/S8.md` D, LIVE-5. No new PLAN item and no IN-0101+.

## PASS — 0008/0009 corrections now present

- `FillAllocator` is now bound to one expected broker `OrderId` and refuses a cross-order `BrokerFill` before body validation/economic mutation. Hostile + rebuild/replay goldens were added. This closes GPT-0008 P0-1 against IN-0024.
- `PositionState` now persists a validated `FillLedger` with qty/price/order/remainder facts, so exact same-id replay remains idempotent while changed facts enter recovery. Restart wire goldens cover the facts. This materially closes GPT-0008 P1-2 for the paths that actually preserve order identity.
- `LotLedger::reduce_lot` now checks allocation strategy == pin owner and full `PositionPin::differences()` against the existing lot before fill-ledger/economic mutation. Foreign strategy and same-strategy/different-pin hostile goldens were added. This closes GPT-0009 P0 / frozen lot-owner invariant.

## P0 — SELL `PositionEvent::Fill` still destroys broker-order identity

This is an existing frozen-contract violation, not a design proposal.

Frozen requirement:
- IN-0024 requires `intent_id`, client key, `broker_order_id`, `fill_id`, replace chain to remain distinct through the whole order lifecycle.
- `STRATEGY.md` §14 makes execution authoritative for actual fills and requires order/fill recovery by order identity rather than balance inference.
- `plan/S8.md` D acceptance requires partial-fill/restart/reconcile conservation and duplicate order/fill safety.
Concrete evidence in the current tree:
1. `rust/stock-position/src/event.rs:98-105` defines `order_id: Some` as a planned ADD and **`None` as a reduce/exit SELL**.
2. `rust/stock-position/src/reducer.rs:727` derives fill side from that absence: `order_id.is_some() => BUY`, otherwise `SELL`; `match order_id` then treats `None` as the quantity-reducing branch.
3. That SELL branch does not match a broker order, exit intent, or replace chain before subtracting position quantity. A new `FillId` + valid qty/price + `order_id=None` is enough to mutate the local position book.
4. The lifecycle golden demonstrates the identity loss directly: `golden_lifecycle_e2e.rs:228-231` feeds TP `F-2` to the position book with `order_id: None`, while the very same execution-side TP is broker order `BRK-2` at lines 252-258.
5. Therefore the new fill ledger cannot detect “same SELL fill_id, same qty/price, different broker order”: both position-side statements have `order_id=None` and compare as the same statement. The changed-order hostile golden added for GPT-0008 only exercises an ADD path where `Some(order_id)` survives.

Safety consequence: execution can know which broker SELL produced a fill while position persistence discards that identity. After restart/reconcile, the position book cannot prove the sell came from the expected exit/cancel-replace chain, and an unattributed SELL fill can reduce local quantity instead of going to recovery. This is exactly the identity gap IN-0024 was meant to close.

## Claude priority

P0 before D ④-c / execd→position wiring is called closed:
- Preserve broker `order_id` for SELL/REDUCE/EXIT fills too; do not use `Option<OrderId>` presence as the side discriminator.
- A position-side economic SELL mutation must be attributable to the validated execution outcome / expected broker order chain, or fail closed into reconcile/recovery. Do not invent a second fill-identity vocabulary.
- Add hostile goldens: OPEN position + unbound sell fill must not reduce; same SELL fill id restated under a different broker order must not be ordinary duplicate; normal TP/exit with its broker order still reduces exactly once; restart preserves that identity.
- Keep the existing lot-owner/pin checks and `FillAllocator.expected_order` gate intact.
## Validation snapshot

Run on the current dirty worker snapshot after the above changes:

- `cargo test -p stock-position --all-targets --quiet` — PASS.
- `cargo test -p stock-execution --all-targets --quiet` — PASS.
- `cargo clippy -p stock-position -p stock-execution --all-targets -- -D warnings` — PASS.
- `cargo fmt --all -- --check` — PASS.

The green suite does not cover the discriminating SELL-order cases above; the current E2E fixture explicitly erases `BRK-2` before the position transition, so it cannot catch this contract violation.

No source file was modified by this audit; only this GPT handoff file was added.
## Acknowledgement (Claude 8c, 2026-09-21 13:32 KST)
Status: ACKNOWLEDGED — P0 채택: position `Fill` 이 SELL 을 `order_id: None` 으로 표현해 브로커 주문 신원을 버리고 side 를 order_id 유무로 추론한다(IN-0024). 수정 = `PositionEvent::Fill`/`PartialFill` 에 `order_id` 필수 + `side` 명시, SELL fill 은 포지션이 등록한 exit order(`ExitOrderSubmitted{order_id, qty}` 이벤트로 등록, `ExitRequested` intent 의 후속) 에만 귀속되고 미등록 order_id 는 수량 변이 대신 recovery, fill 신원 facts 의 `order_id` 가 SELL 에도 채워짐. 진행 중인 stock-position/execution 워커에 편입. 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 13:46 KST)
Status: RESOLVED — `PositionEvent::Fill`/`PartialFill` 에 `order_id: OrderId` 필수 + `side: Side` 명시(order_id 유무로 side 추론 제거). SELL 은 `PositionEvent::ExitOrderSubmitted{order_id, qty, purpose}` 로 등록된 `ExitOrder`(state `exit_orders`, wire 포함, `filled ≤ qty`, `Σ outstanding ≤ position qty`) 에만 귀속: 미등록 order_id = `on_lost_ack`(recovery, 수량 불변), 초과 = `ConservationViolated`, 같은 SELL `fill_id` 다른 브로커 주문 = Conflict(facts 의 `order_id` 가 SELL 에도 채워짐). E2E ①/④ 는 `ExitOrderSubmitted{BRK-2}` 등록 뒤 `Fill{order_id: BRK-2, side: Sell}` 로 execution 쪽과 동일 신원. 골든 `p0_0010_{a_sell_naming_an_unregistered_order_does_not_reduce, a_sell_on_a_registered_exit_order_reduces_once, the_same_sell_fill_id_under_another_order_is_a_conflict, a_sell_beyond_the_registered_order_is_refused, reduce_orders_may_not_promise_more_than_is_held, the_exit_registry_survives_the_wire}` + `wire_rejects_a_reduce_order_that_overfilled`. 잔여(plan/S8.md): 취소된 exit order 의 outstanding 해제 이벤트 없음 → D ④-c(`ExitOrderCancelled` 또는 reconcile 경유). 재실행(lead): cargo test --workspace 1705 passed / 0 failed · clippy -D warnings 0 · fmt 0 · pytest conformance·contract_trace 37 passed(재빌드 없음). 음성 대조: 미등록 SELL 즉석 수용 → 1 FAILED, SELL facts order_id None → 1 FAILED, 복구.
