---
component: strategy
updated: 2026-07-17
---

# strategy — Plan

> 포인터(2026-07-17 신설) — 세부 구현계획은 아래 개별 plan_*.md(기존 파일 보존·미변경) 참조.

## 기존 계획 문서

| 파일 | 요약 |
|---|---|
| [plan_entry_band_invalidation.md](plan_entry_band_invalidation.md) | 시나리오 우선 진입 — 무효화·진입 구간·대기/강매수 설계 |
| [plan_scenario_templates.md](plan_scenario_templates.md) | 스캔 전략 → 진입 시나리오 템플릿 설계(ScenarioTemplate) |
| [plan_stop_placement.md](plan_stop_placement.md) | 진입 손절 배치 업그레이드 설계(구조·진입TF 기반) |

## 참고

- [goal.md](goal.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W2 슬라이스 (lead 승인 2026-07-17 — opus 3-part 검수 기반)

> findings: S-3(TP 단일공장)·A-1(enter2 보간 2중)·A-2(generic 흡수)·A-5(min-floor style-blind)·A-7(카탈로그 협소)·B-1(matrix 이원화). 상세 근거 = 검수 에이전트 산출(캠페인 iter-2), 크립토 04_scenario Goal §4.2/§5.4/§6.2/§16 대조 완료.

| 슬라이스 | 내용 | 상태 |
|---|---|---|
| W2-S6 | matrix.py 죽은 provenance 사본 삭제(stop_source·fallback_archetype·level_tf — 소비자 0 재확인 게이트) | [x] 완료 — MatrixRow 2필드(entry_strategy·granted_playbooks)로 축소, LevelTF/LEVEL_TFS/_ARCHETYPES/_STOP_SOURCES/resolve_strategy import 제거. 소비자 0 재확인 게이트: candidate_ranker 만 matrix 소비(granted_playbooks·resolve_entry_strategy=load-bearing, 3필드 무접근)·나머지 stop_source 매치는 전부 StrategySpec/resolve_stop_source_level(별개 SSOT). test_matrix 갱신·pytest 54 passed(matrix/strategy_spec/candidate_ranker)·ruff clean. SSOT=strategy_spec. |
| W2-S1 | StrategySpec `situation` 직교 축 도입(8종·11전략 전수 배정) + `_scenario_target` situation 분기(trail/nearest/measured-move×3캡/opposite_band) + **S06_trend_follow gate 충돌 해소**(PULLBACK→GATE_FIXED가 러너 죽임 → trend_continuation=open_upside+trail) + entry_gate situation 일원화(archetype 이중소유 제거) | [x] 완료 — situation 축 8종(strategy_spec)·target_policy +2(measured_move_capped·opposite_band)·profile_for_spec/resolve_target_policy situation 단일표(원칙 H). 거동 변경 = **S06만**(gate FIXED→OPEN·target nearest→trail)+S05 impulse(trail→measured-move cap)+S09 mean_revert(nearest→opposite_band); 나머지 8전략 gate·target byte-identical(전수 대조 테스트). measured-move=recent-leg(intraday_swing_low\|prior_low→prior_high)×3 캡·nearest 보수 min. pytest 624 passed(k-scope)·+234 소비자·ruff clean. **EMA 동적앵커는 계약 범위 밖(제외)**. verdict=self-reviewed, no cross-model. |
| W2-S2 | 시나리오 생성 시점 RR floor 강등(gap_reason rr_below_floor·돌파 open_upside 면제) + measured-move recent-leg×3 캡 | [x] 완료 — `_finish_plan` 에 gross RR<1 결격 강등(좌표 유지·gap_reason=rr_below_floor·`_RR_FLOOR=1.0` 고정). trail(target None→rr None) 자연 면제·nearest/mm_capped/opposite_band 판정. **경계 lock**: style 최소 RR(DAY 2.0/SWING 3.0)은 하류 risk_engine._chk_min_rr 소관 — 시나리오 층 중복 구현 금지(이중게이트 §3-J). scenario_intake `SKIP_RR_BELOW_FLOOR` 큐 미적재 + skipped_by_reason 관측 집계(검열 방지). SCENARIO_GAP_REASONS 등재(classify_thesis fail-loud 통과). measured-move recent-leg×3 캡은 W2-S1 에서 이미 배선(`_MEASURED_MOVE_LEG_MULT=3.0`). RR≥1 후보 gap_reason byte-identical. pytest 570 passed(k-scope)·11126 passed(전체·신규 실패 0)·ruff clean. verdict=self-reviewed, no cross-model. |
| W2-S3 | enter2 단일 resolver 통합(구조>retrace_band>range_frac>atr precedence) + entry2_source provenance + shadow 관측 배선 동반 | [x] 완료 — `trade_plan.resolve_leg2` 단일 순수 resolver 신설(LEG2_SRC_* provenance 라벨 4종). `_resolve_entry2`(intake·structure+range_frac)·`place_dynamic_ladder` leg2(structure+atr+retrace_band deepening cap) 둘 다 이 함수 공유(§7-8③ data-source fork 해소). **파리티 byte-identical**: intake 두 소스·place 세 소스가 비-공존이라 precedence 통합이 값 무변경(place 151 consumer + intake 골든/분기표 전수 대조). 값 변경 케이스 0(STOP 불요). provenance = `_resolve_entry2` (entry2, source) 반환 → `_convert` 4-tuple → `scenario_intake_summary.entry2_by_source` 집계(A-1 채택 비율 상시 계측·shadow 자동 축적). LadderPlacement.leg2_source 는 기존 존치. golden(구조 동일입력 두 호출부 동일) + 분기표 TDD {구조 유효/range밖/부재}x{retrace 유효/무}x{ATR 유/무}x{range 퇴화} +18. pytest 11175 passed(신규 실패 0)·k-scope 610·consumer 151·ruff clean. verdict=self-reviewed, no cross-model. |
| W2-S4 | 자본 2층: LadderPlacement leg_frac/split_reason + situation별 배분 prior(1R·anti-martingale 최종게이트 불변) | [x] 완료 — `trade_plan._SITUATION_LEG_SPLIT` prior 표(8종·이론 prior·원칙 G) + `resolve_leg_split`(situation→leg1_frac/leg2_frac/split_reason) + `parse_situation_leg_split`(env `SITUATION_LEG_SPLIT` JSON fail-loud 노출). `LadderPlacement` +leg1_frac/leg2_frac/split_reason(additive·default 0.5/0.5/`default_even`). `place_dynamic_ladder(situation, leg_split)` opt-in stamp(좌표 무변경). `build_ladder_plan`/`build_retest_ladder_plan` = `_weights_from_split`(situation prior→build_tranche_plan weights·default_even→caller weights 유지 파리티). **⚠️ anti-martingale red-line 집행**: pullback_ladder 45:55(깊은 leg 더 실음=물타기) prior 는 resolve 가 leg2→leg1 clamp(45:45 균등)·split_reason 기록 — build_tranche_plan 은 절대 martingale weights 미수령(최종 게이트 불변). 다른 7종은 prior 값 그대로(전부 비증가). **미배선(잔여)**: 콜러(order_loop/shadow_lifecycle/candidate_writer)가 situation 미전달 → 현재 live inert(default_even 파리티) = W1·W4 연동 시 발화·intake/ladder split 분포 summary 집계도 콜러(scenario_intake/shadow) 스코프. TDD 분기표 {8종·부재}x{qty 퇴화 drop}x{예산부족}=+24(test_ladder_placement 60→84). pytest 11220 passed(전체·신규 실패 0)·k-scope PASS·ruff clean. verdict=self-reviewed, no cross-model. |
| W2-S5 | min-floor style split(DAY 0.5ATR/SWING 1.0ATR prior — trade_plan↔risk_sizer 파리티 미러 유지·드리프트 가드 선갱신) | [x] 완료 — `DEFAULT_STOP_MIN_ATR_DAY=0.5`(risk_sizer)·`_K_STOP_MIN_ATR_DAY=0.5`(trade_plan) 미러 신설(SWING 1.0 불변). `size_long(eod_flatten=False 기본)` + `_finish_plan(min_stop_atr=)` param 배선·`build_trade_plan` 이 `_spec.eod_flatten`으로 DAY/SWING 분기. 드리프트 가드 `test_p0_2_buffer_ssot_drift_guard` style-aware 선갱신(RED→GREEN). **파리티**: SWING·generic byte-identical(min_stop_atr 기본 1.0)·DAY만 0.5(스톱 타이트닝→per_share_risk↓→qty↑·1R 예산 불변). MAX_STOP_PCT(DAY 3%) 무모순(하한 완화=스톱폭 축소=cap 에서 멀어짐). TDD +6(size_long DAY<SWING·default byte-identical·env fail-loud·trade_plan DAY 0.5/SWING 1.0). pytest 신규실패 0·ruff clean. **⚠️ 잔여(귀속 W1-C2)**: `size_long` 실행 호출부(order_loop:3518·shadow_lifecycle:1146)가 아직 `eod_flatten` 미전달 → 실행 DAY min-floor 은 1.0 유지·**스캐너 표시(0.5)↔실행(1.0) DAY 이원화 transient**. env `STOP_MIN_ATR_DAY` 런타임 read(observe_loop:2808·order_loop:6935) 도 동일 핸드오프. mechanism·drift-guard·prior 는 완료(dormant param+test)·wiring 은 runtime 스코프(W1-C2)가 닫음. verdict=self-reviewed, no cross-model. |
| A-2 후속 | generic 빌더 점유율 실측 → playbook 커버리지 확대 판단 | [~] 계측만 완료 — scan_orchestrator `_scenario_basis_distribution`(generic/setup/none 점유율+generic_count) `scan_complete` 로그 배선(W3-4 coverage 카운터 패턴). **generic 축소 미실행**(게이트: 평일 shadow 실측 표본 → generic 실점유율 확정 후 A-7 카탈로그 확대와 연동 판단). "대부분 generic" 자인을 실측으로 확정/반증. |

lead 확정: level_tf 삭제(승격 기각)·min-floor 존치+style split·EMA 동적앵커 S1 포함·TP 단독 최적화 금지(holistic 한 세트·§16.2). 위험 등록: 발화 0 재발(W1·W4 연동 필요)·파리티 파괴(가드 선행)·측정 없는 stamp 금지. **W2-S5 잔여(2026-07-17)**: 스캐너 표시(DAY 0.5)↔실행(DAY 1.0) transient 이원화 = **W2-S5b 로 닫음(runtime 스코프·아래 행)**.

| W2-S5b | 실행 min-floor style wiring(size_long eod_flatten 배선·STOP_MIN_ATR_DAY env read) | [x] 완료 — order_loop `size_long(eod_flatten=_entry_spec.eod_flatten)`(structure_stop 과 동일 `_primary_pb` spec SSOT) + observe/order `SizingParams(stop_min_atr_day=env STOP_MIN_ATR_DAY)` 배선 + shadow 경로 `eod_flatten` 스레딩(observe `_route_eod_flatten`→consider_entry→consider_arm_limit→`_resolve_stop_qty`→size_long·IMMEDIATE/PULLBACK 둘 다). **파리티**: eod_flatten 기본 False = SWING 하한 = byte-identical(미지정 호출부 무변경)·DAY 만 0.5ATR min-floor(구조 스톱 타이트닝→qty↑·1R 예산 불변). **발주 게이트 무접촉**(사이징 stop 만·발주 4중 방어/kill/risk 초크포인트 무변경). 드리프트 가드(W2-S5 style-aware)가 표시↔실행 정합 강제. TDD +3(DAY<SWING·default byte-identical·PULLBACK 배선). `-k shadow_lifecycle` PASS·전체 11295 passed·ruff clean. verdict=self-reviewed, no cross-model. |
