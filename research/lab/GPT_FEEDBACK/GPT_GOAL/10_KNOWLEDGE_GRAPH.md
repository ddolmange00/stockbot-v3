# 10 KNOWLEDGE GRAPH — Extracted Detail Baseline

> Source: `00_MASTER_MAP_PRE_COMPACTION_2026-09-17.md`. MASTER에서 세부 설계를 분리한 보존본이며, 이후 이 파일에서 함께 심화한다.

## 역할
Knowledge Graph는 단순 시각화가 아니라 Brain의 discovery/routing 및 portfolio exposure layer다.
- KR/US company, sector, industry, theme, technology, value-chain을 연결한다.
- supplier/customer/competitor/beneficiary/dependency 등 business relationship을 표현한다.
- Event → graph neighborhood → targeted DELTA scan을 지원한다.
- Market/Scanner에서 관측된 반응을 graph evidence로 다시 환류한다.

## 관계 강도 분리
- `business_relationship_strength`: 실제 사업관계의 강도.
- `empirical_market_transmission_strength`: 이벤트 발생 시 실제 시장반응 전파 강도.
둘은 동일하지 않으며 KR→US와 US→KR 방향 edge도 별도 학습한다.

## 저장/표시 원칙
Brain storage에는 full universe를 보존할 수 있지만 UI는 zoom/viewport/selection에 필요한 node만 렌더링한다.
Graph는 대용량 time-series 원문 저장소가 아니라 canonical `entity_id`와 관계/증거/버전의 소유자다.

## 후속 심화로 넘긴 항목
Zoom level, sector/value-chain map, cross-theme exposure, hidden-gem discovery, edge schema/confidence/source/validity, empirical learning, sector rotation, event propagation visualization, graph-based portfolio concentration.
