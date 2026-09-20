# 13 HUMAN ↔ BRAIN — Extracted Detail Baseline

> Human override를 단순 예외가 아니라 학습 가능한 decision source로 보존한다.

## Human Decision Ledger
Broker에서 발생한 수동 BUY/SELL/ADD/REDUCE는 `HUMAN_DECISION_EVENT`로 귀속하고 당시 Brain State와 함께 영속한다.
핵심 provenance: actor, entity/position/order/fill ID, timestamp, action, qty/price, candidate/scenario/position state, chart/market/sector/event context, 당시 Brain intent, 입력된 human reason.

Brain-originated position을 Human이 수동 변경하면 Brain 판단으로 위장하지 않는다.
예: `BRAIN=HOLD`, `HUMAN=SELL`이면 실제 fill과 당시 HOLD snapshot을 동시에 남기고 `HUMAN_BRAIN_DIVERGENCE`를 생성한다.

## Human–Brain Comparison
비교 cohort: Human-only, Brain-only, agreement, disagreement, Brain-origin position의 Human early exit/add/reduce.
수익률만 보지 않고 entry timing, MFE/MAE, holding time, exit efficiency, scenario validity, sizing, opportunity cost, outcome을 함께 기록한다.
`Decision Quality`와 `Outcome Quality`를 분리한다.

## 목적
자동매매 성과와 수동개입 효과 분리, 반복되는 human trading pattern 발견, Human edge/Brain edge 식별, 향후 Trading Coach/Analytics surface 확장.
Human action도 즉시 production rule을 변경하지 않고 validation/promotion을 거친다.

## 후속 심화
Manual trade attribution, broker sync, behavioral pattern taxonomy, counterfactual comparison, user-facing analytics/privacy boundary.
