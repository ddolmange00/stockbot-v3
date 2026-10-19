# af — SB-43 / SB-43b (진행 메모)

- SB-43 (KR M1 수정주가 기준): main 632e24db `scripts/ops/repair_minute_basis.py` + 시험. dry run 00:16 = 18종목(정확 12), 커밋 31, read-back ok. 실행 = 46, 06:30 전(c2-hot 뒤). 보고 JSON C:\t\af-wp4a\sb43\.
- SB-43b (KIS 종가 단일가 15:32 라벨): 브랜치 wk/af-sb43 (C:\t\af-sb43\wt)
  - 576b4304 kis_minute.closing_auction_relabel + backfill 원주가 대조(커밋 전 lake D1 krx_openapi)
  - 03d5e6d9 scripts/ops/move_closing_auction.py (bars 15:30 새 행 + bars_ext 15:32 volume 0 revision). dry run 184 이동.
  - 할 일: 09:35 재채움 exit 확인 → 설치 없음 확인 → main 에 cherry-pick 두 커밋 → test_backfill_minute_bars + test_move_closing_auction + test_pykrx_containment.
  - 20:00 뒤 46 실행: (a) move dry→real (b) rebackfill\run.ps1 -Sample (c) run.ps1 (plan.json 34일 4,931 종목·일) (d) af 가 15:30 누락 재집계(scratch auction.py).
- corporate_actions: 병합·분할은 이미 있음(kis_ksd, 영구 id). SB-43 후속 메모(46 10-13 01:0x): 외국 기업 KDR 액면교체 비율 원천 없음(900110, 예탁원 액면 칸 0) → 다음 판 repair 의 corporate_actions 대조에서 "대조 불가" 표지. 비율 원천(KRX 변경상장 공시)은 KDR 이 다시 문제를 일으키면 그때. 다음 판 repair = 배수 판정에 corporate_actions 대조 추가.
- 데스크 live(stock-stream live/session.rs) 15:32 → After 표시 결함: Rust 수정은 4a 슬롯.
- 정리할 것: C:\tmp\af-sb43 (pytest basetemp, v0 scratch lake), worktree C:\t\af-sb43\wt (cherry-pick 뒤 remove).
