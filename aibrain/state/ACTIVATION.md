# ACTIVATION — 순차 enforce 추적 (observe → enforce)

> 동시에 여러 게이트를 enforce로 켜면 어느 것이 효과를 냈는지 귀속 불가 → 한 번에 하나.
> V3 measure-then-weight와 동형: 새 신호/게이트는 observe(가중 0)로 켜고, forward 측정 후 enforce 승격.

## 현재 활성 단계
| 게이트/신호 | 상태 | 측정 원천 | 다음 |
|---|---|---|---|
| reject_tracker forward verdict | observe(측정중) | shared/reject_records → verdict_reports | n 축적 → over-filter 판정 |
| tag_verdict per-tag lift (net-of-cost·FDR) | observe(측정중) | accepted candidate engine_votes forward | n 축적 → significant 태그만 가중 후보 |
| 신규 soft 태그(T4 등) | 미도입 | — | 도입 시 family 비움 = observe로 진입 |

## 규율
- 한 번에 한 게이트만 observe→enforce 승격(귀속 가능성 보존).
- 승격 전 표본 하한 + forward 통과 필수(§G). 실주문 영향 시 주인님 승인(T0).
