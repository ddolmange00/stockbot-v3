# 03 ENTRY — Discussion Baseline

현행 목표: scenario의 trigger/stop/target을 받아 상태기계로 진입하며 starter + ladder 구조를 사용. 계획에는 BREAKOUT/RECLAIM/PULLBACK 진입 밴드 재교정과 leg2/3 resting LIMIT, 미체결 leg 회수 등이 과제로 존재한다.

## 책임
Scanner가 `좋은 후보`를 만들면 Entry는 `지금 행동 가능한가`만 판정한다.

## 상태 초안
`WATCH → ARMED → TRIGGERED → STARTER_PENDING → STARTER_FILLED → ADD_ELIGIBLE / INVALIDATED / EXPIRED`

## 입력
scenario revision, trigger band, invalidation/stop source, market/sector regime, spread/RVOL/liquidity, event blocks, freshness state.

## 출력
entry intent, starter size request, allowed price band, expiry, scenario/provenance ID. 실제 주문 전송은 EXECUTION 책임.

## 원칙
- Scanner score만으로 즉시 매수 금지.
- confirmation/block/invalidation/expiry를 서로 다른 상태로 기록.
- stale quote/data 상태에서는 계약에 따라 defer/block.
- Entry parameter는 backtest/shadow/live parity 대상.

## 토론 필요
starter 비율, trigger 종류, add eligibility와 ENTRY/PM 경계, gap/chase 처리.
