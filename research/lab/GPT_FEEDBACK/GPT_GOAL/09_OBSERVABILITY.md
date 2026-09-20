# 09 OBSERVABILITY — Discussion Baseline

목표: 시스템이 느림/결손/실패 이유를 스스로 설명하게 한다. 현행 계획의 completeness report, stale 단계, 장부/risk 표시를 데이터·성능 관측까지 확장한다.

## Funnel telemetry
Universe → F0/F1/F2 → candidates → WARM/HOT 수, 전략별 통과/탈락 이유.

## Performance telemetry
provider fetch, normalize, shared feature build, strategy masks, enrichment, ranking, entry, execution 각각 latency/p50/p95.

## Data health
coverage, missing, stale age, last good timestamp, provider status, fallback 사용 여부, PIT/provenance.

## API health
provider별 requests/window, remaining/reset, 429, timeout, retry, batch size, concurrency, cache hit ratio.

## Trading health
positions, open risk, exposure cluster, pending intents/orders, unknown/reconcile state, kill/safety status.

## 목표
'왜 오늘 스캔이 느렸나/왜 이 종목이 빠졌나/왜 이 데이터가 비었나'를 로그 탐정 없이 dashboard/record로 답할 수 있게 한다.

## 토론 필요
metric naming, retention, alert thresholds, dashboard surface, benchmark regression gate.


## MASTER EXTRACT — Runtime / Storage Observability
SLA는 `THROUGHPUT / REACTION / POSITION`을 분리한다. Full Universe 시간만 빠른 것이 아니라 position/event reaction이 낮은 priority full/background 작업에 막히지 않는지 측정한다.

Runtime telemetry는 priority queue age, resource utilization(CPU/network/provider/broker/LLM), rate budget, stale/recovery, broker/order health를 포함한다. Event-driven 세부 설계에서는 consumer lag/backpressure/ordering/retry/idempotency health를 추가 검토한다.

Storage telemetry는 총용량, 주간 증가량, dataset별 점유율, 압축률, 예상 30/90/365일 용량, archive/cleanup 가능량을 측정한다. Cloud storage 구매는 실제 증가율을 관찰한 뒤 결정한다.
