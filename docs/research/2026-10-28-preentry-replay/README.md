# 2026-10-28 PB-BRK 돌파 직전 선진입 재생 (리드 설계 10-28, 기준 사전 고정)

정본 = `plan/impl/STR-32-playbooks.md` §2-2. 이 폴더는 그 판정의 재현 재료다.

- `replay.py` — 읽기 전용(lake `analysis/setup_events` CURRENT 세대, `canonical/bars/tf=D1` CURRENT 세대). 모집단·팔·손절 모형·지표·분할·선적 기준이 머리말에 결과 전 문구 그대로 있다. 출력 `replay_rows.csv`(약 17만 행)는 스크립트 옆에 쓰며 커밋하지 않는다 — 스크래치 사본에서 돌린다.
- `summ.py` — `replay_rows.csv` 를 다시 요약(2 세션 손절 집계 버그 수정 뒤의 표 = `summary.txt`).
- `run1_scan_x_stop2bug.txt` — 첫 실행: 손절 = 셋업 X(실가동보다 3.6 ATR 깊음)이고 2 세션 손절 집계가 object 열 평균이라 틀렸다. 기준 판정에 쓰지 않았고, 손절 모형 교체(H1 근사)는 기준 판정 전에 했다.
- `grade_impact.py` — 10-28 후보의 종목 등급 분포(옛 규칙 = 커버리지 0.5, 새 규칙 = 아는 항목만). `runtime.sqlite` `candidate_day`(`?mode=ro`) + lake `scrin_story`. Rust 규칙의 Python 이식이라 근사다.

판정(평가 창 = 마지막 60 세션, m = 보정 창에서 고른 1.0): 진입 −1.0 ATR(옛 0.0) · 체결률 46.8 % · 2 세션 손절 10.1 % 대 6.3 % → 둘째 기준 불통과, 선진입은 코드에 넣지 않았다. X 1 ATR 여유(옛 진입): 2 세션 손절 5.3 % 대 6.3 % → 넣었다.

한계: 띠(STRUCTURE.CONFLUENCE) 이력이 없어 X 를 D1 스윙 저점으로 근사했다. 일봉만 써서 같은 날 체결·손절 순서는 보수적으로(지정가는 체결 뒤 손절, 돌파는 장중 저가가 H 이하면 그날 손절) 둔다. US M1 은 09-04 부터, KR M1 은 08-20 부터라 분봉 순서 검증은 하지 않았다.
