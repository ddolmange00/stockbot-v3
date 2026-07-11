# S2 — 워치리스트 1급 큐레이션 SSOT (결과)

> 2026-07-11 완료. 커밋 = `7da35dc`. 체제 = Fable(lead: 판정 Q1~Q8·S2-c 재계약·FIX 판정) + opus 서브 4기
> (researcher 1 → coder a/b 1 → coder c[seed+러너] 1 → fix 1) + v3-quant 검수 1기(FIX-FIRST → 수정 완료).

## [원인] owner 통점 a(기록 안 됨)·b(감시 합류 없음)·c(등록/제거 기준 부재) — 근본은 큐레이션 SSOT 부재.
## [수정 내용]
- 큐레이션 원장 신설(`trade/strategy/watchlist.py` + `data/state/watchlist.json` — R6: thesis 측정치 미소유,
  read-time 조인) + D5 경로 SSOT 첫 조각(`trade/shared/paths.py`).
- 등록 = screener cohort ∨ maturation 태그 ∨ score컷(기본 off) — **D2 "grade 컷"은 스캔 시점 산출 불가로
  재정의**(조사 확정). 제거 = block-risk 즉시(수동 포함)·stale 5일(자동만)·retention 30일.
- universe seed 역배선: **측정 무결 설계** — 측정 모집단(universe·factor_snapshot·reject) byte-identical
  테스트 lock, seed는 별도 rank·파일 전용 합류·WATCHLIST_SEED provenance·honest-skip. 필터 탈락 종목이
  후보군에 합류함을 pytest 실증.
- 러너 활성: durable/on-demand 양쪽 주입(on-demand 미기록 해소). 판별자 결함(원 게이트 = production 영영
  dormant) coder 적발 → store-주입 판별로 교정(lead 승인).
- 검수 적발 근본수정 3: 테스트 실파일 오염(F1 — prune이 실레코드 삭제 가능했음)·seed 무음 절단→stale 오제거
  연쇄(F2 — top_n 가산 슬롯)·측정 판독 seed 미제외(F3 — tag_verdict 기본 제외).

## [영향 범위] scanner-side + 측정 판독 1점(tag_verdict). order-path diff 0(검수 확인). 실매매 게이트 무접촉.
## [검증 결과] 전체 **9460 passed / 2 skipped / 0 failed**(신규 실패 0) · ruff clean · 측정무결 byte-identical
테스트 · 신규 테스트 45+ · v3-quant 검수 FIX-FIRST 3건 전부 수정·재검 green. self-reviewed, no cross-model.

## [남은 위험 요소 — 귀속]
| # | 위험 | 해소 | 귀속 |
|---|---|---|---|
| 1 | universe 멤버 워치종목이 scout 게이트(rvol) 탈락 시 감시 비대칭(파일 미합류) | S3 결정핵에서 워치종목 스코어링 보장 설계(2단 라벨과 함께) | S3 |
| 2 | seed context_score 스케일 비대칭(소표본 fallback) — 현 소비자 대시보드뿐 | S3 랭킹 결합 시 정규화 재설계 | S3 |
| 3 | calendar-day stale(장기 휴장 직후 오발화 가능 — thesis 의미론 승계) | 거래일 캘린더 전환 여부 owner/S3 판단 | S3(낮음) |
| 4 | WatchlistCurationStore vs thesis WatchlistStore 오명 공존·구 리터럴 경로 산재 | thesis_store 리네임·경로 일원화 | S5/S7 |
| 5 | env 4키(WATCHLIST_*·DATA_STATE_DIR) 문서화·다중 프로세스 lost-update(atomic이라 손상 없음) | 러너/env 통합 시 문서화+단일 프로세스화로 자연 해소 | S4 |
| 6 | 수동 등록/제거의 owner 인터페이스 부재(코어 API만) | discord 명령 배선 | S6 |
