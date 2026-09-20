# 15 BRAIN MEMORY / STORAGE — Extracted Detail Baseline

> Brain의 기억/영속/아카이브 세부를 MASTER에서 분리한 보존본.

## Memory Classes
- Live State: 지금 무엇인가.
- Event Memory: 무슨 일이 있었나.
- Decision Memory: 왜 그렇게 판단했나.
- Market/Outcome Memory: 그 뒤 실제로 어떻게 됐나.
- Knowledge Memory: 무엇과 어떻게 연결돼 있었나.

Decision과 Outcome을 분리하고 과거 판단을 사후 결과로 덮어쓰지 않는다.
핵심 시각은 `occurred_at / available_at / ingested_at / decision_at`을 필요에 따라 분리한다.

## Storage Separation
Graph=관계, SQL/Ledger=authoritative transactional state, Time-series=시장/feature history, Vector=semantic retrieval, Object/JSON=raw/provenance.
모든 저장소는 canonical `entity_id`를 공유한다.
원칙: **저장은 전체, 계산은 필요한 것만, 화면은 보이는 것만.**

## Retention / Archive
재구성 가능 데이터와 재구성 불가능/decision-critical/derived asset을 구분한다.
당장은 local archive를 사용하고 storage backend는 교체 가능하게 설계한다. 향후 Google Drive 등 cloud archive adapter를 붙일 수 있다.
Memory consolidation은 dedupe/partition/compress/checksum/manifest/verify/restore-test 후 cleanup eligibility를 결정한다.

## Storage Observability
총용량, 주간 증가량, dataset별 점유율, 압축률, 30/90/365일 예상용량, 삭제 가능량을 측정한다.

## 후속 심화
Retention class, archive catalog schema, local active/archive/restore cache, cloud adapter, restore workflow, PIT snapshot strategy, backup/recovery policy.
