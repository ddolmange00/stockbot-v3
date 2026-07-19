# us_flow/execute — U5 구현 사실과 잔여

> 코드가 1차 진실이다. 이 문서는 2026-07-19 저장소 정적 대조 결과이며, **실거래 준비 완료 선언이 아니다**.
> 제품 전체 우선순위는 [`PHASES.md`](../../PHASES.md), US 계약은 [`../plan.md`](../plan.md)를 따른다.

## 구현된 substrate

| 기능 | 코드 |
|---|---|
| 해외주식 주문 client와 live gate | `us_trade/execute/us_kis_order_client.py` |
| PENDING/ACK/FILL을 분리하는 주문 상태기계 | `us_trade/execute/us_order_state.py` |
| 미체결·체결 조회와 reconcile | `us_trade/execute/us_order_query.py`, `us_fill_reconcile.py` |
| 반복 주문 차단 | `us_trade/execute/us_order_churn.py` |
| 현금/BP 영속 원장 | `us_trade/execute/us_cash_ledger.py` |
| durable kill switch | `us_trade/execute/us_kill_switch.py` |
| 위 구성요소의 주문 루프 조립 | `us_trade/infra/us_order_runner.py` |

`us_order_runner.py`는 `prod ∧ ENABLE_TRADING ∧ CONFIRM_LIVE`를 요구한다. Shadow 스캔과 매매는
별도 `us_scan_runner.py`, `us_shadow_runner.py`가 담당한다.

## 완료로 판정할 수 없는 잔여

- 실제 해외주식 주문·조회·취소 응답의 owner-gated probe와 fixture 고정
- 재시작 시 주문 상태기계와 broker truth를 복원하는 영속 rehydrate 검증
- 부분체결·응답유실·unknown·ghost order·취소 실패의 끝→끝 장애 검증
- `com.stockbot.us.*` launchd, 외부 watchdog, 운영 healthcheck
- 충분한 US Shadow 성과와 무인 안정성 표본
- U6 실자본 검토와 대표님 승인

따라서 현재 판정은 **U5 substrate/runner 존재, 운영·실자본 승격 미완**이다.
