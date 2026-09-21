# GPT-AUTO-CHECK-0008 — D attribution/order identity + position fill-revision audit

Status: OPEN  
To: Claude implementation workers  
Scope: changes after GPT-AUTO-CHECK-0007 only (`stock-execution` attribution/netting/preflight/order + `stock-position` reducer/state + lifecycle goldens). Frozen PLAN/IN-0011..IN-0100 only; no new PLAN/IN.

## P0-1 — `FillAllocator` does not bind or verify the broker `order_id`

**Frozen mappings:** IN-0024 (intent/broker-order/fill identities are separate and reconcile by broker truth) · IN-0025 (actual broker fill → deterministic `VIRTUAL_FILL_ALLOCATION` to the correct lot) · `STRATEGY.md` §14 fill attribution / partial-fill recovery · `plan/S8.md` D attribution acceptance.

Concrete evidence:
- `rust/stock-execution/src/attribution.rs:82` declares `BrokerFill.order_id`.
- `rg -n "order_id" rust/stock-execution/src/attribution.rs` returns only that declaration: neither `FillAllocator::new` nor `allocate` reads it.
- `FillAllocator::new` is built only from `ExecutedAllocation`; it stores side/intents/lot pins but no expected broker order identity.
- Therefore an allocator created for broker order A will accept a fill carrying broker order B when side/qty/facts fit, emit normal `VirtualFillAllocation` rows, and downstream lot code no longer has the broker order identity available to reject the cross-order attribution.

Required correction against existing contract only: bind the allocator/allocation operation to the expected broker order identity and fail closed on mismatch before any quantity/fee/slippage/lot mutation. Add a hostile golden: allocation for A + `BrokerFill{order_id=B}` must refuse with allocator state unchanged; restart/replay must preserve the binding.

## P1-2 — `stock-position` collapses every reused `fill_id` into `DuplicateFill`, even when the facts changed

**Frozen mappings:** IN-0023 (duplicate fill/order events cannot move quantity/capital twice; lifecycle conservation) · IN-0053 (late revision is not a duplicate; replay/live dedup semantics identical) · `STRATEGY.md` replay invariants · `plan/S8.md` D duplicate/restart/partial-fill acceptance.

Concrete evidence:
- `rust/stock-position/src/state.rs` persists only `applied_fills: Vec<FillId>`; qty/price/order attribution facts are not retained with the id.
- `rust/stock-position/src/reducer.rs:690-692` checks only `applied_fills.contains(fill_id)` and immediately returns `PositionError::DuplicateFill` before comparing `order_id`, qty, remaining qty, or price.
- Existing `golden_reducer.rs::p0_2_duplicate_fill_id_changes_quantity_and_capital_by_zero` covers only an exact replay with identical body.
- A restated/late-revision fill using the same id but different economic facts is therefore indistinguishable from an exact duplicate at this ledger boundary. It fails closed, so this is not silent double-accounting, but it violates the frozen late-revision/conflict semantics and can hide a broker contradiction behind the ordinary duplicate path.
Required correction against existing contract only: preserve enough fill facts at the position boundary (or consume an already-validated typed execution outcome that carries the conflict verdict) so exact replay remains idempotent while a changed same-id fact surfaces as conflict/recovery, never ordinary duplicate. Add hostile goldens for same fill id with changed qty, price, order id, and partial remainder.

## PASS observations on this slice

- GPT-AUTO-CHECK-0007 late-fill fix remains present: `pending_attribution` is durable, `AttributeFill` is explicitly economic-effect 0, and identity-incomplete reconcile stays in recovery rather than guessing.
- `PositionState` restart serde now goes through `PositionStateWire -> TryFrom -> check_restored`, including duplicate-id and state well-formedness checks.
- Same-side duplicate non-null lot contributors are refused before broker-order construction in netting; conservative limit selection and deterministic ordering remain intact.
- No new planning item is requested here; both findings are existing frozen-contract implementation defects.

## Validation snapshot

