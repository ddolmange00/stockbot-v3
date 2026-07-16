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
