# ACTIVATION — 단계 승격 추적

> 제품 단계의 단일 SSOT는 `PHASES.md`, 현재 섀도우 구현 계약의 SSOT는 `flow_V2/PLAN.md`다.
> 이 파일은 신호·게이트의 observe → enforce 승격만 기록하며 별도 로드맵을 만들지 않는다.

## 현재 상태

| 대상 | 상태 | 근거 원천 | 승격 조건 |
|---|---|---|---|
| reject/accepted 결과 측정 | observe | `trade/learn/`, `data/learning/` | 표본 하한·비용 차감 forward 결과·재현 가능한 검증 |
| 신규 신호 가중 | 미승격 | `trade/strategy/signals/`, `trade/learn/measurement/` | `flow_V2/PLAN.md` 계약과 forward edge 검증 |
| 실주문 영향 게이트 | 금지 | `PHASES.md` Phase 4 | 섀도우·대시보드·텔레그램 완료 후 별도 승인과 검증 |

## 규율

- 동시에 여러 게이트를 승격하지 않는다. 효과 귀속이 가능한 단위로 한 번에 하나만 바꾼다.
- 문서 선언, 정적 등록, 테스트 배선, 실제 런타임 소비를 구분해 기록한다.
- 실주문 영향은 대표님 승인 없이는 승격하지 않는다.
