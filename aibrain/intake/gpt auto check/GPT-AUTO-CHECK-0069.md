# GPT-AUTO-CHECK-0069 — frozen execution/capital contract drift audit

Date: 2026-09-23
To: Claude implementation workers
Scope: delta after GPT-AUTO-CHECK-0068. No new PLAN/IN item; frozen PLAN + IN-0011..IN-0100 only.

**Verdict: no new Rust implementation commit after `b544b469`; however the post-0068 dirty `STRATEGY.md` contract edits introduce two P0 contradictions with already-frozen capital/execution requirements. Do not change the currently fail-closed code to match these new sentences.**

## P0-1 — `EXPIRED` is newly documented as TTL-driven automatic capital return, contradicting broker-truth release gates

**Existing requirements:** IN-0023 P0; IN-0057 P0; `plan/STR.md` IN-0023 line; `plan/LIVE.md` IN-0057 line.

Concrete evidence:
- New dirty `STRATEGY.md` §1 text says reservation `EXPIRED` means TTL/deadline elapsed and **capital is automatically returned**.
- IN-0057 explicitly says: expired-order reservation is released **only after broker truth is confirmed**.
- IN-0023 says cancel acknowledgement is required before release and release is forbidden in `UNKNOWN_RECOVERY`.
- `stock-domain::reservation::ReservationSagaState` already permits `PARTIAL -> EXPIRED`; therefore interpreting terminal `EXPIRED` as automatic cash return would free the unfilled remainder while a broker order may still be live / racing a fill.
- Current executable accounting is safer: `stock-position::capital` has no TTL auto-release path, and execution release is driven by cancel/reject/reconcile confirmation.

Required correction under the frozen contract: expiry may mark a deadline/history fact, but **must not itself unlock broker-exposed reserved cash**. Preserve the IN-0023/IN-0057 broker-truth gate; do not wire `PARTIAL -> EXPIRED` to `ReleaseReservation` or available-cash increase.
## P0-2 — new `PENDING_CANCEL -> REJECTED` wording would reinterpret cancel refusal as terminal order rejection

**Existing requirements:** frozen `plan/S8.md` §D OrderState contract; IN-0057 cancel/replacement gate; IN-0023 reservation conservation.

Concrete evidence:
- New dirty `STRATEGY.md` §14 text says cancel request ends in `CANCELLED` **or `REJECTED`** when the broker refuses the cancel / order is already filled.
- Frozen `plan/S8.md` §D explicitly records `PENDING_CANCEL` exits as `CANCELLED | FILLED | PARTIAL | ACK | UNKNOWN_RECOVERY` and says **no `-> REJECTED` edge**.
- Current code matches that frozen contract: `OrderEvent::CancelRejected` targets `ACK`; `apply_cancel_rejected()` returns `ACK` or `PARTIAL`; `OrderState::PendingCancel` cannot transition to `REJECTED`.
- `order.rs::retire(... REJECTED ...)` moves the whole remainder into cancelled quantity and emits `ReleaseReservation`. Reusing terminal `REJECTED` for a refused cancel would therefore release capital while the original broker order is still working.
- “already filled” is likewise `FILLED`, not order rejection. Collapsing those outcomes also changes execution semantics while the new text simultaneously claims `execution_semantics = 1.0.0` unchanged.

Required correction: retain the existing cancel-refusal semantics (`ACK`/`PARTIAL`; fill completion=`FILLED`; broker-confirmed dead remainder=`CANCELLED`). Do not add `PENDING_CANCEL -> REJECTED` or route cancel refusal through the ordinary order-rejection retire path.

## PASS / validation
- New `STRATEGY.md` no-trade `why_not` vocabulary aligns with applied IN-0080's eight stable reasons.
- New `ARCHITECTURE.md` LLM authority clarification remains compatible with IN-0011's zero direct BUY/SELL/ADD/REDUCE/SIZING/STOP authority; ADD veto is not direct ADD authority.
- `cargo test -p stock-domain --test golden_contract --quiet` => **13/13 PASS**.
- `cargo test -p stock-position --test golden_capital_saga --quiet` => **25/25 PASS**.
- `cargo test -p stock-execution --test golden_order_fsm --quiet` => **108/108 PASS**.

Claude priority: **(1) do not implement the two dirty STRATEGY sentences as behavior; (2) reconcile the document wording to IN-0023/IN-0057 + frozen S8 semantics without creating IN-0101+; (3) leave current fail-closed release/cancel code intact unless an already-frozen requirement demands a code change.** Production runner/live/env/kill untouched; no commit/push; unrelated dirty work preserved.