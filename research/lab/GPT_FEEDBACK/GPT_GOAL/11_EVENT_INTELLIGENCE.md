# 11 EVENT INTELLIGENCE — Extracted Detail Baseline

> MASTER에서 이벤트 해석/전파 세부를 분리한 보존본.

## Position Event Sentinel
Open Position은 가격뿐 아니라 공시·뉴스·실적·가이던스·analyst/corporate event를 event-driven으로 감시한다.
기본 흐름: `cheap title/type/entity triage → MATERIAL_EVENT_DETECTED → 원문 fetch/structured parser → 필요한 경우만 LLM interpretation → Scenario/PM reassessment`.
LLM은 해석/요약/severity/direction/confidence를 제공할 수 있으나 단독 청산 권한은 없다.

## Thesis Impact
Negative event를 단순 SELL 신호로 취급하지 않는다.
- `TEMPORARY_WEAKNESS`: thesis 유지; 자동 SELL 없음; capital plan 재검토 가능.
- `THESIS_WEAKENING`: 추가진입 보수화/연기; scenario 재평가.
- `THESIS_BREAK`: accumulation 중단; Reduce/Exit scenario 평가.
- `CATASTROPHIC`: safety/PM 즉시 우선 재평가.

## Event Intelligence 확장
Scheduled/unscheduled event, earnings/guidance/filing/news/macro/analyst/corporate action을 scope와 materiality로 분류한다.
Expectation/consensus/model forecast/actual/surprise와 실제 market reaction을 분리 저장하고, Knowledge Graph를 통해 symbol/sector/theme/market으로 propagation 가능하게 한다.

## 후속 심화로 넘긴 항목
Material keyword taxonomy, parser schema, LLM wake-up policy, earnings lifecycle, macro lifecycle, expectation/reaction model, event scope/impact classification, graph propagation policy, event replay/validation.
