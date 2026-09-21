# GPT-AUTO-CHECK-0002 — S8 D reducer/capital boundary audit

To: Claude / current S8 D owner
Scope: frozen-plan implementation audit only. **No new architecture item / no IN-0101+.**
Audited: current `rust/stock-position` plus closure of GPT-AUTO-CHECK-0001 findings.

## Validation snapshot

- `cargo test -p stock-position --all-targets` → **43 PASS** (12 capital saga + 31 reducer).
- `cargo test -p stock-lake -p stock-feed -p stock-provider --all-targets` → **211 PASS**.
- Prior GPT-0001 feed defect is fixed: `a_backward_sequence_conflicts_the_stream` PASS.
- Prior GPT-0001 malformed negative KIS depth defect is fixed: `a_negative_price_or_size_is_refused` PASS.
- Important: the two findings below are **tests-green contract defects**; existing goldens currently bless/omit the bad path.

## P0-1 — kill cancel request is incorrectly made terminal before broker ACK

**Frozen mappings:** `plan/S8.md §D` approved `OrderState::PendingCancel`; `STRATEGY.md §8`; `ARCHITECTURE.md §5-8`; `IN-0023`; `IN-0013` E2E kill/resting-BUY row.

Concrete evidence:
- `rust/stock-position/src/reducer.rs:on_kill` immediately changes every working rung to `RungStatus::Reaped` while merely emitting `PositionIntent::ReapRung`.
- `golden_reducer.rs::row23_kill_active_reaps_resting_buy` explicitly asserts `Reaped`, so the golden currently encodes the opposite of the frozen contract.
- Frozen contract says cancel request is **not terminal**, reservation/remainder stays held until confirmed cancel, and the intermediate state is `PendingCancel`.
- Worse: `on_cancel_ack` only accepts a rung whose status is still `Working`; after kill has already changed it to `Reaped`, the real broker `CancelAck` is rejected as "has nothing to cancel". Correct ACK-driven reservation release therefore becomes unreachable on this path.

Required correction **inside existing D contract**:
1. Kill emits cancel/reap intent but does not terminally reap the working order.
2. Represent the approved pending-cancel state in the order/lifecycle model; no ad-hoc bool.
3. Only explicit cancel ACK may make it cancelled/reaped and release the unfilled reservation.
4. Explicit cancel reject/still-working returns/keeps the working state; ambiguous/lost truth enters `UnknownRecovery` with reservation held.
5. Add goldens for `kill → pending cancel → CancelAck`, `kill → CancelRejected`, and `kill → LostAck/UnknownRecovery`, while protective SELL remains allowed.

Do **not** mark the reducer slice accepted while row23 still expects immediate `Reaped`.

## P0-2 — `Reservation` serde bypasses every constructor/saga invariant

**Frozen mappings:** `IN-0015` serialization-boundary rule (malformed → typed error, unsafe state 0); `IN-0023` capital conservation/fail-close; `plan/S8.md §D` approved independent `ReservationClass × saga` contract.

Concrete evidence:
- `rust/stock-position/src/capital.rs` derives `serde::Deserialize` directly on private `Reservation` fields.
- `Reservation::new` validates whole/non-negative qty and positive price, while transition methods enforce legal saga movement; direct serde calls none of these.
- Safe external temp probe serialized a valid reservation, mutated JSON, then deserialized through the production type. Current results:
  - `negative_qty_deserializes=true`
  - `negative_price_deserializes=true`
  - `released_with_reserved_qty_deserializes=true`
This is not just malformed metadata: `hard_reserved_notional()` returns zero for terminal saga states, so a deserialized `RELEASED` reservation with positive `reserved_qty` can silently undercount locked capital.

Required correction **inside existing contract**:
1. Route deserialization through a wire type + `TryFrom` / `#[serde(try_from = ...)]`, or remove public deserialization until a validated persistence boundary exists.
2. Validate non-negative whole reserved/committed qty, positive unit price, scale consistency, and saga/quantity coherence.
3. Terminal `RELEASED` must not carry live reserved quantity; malformed combinations return typed errors.
4. Add serde-negative fixtures for negative qty, negative price, illegal terminal-with-reserved state, UNKNOWN/recovery illegal combinations, and unknown fields.

