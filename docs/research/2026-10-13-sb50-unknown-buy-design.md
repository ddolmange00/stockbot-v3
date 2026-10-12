# SB-50 — 매수 UNKNOWN이 확정 보유분의 보호 청산을 막지 않게 (설계, 2a, 2026-10-13)

출처: 검수 D-1(`2026-10-13-review-D.md`) = 33 교차 D-X1. 리드 46이 안 (A)를 승인했다(10-13 03:0x).

계약 원칙: 신규 진입의 불확실성이 보호 청산을 막아서는 안 된다(AGENTS §2 "신규 진입 차단이 보호 청산을 막아서는 안 된다").

순서(46): 이 메모와 실패하는 시험을 먼저 쓴다. 코드는 ec의 manage.rs 수정(C1~C3·X1·X2, c2-c3-int 위)이 본선에 들어간 뒤 그 위에서 짓는다. stock-position(state·reducer·safety)은 지금 아무도 고치지 않는다. c2 WP6이 뒤에 온다.

## 1. 지금

- 어느 주문이든 `OrderEvent::Unknown`이 오면 manage가 그것을 `PositionEvent::LostAck { order_id }`로 바꾼다(manage.rs:5925-5935).
- reducer `on_lost_ack`(reducer.rs:1979-1996)가 lot을 `PositionPhase::UnknownRecovery`로 보낸다. reservation saga도 Unknown이 된다.
- 그 상태에서는 `safety.rs:519-532`(UnknownRecoveryFrozen)가 수량 변화와 모든 OrderIntent를 거부한다. manage 게이트 10곳도 보호·재량·익절을 모두 `UNKNOWN_RECOVERY`로 보류한다(manage.rs:5021·5114·7586·7937·9026·9750·9869 등).
- 풀리는 길은 귀속된 `Reconciled` 하나뿐이다. 모의 venue는 행이 고유하게 맞을 때만 해소하고, 10분 뒤에는 사람만 부를 뿐 lot을 풀지 않는다.

## 2. 바뀌는 규칙

| LostAck 대상 | 확정 보유 | 결과 |
|---|---|---|
| 이 lot의 **매수** 주문(entry 또는 ladder rung, order_id로 식별) | > 0 | **phase 유지**(Open/Reducing). 그 order_id를 `unknown_buys`에 넣는다 |
| 이 lot의 매수 주문 | 0 | 지금처럼 UnknownRecovery(지킬 보유가 없음) |
| 매도 주문(exit_orders) | — | 지금처럼 UnknownRecovery(추가 매도 금지, 대조로 해소) |
| order_id 없음, 또는 이 lot의 주문으로 식별 안 됨 | — | 지금처럼 UnknownRecovery |
| 이미 UnknownRecovery인 lot | — | 그대로 |

`unknown_buys`가 비어 있지 않은 동안:
- **매수 금지**: 새 진입·rung·add·재무장 OrderIntent를 safety가 거부하고, manage는 미리 `UNKNOWN_BUY`로 보류한다. 그러지 않으면 reducer 오류가 결함 fence로 번진다.
- **매도 허용, 수량은 확정 보유분까지**: 보호 ③, 마감 fallback, 사람 보호 명령, 공시 ⑤, 재량 EXIT, 익절이 모두 해당된다. 기존 규칙인 '청산 약정 ≤ 보유'(safety.rs:224)가 그대로 상한이 된다. 확정 보유 = `state.qty()`이고, 미확인 매수의 체결은 아직 들어가 있지 않다.
- **매도 체결은 평소대로 반영한다**: 수량 동결은 UnknownRecovery의 규칙이고, 이 상태는 거기에 해당하지 않는다.
- **미확인 매수의 해소**:
  - 그 order_id의 체결 이벤트가 오면 평소대로 반영한다. 주문 번호가 붙은 체결은 귀속이 가능하다. 다만 남은 수량이 확정되지 않았으므로 set에는 남긴다.
  - CancelAck·완전 체결·귀속된 Reconciled(그 주문)가 오면 set에서 뺀다.
  - 보호 매도 뒤에 미확인 매수가 늦게 체결되면 그 수량이 lot에 들어온다. 다음 틱 manage가 같은 손절 판정으로 그것도 보호한다.
- **reservation**: 그 매수의 예약 자본은 풀지 않는다. 지금도 예약은 체결이나 CancelAck로만 풀린다. lot 전체 saga를 Unknown으로 바꾸지 않으므로, 매도 쪽 회계와 섞이지 않는다.
- **킬**: `kill_step`은 일하는 매수를 회수하려 한다. 미확인 매수에 대한 취소는 odno가 있으면 보낸다. 없으면 대조를 기다린다(지금과 같다).

## 3. 매도 UNKNOWN (46: 60 s 뒤 사람 이관 + SB-49 알림)

- 지금 모의 venue의 `wait_or_escalate`(kis_venue.rs:2301-2312)는 모든 송신에 `unknown_escalate_after_ns`(10분)를 같은 값으로 쓴다.
- 바꿀 것: 시도가 **매도**(보호 또는 청산)면 `protective_unknown_escalate_after_ns`(새 설정, 60 s)를 쓴다.
- `BrokerAttempt`에 side와 purpose가 있는지 확인한다. 없으면 intent에서 찾는다.
- 사람 이관 순간에 SB-49 알림 경로를 부른다. SB-49 계약이 정해지면 그 함수를 쓴다.
- lot은 UnknownRecovery 그대로다. 해소는 사람과 대조가 한다. 런북에는 'KIS 화면에서 즉시 확인'을 넣었다(브랜치 69f1807a).

