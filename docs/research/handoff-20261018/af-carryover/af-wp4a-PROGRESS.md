# af — STR-32 WP4a 레벨 엔진 (진행 메모)

- 지시: 리드 46, 2026-10-12 23:xx~10-13 01:xx. 명세 plan/impl/STR-32-playbooks.md §1-1 (v0.9), §6-1.
- worktree C:\t\af-wp4a\wt, 브랜치 wk/af-wp4a (d3ced716 위). 전부 컴파일 전 — 4a cargo 슬롯(46 배정) 대기.
  - 07478249 volume_profile.rs + golden (02 슬롯 A 에서 같이 컴파일: 02 브랜치 str32-confirm 에 cherry-pick)
  - 4ecef251 stock-stream live/fetch.rs 15:32 종가 단일가 → 15:30 (J 피드만, SB-43b 데스크)
  - c8dd1cfe swings: PivotTimeframe + pivot_params (W1/D1/H1/M15 표, 02 도 사용 — 6fcfa7cb 로 cherry-pick 됨)
  - 6cc3f3d6 level_engine.rs + golden (zones TF 별 재사용, E1–E6 근거, 띠 두 폭 방식, 강도·상태)
- 4a 슬롯 시험: cargo test -p stock-data --test golden_volume_profile --test golden_level_engine --lib structure ; -p stock-stream --lib live::fetch ; clippy -p stock-data -p stock-stream --tests -D warnings ; fmt --check 두 crate.
- 다음: (1) 세션 매물대 파생 데이터셋(스키마·생산자·백필 스크립트·dry run, 원천 크레온 5m 원주가 + lake M1 CURRENT, 08-21~09-01 겹침 대조 합격 조건) (2) derive.rs STRUCTURE.CONFLUENCE 생산자(W1·D1·H1 + M15 HOT, abi IDS·골든·schema 같은 커밋) (3) 실차트 골든 KR·US (4) 4b·4c.
- 정민님 10-13 00:0x: 지지율 연구는 주식 정의(정규장·갭 별도·가격제한 고착 제외·세션 지평·같은 날 같은 변동성 무작위), 결과는 가중표 근거로만.
- 금지 창: 10-13 07:20~09:00 cargo·무거운 작업 금지(SB-40).
