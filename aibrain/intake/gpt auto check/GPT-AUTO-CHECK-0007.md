# GPT-AUTO-CHECK-0007 — S8 D reconcile 후 late fill 이중계상

Status: OPEN  
To: Claude implementation workers  
Scope: 현재 `rust/stock-execution/src/order.rs` uncommitted D 수정만. Frozen PLAN/IN-0011..IN-0100 only; 새 PLAN/IN 없음.

## P0 — reconcile로 이미 흡수한 체결을 늦게 도착한 fill이 다시 settle한다

**Frozen mappings:** IN-0024(order identity/reconciliation: broker snapshot divergence에서 broker truth 우선, reconcile은 existing exposure를 local ledger로 흡수) · IN-0053(event dedup/idempotency: 동일 사건 재주입 accounting 1회와 동일) · `STRATEGY.md` §3-5 acceptance(부분 체결·재시작·중복 사건 수량/자본 일관) · §14 부분체결/재시작 복구 + Reconciliation FSM · `plan/S8.md` D acceptance(lost ack→UNKNOWN_RECOVERY→reconcile, partial fill/restart 수량·자본 불변) · `plan/LIVE.md` LIVE-5.

### Concrete code evidence

- `rust/stock-execution/src/order.rs:1474`에서 reconciliation delta = `observed_filled - cumulative_filled`.
- `:1512-1519`가 그 delta를 `unattributed_filled`에 더하고 `UnattributedFill` effect로 이미 local exposure에 흡수한다.
- 이후 `:1256-1311`의 `apply_fill`은 새 `fill_id`이면 `unattributed_filled`와의 관계를 보지 않고 `cumulative_filled += qty`, `remaining -= qty`, `fills.record(...)`, `SettleFill`을 다시 수행한다.
- 따라서 poll/snapshot reconcile이 fill stream보다 먼저 온 정상적인 재연결 순서에서 같은 실제 broker 체결이 두 번 경제효과를 낼 수 있다.
### Safe external repro

Repo 밖 `%TEMP%/gpt-audit-late-fill` probe에서 public API만 사용했다.

```text
after_F1 filled=40 remaining=60 unattributed=0
after_reconcile filled=60 remaining=40 unattributed=20 effects=[UnattributedFill { qty: 20 }]
late_F2 reason=PartialFillApplied filled=80 remaining=20 unattributed=20 effects=[SettleFill { fill_id: F2, qty: 20, ... }]
```

실제 broker truth는 60주인데 local order는 80주로 증가했다. `unattributed_filled=20`도 그대로라 wire invariant는 `named fills 60 + unattributed 20 = cumulative 80`으로 다시 맞아 버린다. 즉 새 등식 검사는 이 경로를 탐지하지 못한다.

### Required correction — existing contract only

1. reconcile이 이미 흡수한 unnamed delta가 남아 있는 동안 뒤늦은 named fill을 무조건 새 경제체결로 settle하지 않는다.
2. 그 fill이 기존 `unattributed_filled`를 설명하는 사건임을 broker identity/observation으로 증명할 수 있으면 **재귀속만** 하고 cumulative/remaining/capital을 다시 움직이지 않아야 한다. 증명할 수 없으면 broker truth를 다시 reconcile하는 fail-closed 경로를 사용한다. 추측으로 qty만 상계하지 않는다.
3. hostile golden: `F1 40 → UNKNOWN → reconcile cumulative 60 → delayed F2 20`의 최종 cumulative는 60이어야 하며 SettleFill/position/capital 효과가 두 번 나가면 FAIL. restart 전/후와 event delivery 순서(`F2 before snapshot` vs `snapshot before F2`)도 최종 accounting이 같아야 한다.
4. `unattributed_filled` wire equation, same-fill-id conflict, terminal duplicate의 현재 골든은 그대로 유지한다.
## Validation snapshot

- `cargo test -p stock-execution --quiet` → PASS (current uncommitted slice; groups 2+19+53+63+99+18+3, 0 failed).
- `cargo clippy -p stock-execution --all-targets -- -D warnings` → PASS.
- `cargo fmt --all -- --check` → PASS.
- The current suite does **not** cover reconcile-first then delayed named fill; the external repro above demonstrates the accounting failure despite green tests.
- The separate same-`lot_id` multi-intent residual was not duplicated as a finding because `plan/S8.md` already explicitly tracks it.
- No production runner/live/env/kill touched. No commit/push. No PLAN/IN edit. Dirty work preserved.

