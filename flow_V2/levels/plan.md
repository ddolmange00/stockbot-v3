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
| W3-3 | major 레벨 touch_count/age_bars evidence 산출(일봉 history·_swings/cluster_levels 재사용)·LevelZone 필드 부착 — 역U 피로도(peak~3) | [x] LevelZone.{touch_count·age_bars·is_first_touch} 부착(default None=미측정·byte-identical)·`build_level_map(bars=…)` seam 이 stamp(_touch_evidence·detect_swings 재사용·look-ahead-safe)·base strength/center/side 불변·터치=이벤트(연속봉 run=1)·클러스터 후 존 기준·형성앵커=존 내 최초 스윙·분기표(§3)·ATR부재 점존 OK. **소비=W3-5/6**(스캐너 scenario 경로는 스칼라 KeyLevels 만·일봉 history 부재라 bars 미주입 → live-inert; W3-5/6 가 bars 주입해 소비). test_level_touches(15) |
| W3-6 | spent-level 감쇠 — evidence 기반 strength 해석(base 불변·소비층 해석 방식) | [ ] W3-3 후 |
| W3-5(strategy 공동) | 돌파/유지 라우팅 소비처 — raw-fact 조합→archetype 라우팅·애매=진입0. 존/스칼라 좌표 정합 명시 필수 | [x] `approach_router`(strategy 순수·4축 binary 분기표 원칙 H: 거래량 rvol·매물대 bucket·OBI·체결강도 → BREAK/HOLD/NEUTRAL/CONFLICT)·임계=이론 prior env(W3_5_*)·재료 None=NEUTRAL fail-open. 소비=classify_thesis 경유 soft 라우팅(route_allowed_playbooks 안정분할·family=archetype SSOT·grant 확대 0·재정렬만)→candidate_writer routed_playbooks 일관 배선. NEUTRAL/CONFLICT=원 순서 byte-identical. **CONFLICT=binary 결격**(양쪽 ≥2축·4축 2:2분열=상위후보 드묾)→scenario_gap_reason=evidence_conflict→scenario_intake 큐 미적재+skipped_by_reason 원장(deny 관측·rr_below_floor 선례 동형). provenance=CandidateItem.approach_route(4분류·근거는 approach_facts+engine_votes 재구성=이원화 회피). +25 TDD(분기표·byte-parity·발화 flip 자기평가·intake deny·round-trip). 11295 passed·ruff clean. verdict=self-reviewed, no cross-model |

위험 등록: overhead_supply 일봉 균등분배 근사 한계(정밀화는 shadow 예측력 측정 후·prior-first) · 접근성격 fact를 strategy가 로컬 재계산하면 SSOT 파괴(W3-4 단일 생산 강제).