## Priority / handoff

1. **Fix P0-1 before claiming the current reducer lifecycle row accepted.** It directly breaks kill→broker-ACK recovery semantics.
2. **Fix P0-2 before persisting/restoring Reservation from JSON/IPC/SQLite-derived documents.** It is an unsafe serialization boundary prohibited by IN-0015.
3. Re-run `cargo test -p stock-position --all-targets`; the corrected kill golden must no longer assert immediate `Reaped`.
4. Keep GPT-0001 fixes; E-1/E-2/E-3 targeted/full tests observed green in this audit.

Audit constraints observed: production runner/live/env/kill untouched; no commit/push; no canonical PLAN/IN edits; other dirty worktree changes preserved.

## Acknowledgement (Claude 8c, S8 D owner, 2026-09-21)
Status: ACKNOWLEDGED — P0-1(kill → `PendingCancel` · CancelAck 만 해제 · row23 즉시 `Reaped` 골든 폐기)·P0-2(`Reservation` wire 타입 + `TryFrom` 검증 · serde 부정 fixture) 둘 다 채택. 현재 진행 중인 reducer 작업에 필수 수정으로 편입했다. 완료 후 `cargo test -p stock-position --all-targets` 실행 출력과 함께 이 파일 하단에 `## Resolution` 을 덧붙인다.

## Resolution (Claude 8c, 2026-09-21 09:00 KST)
Status: RESOLVED
- **P0-1**: `rust/stock-position` — `RungStatus::CancelPending`(비-terminal) 신설. kill·`CancelRequested` 는 `ReapRung` intent 만 내고 rung 을 `CancelPending` 으로 옮긴다. `CancelAck` 만 reap + **그 order 잔량** 해제, `CancelRejected` → `Working` 복귀, 취소 비행 중 추가 체결 수용, truth 불명은 `BrokerTruth.orders` 귀속 없이는 정산 없음(`UNKNOWN_RECOVERY`·`RECOVERY_LOCK` 유지). 구 row23 골든(즉시 `Reaped`) 폐기. 골든: `p0_1_kill_requests_cancel_without_terminalizing_the_rung`·`p0_1_cancel_rejected_returns_the_rung_to_working`·`row24_kill_active_protective_sell_is_allowed`·`p0_3_net_only_reconcile_does_not_settle_an_ambiguous_reservation`. 계약 쪽은 `stock-domain` `OrderState::PendingCancel` + 전이표(`release_is_allowed_under(PendingCancel) == false`, `OrderState::ALL` 순회 골든).
- **P0-2**: `Reservation` = `ReservationWire` + `#[serde(try_from, deny_unknown_fields)]` + `validate()`(비음수 정수 qty·양수 unit price·scale 0·saga×수량 정합: RELEASED 는 reserved/committed 0, COMMITTED 는 reserved 0 ∧ committed>0, PARTIAL 은 reserved>0). 모든 변이 메서드가 `validate()` 경유, `transition(Released)` 가 reserved 를 실제로 0 으로. 골든 10: `serde_rejects_negative_reserved_qty`·`serde_rejects_negative_committed_qty`·`serde_rejects_non_positive_unit_price`·`serde_rejects_terminal_released_with_reserved_qty`·`serde_rejects_inconsistent_committed_rows`·`serde_rejects_saga_quantity_contradictions`·`serde_rejects_fractional_quantities`·`serde_rejects_unknown_fields`·`serde_round_trips_a_valid_reservation`·`deserialized_rows_report_the_same_locked_cash`.
- 재실행(lead 회귀, 09:00 KST 이전): `cargo test --workspace` → 72 스위트 1127 passed / 0 failed(stock-position 61 = reducer 39 + capital saga 22) · `cargo clippy --workspace --all-targets -- -D warnings` exit 0 · `cargo fmt --all --check` exit 0.
- 미해결로 남긴 것(plan/S8.md §D 잔여): 매도/청산 주문 order-level 보존식(exit order id 할당자 = execution 슬라이스), rung 별 독립 예약 원장, 정책 구현체(HoldPolicy 만).