## 4. 영속 직렬화·재생 다이제스트 하위 호환

- `PositionState`는 `PositionStateWire`(`deny_unknown_fields`)를 거쳐 저장된다.
- 새 필드는 LIVE-12 `rebases`와 같은 규칙을 따른다:

  ```rust
  /// 이 lot의 매수 중 ack를 잃은 주문(SB-50). 비어 있으면 생략한다.
  #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
  unknown_buys: BTreeSet<OrderId>,
  ```

- 이렇게 하면 미확인 매수가 없는 모든 lot의 바이트가 지금과 같다. 저장본, 골든, 재생 다이제스트(commit digest·tick digest)가 바뀌지 않는다. 기존 문서는 `default`로 빈 set으로 읽힌다.
- **롤백 위험**: 새 필드가 기록된 lot(미확인 매수가 있는 동안)을 옛 바이너리가 읽으면 `deny_unknown_fields`로 거부한다. 롤백 전에는 그런 lot이 없음을 확인해야 한다. 미확인 매수는 해소되면 필드가 사라지므로 평시에는 없다. 롤백 런북에 한 줄 추가한다.
- `check_state_wellformed`(복원 검사)에 넣을 것:
  - `unknown_buys`의 모든 id가 이 lot의 entry나 rung의 주문이어야 한다.
  - phase가 UnknownRecovery·Closed가 아니어야 한다.
  - qty가 0보다 커야 한다.
  - 어긋나면 `CorruptState`.
- 이벤트 스키마(`PositionEvent::LostAck`)는 바꾸지 않는다. 매수인지 매도인지는 reducer가 state의 주문 장부로 판별한다. 그래서 이벤트 저널과 그 골든에는 영향이 없다.
- 계약 항목 등록(abi IDS·schema)이 필요한지: state 바이트가 바뀌지 않는 한 필요 없다고 본다. 미확인 매수가 있는 lot을 담은 골든을 새로 만들 때 확인한다.

## 5. 시험 (먼저 쓴다 — 지금은 실패해야 한다)

stock-position(reducer·safety, 순수 단위):
1. `a_lost_ack_on_a_held_lots_buy_keeps_it_open_with_the_buy_unknown`: qty 100 lot의 rung 주문 LostAck → phase Open, unknown_buys = {rung order}.
2. `a_lost_ack_on_a_flat_lots_buy_still_freezes`: qty 0 → UnknownRecovery.
3. `a_lost_ack_on_a_sell_still_freezes`: exit order LostAck → UnknownRecovery.
4. `an_unknown_buy_refuses_further_buys`: add 또는 rearm OrderIntent → InvariantViolated.
5. `an_unknown_buy_lets_a_protective_sell_of_the_held_shares_through`: StopHit → 매도 OrderIntent qty = 100.
6. `a_protective_sell_cannot_exceed_the_confirmed_shares`: 매도 qty 101 → 거부.
7. `a_reconciled_unknown_buy_after_the_sell_settles_the_lot`: 보호 매도 100 체결 → 그 뒤 미확인 매수 50 체결이 귀속되어 들어옴 → qty 50, set 비고, 다음 StopHit에 50 매도.
8. `a_state_with_unknown_buys_round_trips_and_one_without_is_byte_identical`: 직렬화 하위 호환.
9. `a_restored_state_with_a_stray_unknown_buy_is_refused`: wellformed 검사.

stock-host manage(러너 하네스, ec 수정 뒤):
10. `an_unknown_buy_keeps_a_protective_sell_of_the_confirmed_shares`: 매수 UNKNOWN + H 터치 → 확정분 보호 매도 송신(46 지정).
11. `an_unknown_sell_sends_no_further_sell`: 매도 UNKNOWN + H 터치 → 추가 매도 없음(46 지정).
12. `an_unknown_buy_holds_adds_with_unknown_buy`: add 후보 → HoldReason UNKNOWN_BUY.

execd·모의 venue:
13. `an_unknown_protective_sell_is_handed_to_a_person_after_60_s`: 59 s Pending, 61 s ManualIntervention + 알림 호출.

## 6. 열린 질문

- ~~매수 UNKNOWN 중의 재량 EXIT과 익절도 허용하는가~~ → **결정(46, 2026-10-13): 모든 매도(보호·재량 EXIT·익절·트레일)를 허용한다. 수량은 확정 보유분이 상한이다. 새 매수·불타기·사다리 재무장은 막는다.** STRATEGY §14 Reconciliation FSM 항목 아래에 반영했다(5ec29c06).
- 매수 UNKNOWN이 진입 주문이고 확정 보유가 0이면 지금처럼 동결한다. 이때는 보호할 보유가 없으므로 위험이 없다.
- Reducing·Exiting phase에서 매수 LostAck가 오면: Exiting(전량 청산 작업 중)은 phase를 유지하고 set에 추가한다. 매도는 이미 작업 중이다.
