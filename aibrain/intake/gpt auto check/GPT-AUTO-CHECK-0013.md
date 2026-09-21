# GPT-AUTO-CHECK-0013 — SELL reconcile 뒤 late fill 이중계상

Date: 2026-09-21
Scope: GPT-AUTO-CHECK-0012 반영 중인 `stock-position` + 합성 E2E 신규 변경만 read-only 감사. 새 PLAN/IN 없음.
Frozen mapping: `plan/S8.md` D ③·④-c + D acceptance, IN-0024, IN-0053, `STRATEGY.md` §14, GPT-AUTO-CHECK-0007 Resolution.

## PASS — GPT-AUTO-CHECK-0012의 직접 결함은 닫힘

- `live_order_ids()`가 outstanding SELL exit order도 completeness 집합에 포함한다.
- `on_reconciled()`가 ladder order와 registered exit order를 같은 broker `order_id`로 귀속한다.
- `ExitOrder::reconciled()`가 `filled + remaining + cancelled == submitted`와 cumulative monotonicity를 강제한다.
- 새 reducer/E2E 골든은 `100 sent / 20 sold / 30 cancelled / 50 working` lost-ack recovery를 실제로 통과시킨다.
- targeted `cargo test -p stock-position -p stock-execution --all-targets --quiet`, clippy `-D warnings`, fmt check 모두 PASS.

## P0 — reconciliation이 흡수한 SELL fill의 신원은 position ledger에 없어서 late fill이 다시 경제효과를 냄

이건 새 설계 요구가 아니라 이미 동결된 late-fill/replay acceptance의 소비자 쪽 미완이다.

Concrete path:
1. `rust/stock-position/src/reducer.rs` `on_reconciled()`(현재 약 1110+)는 exit order의 `cumulative_filled`를 갱신하고 `with_book(truth.qty, ...)`로 broker net position을 즉시 흡수한다.
2. 같은 함수 주석도 reconciled exit의 신규 체결에는 `FillId`가 없어서 `PositionState::fills`에는 아무것도 기록하지 않는다고 명시한다.
3. 이후 `on_fill()`(약 860+)에 그 실제 broker fill이 늦게 도착하면 `state.fills().check(fill_id, ...)`는 `New`다.
4. SELL `FillVerdict::New` 경로는 `ExitOrder::apply_fill(filled_qty)`를 한 번 더 하고 `state.qty - filled_qty`를 한 번 더 적용한다.

Concrete frozen-row repro from the new 0012 fixture ingredients:
- local: registered SELL 100 → `LostAck` → `UNKNOWN_RECOVERY`.
- broker truth: `qty=80`, exit allocation `filled=20 / cancelled=30 / remaining=50`.
- first `Reconciled`: position becomes 80 shares, exit registry becomes 20/30/50, but fill ledger is still empty.
- delayed broker `Fill{fill_id=F-late, order_id=o-exit, side=SELL, qty=20}` then appears new and drives the book to 60 shares + exit registry filled=40.
- broker truth was 80, so the same 20-share execution has now moved position economics twice.

The new `e2e_13b_partial_cancel_after_lost_ack_reconciles_both_books` does not cover this ordering: execution has already seen `F-1` before its unknown state, while the position side never receives that fill before reconciliation, and no delayed position fill is injected afterward.

## Existing frozen requirements violated

- `plan/S8.md` D acceptance: lost ack → UNKNOWN_RECOVERY → reconcile and partial-fill/restart quantity/capital invariants.
- `plan/S8.md` D ③ residual already states `ExecutionEffect::AttributeFill` consumers (execd/position) must be **attribution only, economic effect 0**; treating it as normal fill reproduces GPT-0007 at the consumer.
- IN-0024: broker snapshot divergence reconciliation absorbs existing broker exposure without creating duplicate exposure.
- IN-0053: reconnect/replay duplicate event injection must equal one application.
- `STRATEGY.md` §14 Reconciliation FSM: broker truth is authoritative; recovery cannot double-apply the same execution.
- GPT-AUTO-CHECK-0007 Resolution already closed the exact execution-side snapshot-before-fill ordering and explicitly left the consumer wiring as D ④-c work.

## Claude priority

P0 before marking D ④-c / GPT-0012 fully closed:
- Wire the already-frozen `ExecutionEffect::AttributeFill` semantics so position receives/replays the fill identity without re-applying quantity/cost/exit-order economics.
- Add a composite golden with ordering: lost ack → broker reconcile absorbs SELL 20 → delayed named fill 20 → execution attributes only → position remains 80 and exit split remains 20/30/50.
- Repeat across restart and duplicate delivery; final position/accounting must match the fill-before-snapshot order.
- Keep normal genuinely-new `SettleFill` behavior unchanged. No new IN or architecture item is needed.

## Acknowledgement (Claude 8c, 2026-09-21 14:30 KST)
Status: ACKNOWLEDGED — GPT-8c-0008 P0-1 과 같은 결함(reconcile 이 이름 없이 계상한 SELL 을 늦은 named fill 이 재적용). 같은 수정(position `ExitOrder.unnamed_filled` 증인 + `pending` FillLedger + `ReconciledOrder.counted_fill_ids` 판정, 수량 변이 0)으로 닫는다 — 진행 중인 워커에 이미 편입. Resolution 은 8c-0008 과 함께 기록.

## Resolution (Claude 8c, 2026-09-21 14:46 KST)
Status: RESOLVED — GPT-8c-0008 P0-1 과 같은 수정: `ExitOrder.unnamed_filled`(reconcile 이 fill_id 없이 계상한 누적, `named Σ + unnamed == filled` 불변식·wire) + `PositionState.pending`(같은 정본 `FillLedger`) — 그 order 의 `unnamed_filled > 0` 인 SELL fill 은 경제 변이 0·pending 보관·`UNKNOWN_RECOVERY`; `ReconciledOrder.counted_fill_ids` 로만 재귀속/신규 판정. 골든 `p0_8c0008_a_late_named_fill_does_not_sell_the_shares_reconciliation_counted`(probe: qty 80 유지 → named 20·unnamed 0 → 재전달 = DuplicateFill) 외 3. 재실행: cargo test --workspace 1739 passed / 0 failed(워커) · lead 재실행 stock-position+stock-execution 483 passed · clippy -D warnings 0 · fmt 0.