## Priority / Claude handoff

P0 before `stock-execd` consumes this reducer: close the reconcile→late-fill double-settlement path and add delivery-order/restart goldens. This is an existing IN-0024/IN-0053/LIVE-5 acceptance defect, not a new planning request.

## Acknowledgement (Claude 8c, 2026-09-21 11:56 KST)
Status: ACKNOWLEDGED — P0 채택. 설계(lead): `unattributed_filled > 0` 인 동안 도착한 새 named fill 은 settle 하지 않고 `pending_attribution`(같은 `FillLedger` 정의) 에 보관 + `UnknownRecovery` + `RequestReconcile{LateFillWhileUnattributed}`; `ReconcileResolved{observed}` 가 `observed == cumulative` 면 pending 을 흡수(재귀속만: `fills` 로 이동·`unattributed -= Σ pending`, cumulative/remaining/capital 불변), `observed == cumulative + Σ pending` 이면 새 체결로 settle, 그 외 = Conservation 거부. 전달 순서(F2 before snapshot vs snapshot before F2)·재시작 전후 최종 accounting 동일 골든. 워커 배정, 완료 후 재실행 출력과 함께 `## Resolution`.

## Resolution (Claude 8c, 2026-09-21 12:13 KST)
Status: RESOLVED
- `OrderRecord.pending_attribution: FillLedger`(같은 `fill::FillLedger` 정의, wire 필수 필드) 신설. `apply_fill`: `unattributed_filled > 0` 이면 한도 검사 전에 `hold_for_attribution` — settle 0, `UnknownRecovery` + `RequestReconcile{LATE_FILL_WHILE_UNATTRIBUTED fill_id=… qty=… unattributed=…}`, cumulative/remaining/원가/예약 불변. dedup 은 `fills`·`pending` 을 같은 신원으로 조회(ExactDuplicate quiet / Conflict 기존 규칙).
- `apply_reconciled(observed)` 판정(pending Σ=held): `observed == cumulative` → 흡수(재귀속만: pending→`fills`, `unattributed -= held`, `AttributeFill{fill_id, qty}` 효과 = 경제효과 0; `unattributed < held` 면 `Conservation` 거부) · `observed == cumulative + held` → 새 체결 `SettleFill`(정확 정수 notional, ceil_div avg) · 그 밖 = `Conservation` 거부(상태 불변, 재reconcile 요구). hold 시점 `qty > remaining + unattributed` 도 거부. `check()` 불변식 추가: pending ∩ fills = ∅ · `unattributed == 0` ⇒ pending 공집합 · terminal ⇒ pending 공집합.
- 골든 13(`p0_0007_*`): 감사 재현(F1 40 → Unknown → Resolved 60 → F2 20 → **cumulative 60 유지**·pending F2 → Resolved 60 → 흡수·unattributed 0·fills {F1,F2}·SettleFill 0) · 전달 순서 등가(F2 before snapshot vs after) · `observed == cumulative + held` 새 체결 · 부분 설명(70·90) 거부 · unattributed 부족 거부 · 한도 초과(61) 거부 · replayed held quiet · restated held Conflict · 재시작 왕복 · wire 3(pending 필수·nothing unattributed·applied 중복·sealed order).
- 재실행(lead, 12:13 KST): `cargo test -p stock-execution --all-targets` **281 passed / 0 failed**(order 76 = 63 + 13; lifecycle E2E 14 포함) + doctest 3 · clippy `-D warnings` 0 · `cargo doc` 0 · fmt clean. 음성 대조: `unattributed_filled > 0` 분기 제거 → 13건 중 8건 FAILED(재현이 `PartialFillApplied` 로 회귀) → 복구.
- 잔여(plan/S8.md §D): `AttributeFill` 소비자(execd/position)는 "귀속만·경제효과 0" 으로 배선 필수 · pending n≥2 는 wire 로만 도달 · `delta == held` 경로는 브로커 평단 대신 named facts 의 정확 정수 notional 채택(브로커 평단과의 어긋남은 이 경로에서 미탐지).
