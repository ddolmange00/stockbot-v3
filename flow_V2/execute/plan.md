# Execute — Phase 1 계획

> **소유 SH:** SH-4.1, SH-4.5. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

Phase 1에서는 실제 주문 없이 보수적 가상 체결과 주문 상태 전이를 재현한다. 실주문 client·prod probe·
live-dry-run은 [../../PHASES.md](../../PHASES.md) Phase 4 소유다.

## ✅ 검증된 기준선

- shadow broker·order state·reconcile·KIS order client 코드가 `trade/execute/`에 분리돼 있다.
- Shadow 기본 경로는 주문 client를 만들지 않는다.
- 단순 touch-fill과 실제 호가/부분체결 간 충실도는 아직 Phase 1 완료 증거가 아니다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-4.1 | touch·gap-through·지연·부분체결·슬리피지·수수료·세금 모델 | 고정 fixture + 보수성 비교 |
| SH-4.5 | persist 전후 crash·중복 event·unknown fill 복구 | crash-window·idempotency 테스트 |
| SH-3.5 | 동일 intent에서 Shadow/Live 전단 parity | would-submit 계약 fixture |

## Phase 4로 넘기는 항목

prod 잔고·미체결·체결·취소 조회, 주문 response loss, BUY cancel-confirm, `live_dry_run` 모드는
Phase 1에서 구현 완료로 표시하지 않는다.

## 완료 조건

같은 market event를 재생했을 때 체결·비용·상태 전이가 결정적으로 재현되고, 장애·재시작에서도
중복 체결이나 phantom position이 생기지 않아야 한다.
