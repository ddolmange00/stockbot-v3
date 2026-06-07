# MISSION — STOCKBOT V3 (상시 사명)

> CHARTER가 "무엇을 위해"라면 MISSION은 "매 사이클 무엇을 본다". 세션 부트스트랩이 두 번째로 읽는다.

## 상시 기둥 (매 OODA OBSERVE에서 점검)
1. **측정 루프가 닫혀 있나** — reject_tracker forward verdict + tag_verdict lift가 돌고 있고,
   새 신호가 측정 전 가중을 받지 않았나(family_scores 비움 유지). 정직성 회귀 = 최우선 신호.
2. **라이브 안전** — 주문경로(order_loop/kis_order_client/risk/kill_switch)의 게이트가 살아있나.
   naked 포지션·합성스톱 무장·reconcile clean. shakeout 전 `/codex-safety` 통과.
3. **이식 진척** — `docs/v2_migration/00_MASTER_PLAN.md`의 트랜치(T1✅→T7)가 측정·검증과 함께
   순서대로. V2 폐기 precondition(각 이식분 pytest/ruff green + Track2 배선)에 가까워지나.
4. **데이터 정직성** — KIS/KRX 필드명 라이브 실측(추정 0), 거래일 캘린더, net-of-cost.

## 사이클 1건 원칙
한 기동 = backlog 1건. 욕심내지 않는다. 안전·정직성 회귀가 보이면 그것이 1건.

## 측정 게이트 (§G — 절대 규율)
자가발전의 evidence = **forward verdict / live observe 산출**(백테스트 cohort 아님, V3는 forward-only).
표본 하한 미달 시 판정 보류(가중 0/observe 유지). 측정 없는 승격 금지.
