# 14 BRAIN RUNTIME — Extracted Detail Baseline

> Session/Scheduler/Event Contract/State Ownership/Replay 세부를 MASTER에서 분리한 보존본.

## Work Modes
`FULL`: scan scope 전체 reconciliation. 모든 데이터를 다시 받는다는 뜻이 아니다.
`DELTA`: 변경된 symbol/feature/dependency만 재평가.
`EVENT`: 사건이 관련 dependency를 깨움.
`STREAM`: position/entry-critical 등 latency-sensitive 대상을 지속 관찰.

## Priority / Resource Scheduler
전 시장 공통 우선순위: `P0 SAFETY → P1 EXECUTION_ENTRY → P2 POSITION_CRITICAL → P3 MARKET_DELTA → P4 FULL_SCAN → P5 RESEARCH_BACKGROUND`.
낮은 priority의 긴 작업은 chunkable/preemptible하게 설계한다.
CPU/network/provider API/broker/LLM budget은 독립 resource pool로 보고 서로 다른 자원 작업은 가능한 동시 실행한다.

## Authority / Single Writer
해석, trading intent, capital allocation, broker execution 권한을 분리한다.
Authoritative state는 owner 하나만 쓰고 다른 모듈은 event/intent로 요청한다. Candidate/Scenario/Capital/Position/Order/Event/Human/Validation state의 owner를 분리한다.

## Brain Event Contract
Transport 기술을 선결정하지 않고 versioned event schema를 우선한다. event_id, correlation/causation, canonical entity_id, actor/source, time/provenance, schema version을 가진다.
Idempotency를 기본 계약으로 둔다.

## Replay / Time Travel
point-in-time data와 graph/event/candidate/scenario/decision/config revision을 이용해 특정 decision_at 당시 Brain state와 판단경로를 재구성한다. 미래 outcome은 당시 입력과 분리한다.
Backtest/Shadow/Live는 가능한 동일 Brain decision contract를 재사용한다.

## 후속 심화
Session calendars, backpressure, ordering, consumer lag, crash/restart semantics, event publication reliability, authority levels(REPLAY/SHADOW/LIVE_DRY_RUN/LIMITED_LIVE/LIVE), strategy maturity promotion.

## Runtime 보충 — Coverage Audit 반영
`Resource-aware Concurrency`: CPU, network, provider별 API/rate budget, broker, LLM budget을 독립 resource pool로 본다. 서로 다른 자원을 쓰는 작업은 가능한 동시 실행하고 동일 provider/quota 병목만 제한한다.

SLA는 세 축을 분리한다.
- `THROUGHPUT SLA`: Full Universe 처리시간.
- `REACTION SLA`: market/event 변화 → 관련 candidate 재평가 지연.
- `POSITION SLA`: position-critical 변화 → PM/intent 지연; Full Scan보다 우선.

`Authority Matrix`는 이 runtime contract의 상위 권한표이며, 해석/발견/계획/자본배치/실주문 권한 분리를 강제한다.
`Replayability`는 특정 decision_at 당시 point-in-time Brain state를 동일 contract로 재실행하는 능력으로 유지한다.
