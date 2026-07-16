---
component: entry
updated: 2026-07-17
---

# entry — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음(design_C1.md는 설계문서 — [goal.md](goal.md) 참조).

## 참고

- [goal.md](goal.md)
- [README.md](README.md)
- [design_C1.md](design_C1.md)

## UPGRADE_CAMPAIGN W1 — 발화 권위 사건확증 재배선 (lead 설계 확정 2026-07-17)

> findings S-1·S-2·A-3·A-4·B-5. **설계 C(하이브리드) 채택**: C1c 래치 상태를 emission 권위로 승격(state_for reader→would_trigger 앞 강등 helper), 확증 전 IMMEDIATE→**QUEUE 강등**(breakout_retest_queue 사다리로 당일 resting-limit 체결 = 발화 총량 보존), 강한 돌파만 강도게이트 bypass(B-5 rvol 생산자 선결). SWING×BREAKOUT 한정 — day/impulse/pullback 무접촉. B안(watcher IMMEDIATE 폐지) 기각: 파리티 파괴·C1c 이원화 존치.

| 슬라이스 | 내용 | 상태 |
|---|---|---|
| W1-C1 | state_for reader(scenario_queue) + scenario_state_fn 브리지(observe/order 파리티) + demote_immediate_for_retest 순수 helper(목적지 QUEUE·강등-only 단조·미매핑 permissive 폴백) + 강등 provenance 스탬프 | [x] `84bd227` (보완 F1 순서 파리티·SA-1 is_breakout_family 집합 정렬·SA-2 state_for 틱 memoize 포함; 11115 passed) |
| W1-C2 | S-2: leg2 체결 전 ValidityGate — evaluate_candidate_invalidation SSOT 재사용, forecast-lean 재판정과 통합(이원화 금지), invalidated→leg2 reap | [ ] |
| W1-C3 | A-4: 종가확정 하방 무효화 — RETEST_ARMED에서 close<level×(1−buf) → ABORTED (decide_support_lost 미러) | [ ] |
| W1-C4 | B-5: rvol 생산자 확보(KisIndicatorFeed baseline probe→배선) — X-1 fail-open 봉합 | [ ] |
| W1-C5 | 강도 bypass 활성(RVOL_strong/turnover_strong prior 조사→env 노출·shadow 보정) — C4 후 | [ ] |
| W1-C6 | A-3: 사건 어휘 확장 — rejection_wick predicate(retest.py). hold_N_bars = ScenarioRecord bar buffer durable 확장 별도 | [ ] |

잔여 위험 귀속: 큐 매핑 커버리지 계측=C1c-2(BACKLOG)·일봉 granularity 확증 지연=W1-C6 hold_N_bars·rvol 부재 bypass 무력=W1-C4·TRIGGERED writer 2중 합법성=W1-C1 테스트. order-path 전 슬라이스 = safety-auditor+grok+codex 교차 후 커밋.

### W1-C1 교차검수 판정 (lead 2026-07-17 iter-12 — grok-4.5 + gpt-5.6-sol 실소환)

커밋 차단급 S0/S1 = 0 (양 채널+lead 대조 일치). verdict = self-reviewed + cross-model (grok-4.5, gpt-5.6-sol).
- **F1 채택·수정 필수**: observe(평가→advance) vs order(advance→평가) 순서 역전 — 확증 틱에 shadow/live 강등 판정 갈림 = 충실도 파괴. 보완 = observe advance를 dry-run 평가 앞으로 + 순서 파리티 실테스트(stub state_fn으로는 미검출) 추가. safety-auditor 결과 합류 후 단일 보완 슬라이스.
- **F2 채택·거동 유지**: 강등 QUEUE의 사다리 불성립 → 발화 0은 "geometry 불가=binary 결격"(크립토 구조확정 5)으로 정당 — 발화 보존 계약을 "사다리 성립 시 조건부 보존"으로 정정. breakout_retest_no_ladder 스탬프가 관측 커버(빈도는 C1c-2 측정).
- F3 TOCTOU=단일 러너 순차 틱에서 UNPROVEN(문서 lock)·F4=의도된 env fail-loud 검증·F5=문서화된 permissive 폴백(발주 게이트 별도 실재) — 무조치.
