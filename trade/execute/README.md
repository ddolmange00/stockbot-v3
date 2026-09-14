# trade/execute — 주문 집행·정합

승인된 진입/청산 의사결정을 **브로커 주문**으로 바꾸고, 브로커 진실과 로컬 상태를 맞춘다. 이 저장소에서 상태를 바꾸는 브로커 호출이 존재하는 유일한 자리다.

```
EntryDecision / ManageResult
   → entry_freeze_gate(신규 진입만 동결 · 청산은 통과)
   → order_state_machine(주문 수명 권위) + order_sidecar(주문별 부가 상태)
   → BrokerOrderClient  ─┬─ kis_order_client (라이브, 4중 게이트)
                         └─ shadow_broker    (결정론 체결 시뮬)
   → order_reconciler(브로커가 진실) ← kis_holding_view / broker_order_view
```

## 모듈

| 파일 | 역할 | 주요 진입점 | 소비자 |
|---|---|---|---|
| `broker_order_client.py` | 주문을 내는 4개 메서드만 들어올린 구조적 타이핑 seam(Protocol) | `BrokerOrderClient` | order_loop |
| `kis_order_client.py` | 게이트된 submit/cancel/replace — KIS로 상태변경 요청을 보내는 **유일한 모듈** | `KisOrderClient`, `OrderGateError`, `OrderAck` | order_loop, broker_order_client |
| `shadow_broker.py` | paper 루프용 결정론 체결 시뮬레이터 | `PaperBroker`, `PaperFill`, `PaperBrokerParams` | order_loop, shadow_lifecycle, trade_journal_sink, position_factory, 나머지 execute 모듈 |
| `order_state_machine.py` | 단일 브로커 주문의 권위 있는 수명주기 | `OrderStateMachine`, `OrderState`, `OrderRecord` | order_loop, observe_loop, order_reconciler, kis_holding_view |
| `order_sidecar.py` | 주문별 부가 레지스트리(상태기계가 안 갖는 맥락) | `OrderSidecarRegistry`, `OrderSidecar` | order_loop |
| `order_reconciler.py` | 로컬 `OrderRecord` vs 브로커 리포트 대조 → 불일치 분류·조치 | `Reconciler`, `ReconcileFinding`, `MismatchCause` | order_loop, observe_loop |
| `broker_order_view.py` | 브로커측 주문 스냅샷(정합 seam 계약) | `BrokerOrderView`, `BrokerOrderStatus` | order_reconciler, kis_holding_view |
| `kis_holding_view.py` | KIS 모의투자 잔고에서 주문별 브로커 뷰를 추론 | `build_paper_broker_views`, `build_paper_entry_view`, `build_paper_exit_view` | order_loop, observe_loop, order_sidecar |
| `position_ownership.py` | 봇이 열지 않은 보유(외부/고아) 분류 | `classify_holdings`, `OwnershipStatus`, `OwnershipReport` | order_loop, observe_loop |
| `entry_freeze_gate.py` | 신규 진입 동결 ∧ 청산 허용 불변식을 가진 게이트 | `evaluate_gate`, `GateDecision`, `union_blocked_symbols` | order_loop, observe_loop |

## 계약·불변식

- **발주 유일 지점**: 상태를 바꾸는 KIS 요청은 `kis_order_client.py` 한 파일에만 있다.
- **4중 방어**: ①발주 게이트(`KIS_ENV=prod` ∧ `ENABLE_TRADING` ∧ `CONFIRM_LIVE_TRADING`, 기본 잠김) ②kill_switch ③risk 단일 초크포인트 ④발주 지점 1곳. 셋 중 하나라도 빠지면 클라이언트가 **구성조차 되지 않는다**(fail-closed).
- **entry-block ∧ exit-allow**: 무엇이 잘못돼도 신규 진입만 얼리고 보호 청산은 절대 막지 않는다.
- **브로커가 진실**: 로컬 상태기계는 캐시다. 체결 판정은 발주 응답이 아니라 정합(reconcile)에서 온다.
- **never assume flat**: submit 예외는 주문을 UNKNOWN(BLOCKING)으로 남기고 정합이 소유한다 — 성공/실패를 추정하지 않는다.
- 표면(discord·dashboard)은 이 패키지를 import 할 수 없다(`tests/unit/test_process_boundary.py` 정적 강제).

## 상태 파일

이 패키지는 `trade/shared/paths.py`를 직접 호출하지 않는다. 주문 원장·런타임 상태의 영속은 호출부가 소유한다 — `trade/manage/position_store.py`(`runtime_state.json`)와 `trade/infra/runtime/order_loop.py`(모드 파티션).

## 테스트

`tests/unit/` 중 `trade.execute` 를 import 하는 파일 21개 — `test_order_state_machine.py`, `test_kis_order_client.py`, `test_kis_order_records.py`, `test_shadow_broker.py`, `test_entry_freeze_gate.py` 계열. 경계 강제는 `tests/unit/test_process_boundary.py`.

## 알려진 한계

- `kis_holding_view`는 KIS 모의투자가 주문별 리포트를 주지 않기 때문에 **잔고에서 추론**한다 — 실계좌 경로와 정확도 특성이 다르다.
- `order_sidecar`의 (symbol, strategy) 축은 미배선 호출부에서 `None`으로 떨어져 symbol 축 폴백을 쓴다.
