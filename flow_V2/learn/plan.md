---
component: learn
updated: 2026-07-17
---

# learn — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음.

## 참고

- [goal.md](goal.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W5 — learn 소유분 (lead 승인 2026-07-17 iter-11)
- W5-L1 [x]: 귀속 situation-키 확장 — situation·regime×side·situation×regime cohort를 **additive** key_fn 리포트로(기존 setup 축 대체 금지·sparse-cell no-promote[n<10 표본부족 노트]·honest-skip). situation=진입 stamped strategy_id 레지스트리 파생(생산자 W1-C2 무접촉·중복저장 0·구 레코드 소급), regime=feature_snapshot(생산자 배선 시 채워짐). cohort_report v1→v2. run_eod_cohort 가 리포트 dict 전체를 직렬화(dead 아님). 26 test(신규 9)·pytest exit=0. 크립토 P9(engine-keyed 측정 오염) 예방.
- W5-L2 [ ]: entry-deny 원장 — EntryAction.BLOCK/REJECT(reason·hard_block·ctx) jsonl 영속 + reject_tracker.forward 추적(검열 방지 — deny 정오 측정). 배출 지점=entry 소유 → W1 안정 후.
- W5-L3 [ ]: M-harness 고아 체인(entry_selection_report+manage_resim_replay+manage_resim ~898줄) 처분 — CLI 배선 or 삭제. 🔴 owner 판단 항목(§7 P-3).
- 전략 플래그(R6): frozen AcceptanceSpec·DSR/PBO·purged WFA·point-in-time correction 부재 = 크립토 09 대비 최대 델타 — 캠페인 밖 로드맵 후보로 owner 보고.
- W5-L1b [x] (v2 전제정정판·lead 승인 소스 = ①`ev.regime_state_used`, 2026-07-17): regime 축 스레딩 완료 — (구 BLOCKED 사유였던 "CandidateItem.market_regime 스레딩"은 전제 오류로 폐기·소스 = board-routed `regime_state_used`[look-ahead-safe·결정 tick 산출]로 확정). **shadow**: consider_entry/consider_arm_limit/consider_plan_entry/consider_breakout_retest_plan(+_finalize_ladder_plan)에 `regime_state` additive kwarg → prov `regime_state_used` 동결(ARM/plan 은 D7 왕복 보존 = 결정 tick 값) → `_build_entry_snapshot` 이 값 있을 때만 `feature_snapshot["market_regime"]` 기입(honest·부재=키 생략=구 레코드 동형). observe_loop `_shadow_enter_or_plan` 3 경로가 `ev.regime_state_used` 전달. **live**: `EntryDecision.regime_state` carrier 신설(carrier-only·to_dict 미포함=저널 스키마 무확장·structure_lo 동형) + entry_decider decide/_build 스탬프(진입 결정만) + order_loop 2 생산 지점(decide 호출부 + `_submit_ladder_leg1` 직접조립 leg1) `_regime_used` 전달 → trade_journal_sink 가 `feature_snapshot["market_regime"]` 기입. **통합 검증**: 신규 journal 레코드 → build_cohort_report `regime_side_cohorts` 실채움 라운드트립 테스트(`test_regime_round_trips_into_cohort_regime_side_axis`). 신규 테스트 10종·타깃 459 passed·전체 11306 passed/2 skipped(pyarrow 기존)·ruff clean.