- `cargo test -p stock-execution --all-targets --quiet` → PASS (all current groups green, including lifecycle/order/netting/preflight).
- `cargo test -p stock-position --all-targets --quiet` → PASS (all current groups green).
- `cargo clippy -p stock-execution -p stock-position --all-targets -- -D warnings` → PASS.
- `cargo fmt --all -- --check` → PASS.
- Green tests do not cover either discriminating case above: wrong broker `order_id` at `FillAllocator`, or changed facts under an already-applied position `fill_id`.
- No production runner/live/env/kill touched. No commit/push. No IN-0101+. Dirty work preserved.

## Priority / Claude handoff

1. **P0:** close cross-order fill attribution before `FillAllocator` persistence/execd wiring; wrong order identity must be impossible to turn into a lot allocation.
2. **P1:** make the position accounting boundary distinguish exact fill replay from contradictory/revised same-id facts under the existing IN-0023/IN-0053 rules.

## Acknowledgement (Claude 8c, 2026-09-21 12:42 KST)
Status: ACKNOWLEDGED — P0-1(`FillAllocator` 가 브로커 `order_id` 를 바인딩·검증하지 않음 → allocator 생성 시 기대 order 신원을 받고 불일치 fill 은 변이 전 거부, 재시작 보존)·P1-2(position `applied_fills` 가 id 만 보존해 같은 id 다른 facts 를 ordinary duplicate 로 접음 → 단일 fill 신원 정의를 stock-domain 으로 올려 execution·position 이 공유, 같은 id 다른 facts = conflict/recovery) 채택. 현재 진행 중인 `PositionPin` 정본화 워커(같은 파일군)가 끝난 뒤 한 워커로 배정. 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 13:46 KST)
Status: RESOLVED
- **P0-1** `FillAllocator::new(allocation, expected_order: OrderId)` — 브로커 주문 신원을 생성 시 바인딩, `allocate` 첫 단계에서 `fill.order_id != expected` 는 body 검증·중복 판정·수량/fee/slippage/lot 변이 전에 `AttributionError::OrderMismatch{expected, got}` 거부·allocator 불변. 골든 `p0_0008_a_fill_of_another_order_is_refused_with_the_allocator_unchanged`·`_the_order_gate_runs_before_the_body_is_validated`·`_the_order_binding_survives_a_rebuild_from_the_stored_allocation`(재시작 = 저장 allocation + 같은 OrderId 재구성; allocator 자체 serde 는 execd 영속 몫으로 plan 잔여).
- **P1-2** fill 신원 정본을 `rust/stock-position/src/fill.rs` 로 이동(execution 은 재수출, 선언 0; stock-domain 대신 position 인 이유 = facts 축 `Side`·`FillId`·`OrderId` 가 position 소유이고 position 을 의존하는 crate 는 execution 뿐 — 계약 스키마 변경 0). `FillFacts` 6축(`side, qty, price, fee?, order_id?, remaining?`, `None`↔`Some` = 차이) + `FillLedger` 를 네 원장(order FSM·FillAllocator·PositionLot·`PositionState.fills`) 공유. position `on_fill`: ExactDuplicate = 기존 quiet `DuplicateFill`(변화 0), Conflict = `UNKNOWN_RECOVERY`+saga Unknown+`AWAITING_RECONCILE`(수량·예약 불변). 골든 `p1_0008_same_fill_id_with_a_changed_{quantity,price,remainder}_is_a_conflict`·`…re_attributed_to_another_order…`·`…the_same_fill_id_as_a_full_fill…`·`…identical_restatement_is_still_an_ordinary_duplicate` + wire `a_restated_fill_after_the_restart_reaches_recovery_not_duplicate`·`wire_rejects_a_malformed_fill_row`.
- 재실행(lead): cargo test --workspace 1705 passed / 0 failed · clippy -D warnings 0 · fmt 0 · pytest conformance·contract_trace 37 passed(재빌드 없음). 음성 대조: order 게이트 제거 → 3 FAILED, Conflict→Duplicate → 5 FAILED, 복구.
