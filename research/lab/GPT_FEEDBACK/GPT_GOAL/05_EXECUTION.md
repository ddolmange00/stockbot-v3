# 05 EXECUTION — Discussion Baseline

현행 목표: 주문표·체결·왕복비용을 명시하고 shadow/live parity를 유지. 계획에는 부분체결, 응답유실, 중복응답, 재시작, unknown fail-closed, 미체결 BUY 취소, live_dry_run, 실잔고/주문/취소 조회가 포함된다.

## 책임
ENTRY/PM의 intent를 broker 주문으로 안전하게 변환하고 fill 결과를 ledger로 반환.

## 입력/출력
Input: side, qty/notional, allowed price band, urgency, expiry, scenario/position ID.
Output: submitted/ack/partial/fill/cancel/reject/unknown + actual fees/slippage/timestamps.

## 상태 초안
`INTENT → PREFLIGHT → SUBMITTED → ACK → PARTIAL → FILLED | CANCELLED | REJECTED | UNKNOWN_RECOVERY`

## 원칙
- signal logic과 broker adapter 분리.
- idempotency/reconciliation로 중복주문 방지.
- stale quote/spread/market lock은 명시적 defer/block.
- 비용은 backtest와 live 양쪽에 같은 정의로 반영.
- unknown 상태는 주문을 재발사하기 전에 reconcile.

## 토론 필요
order type 선택, chase/cancel-replace, partial-fill policy, broker별 retry/backoff, KR/US 차이.


## MASTER EXTRACT — Execution Authority / Safety
Execution만 broker submit/cancel/reconcile 및 실제 fill authoritative state를 소유한다. Entry/PM/LLM/Graph는 직접 broker state를 진실로 확정하지 않는다.

향후 authority mode는 `REPLAY / SHADOW / LIVE_DRY_RUN / LIMITED_LIVE / PRODUCTION_LIVE`를 지원할 수 있게 계약을 둔다. 초기 목표는 전체 전략 SHADOW이며 promotion은 operational gate와 strategy/validation gate를 분리한다.

실계 전환 시 반드시 하위 계약에서 다룰 항목: partial fill, response loss, duplicate response/event, cancel race, restart recovery, broker/account reconciliation, unknown order state, idempotent submit, available cash/NAV SSOT.
System fault는 무조건 기존 position 청산으로 연결하지 않는다. decision-unsafe broker/order state에서는 신규 위험행동을 제한하고 reconciliation/recovery를 우선한다.


## TODO — Critical Feed Loss / Protective Degraded Mode
실시간 가격 또는 broker/account truth가 불명확한 상황의 정확한 보호주문 정책은 Execution 단계에서 검증 후 확정한다.
사용자 제안 baseline: 신규 진입을 금지하고, affected open position은 사전 정의된 invalidation/stop risk를 유지할 수 있도록 broker-side protective order를 활용하는 방향을 검토한다. 데이터 복구·reconciliation 완료 후 정상 PM authority를 복원한다.

주의: `stop line에 시장가 매도`는 주문 타입 표현을 구현 전에 정확히 구분해야 한다. 일반적으로 stop trigger 후 market order가 되는 stop-market과 즉시 market order는 다르므로 broker 지원 방식, gap/slippage, extended-hours, partial fill을 포함해 Shadow/Limited-Live에서 검증한다.
