---
component: levels
updated: 2026-07-17
---

# levels — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음.

## 참고

- [goal.md](goal.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W3 — levels 소유분 (lead 승인 2026-07-17)

> 3-part 검수(iter-4): 존 인프라(build_level_map·LevelZone) 실재·시나리오 실소비. 갭 = 단일소스 레벨 lo==hi 점 degenerate(존폭 하한 없음)·터치횟수/첫터치 미구현·spent-level 감쇠 없음·존/스칼라 이중 좌표계(§3-J 등록).

| 슬라이스 | 내용 | 상태 |
|---|---|---|
| W3-2 | zone_width 하한 = max(hi−lo, k×ATR) in build_level_map (순수 TDD·소) | [x] _DEFAULT_ZONE_MIN_WIDTH_ATR=0.25 prior·병합 후 geometric-midpoint outward 확장(과병합 무)·ATR<=0 미적용·consumer 골든 하향(보수)·§3-J 이중좌표(anchor↑) W3-5 로 승계 |
| W3-3 | major 레벨 touch_count/age_bars evidence 산출(일봉 history·_swings/cluster_levels 재사용)·LevelZone 필드 부착 — 역U 피로도(peak~3) | [ ] |
| W3-6 | spent-level 감쇠 — evidence 기반 strength 해석(base 불변·소비층 해석 방식) | [ ] W3-3 후 |
| W3-5(strategy 공동) | 돌파/유지 라우팅 소비처 — raw-fact 조합→archetype 라우팅·애매=진입0. 존/스칼라 좌표 정합 명시 필수 | [ ] W3-4 후 |

위험 등록: overhead_supply 일봉 균등분배 근사 한계(정밀화는 shadow 예측력 측정 후·prior-first) · 접근성격 fact를 strategy가 로컬 재계산하면 SSOT 파괴(W3-4 단일 생산 강제).
