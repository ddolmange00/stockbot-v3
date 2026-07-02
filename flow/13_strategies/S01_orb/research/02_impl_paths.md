# S01 자료조사 ② — 내부 구현 경로 (2026-07-03·researcher/opus·read-only)

> 전 항목 실코드 file:line 확인. 검수: self-reviewed, no cross-model.

## 🚨 MAJOR 선결 결함 — orb_high 레벨 producer 부재 (INTRADAY_ORB = 현재 트리거 dead)

`compute_orb()`(intraday_signals.py:134-220)가 range_high/low를 산출하지만 **어디에서도
`key_levels["orb_high"]`로 흘리지 않는다**: `intraday_vote()`(enrich/intraday.py:65-98)는
`key_levels={}`(:94) + 태그/raw만 emit. 소비자(watcher.py:38·conditions.py:265·
signals_assembler.py:75·candidate_writer.py:197)는 전부 read인데 writer 0 → watcher가
orb_high 부재로 영구 WATCH. **S01 1단계 = intraday_vote key_levels에
`{"orb_high": range_high, "orb_low": range_low}` 배선**(ranker `_merge_level`이 자동 병합·전파).

## 1. ORB 산출·분봉 경로

- 레인지 = `IntradayParams.orb_range_end`(기본 09:15, :61) 이전 봉 max/min — **param만 바꾸면
  5분 산출 가능**(함수 변경 불요·2회 호출).
- 분봉: KisIntradayBarsProvider(kis_intraday_provider.py:94-129) → fetch_intraday_minute_bars
  (kis_quote_feed.py:77-110·max_pages 14) → 09:00까지 역페이징. **10:00/11:30/15:20 전 시점에서
  09:00~09:05 봉 조회 가능**(≤13페이지) — 단 5m 특정 라이브 재확인은 미실행(probe memory가 전수조회
  실측으로 뒷받침).
- **분봉 영속 없음**(전역 grep 소비처 0·in-memory 캐시도 없음) → ORB 사후 재계산/오프라인 A/B 불가.
  사후검증 원하면 분봉 영속 or candidate 스탬프 별도 결정 필요.

## 2. 5m 변형 옵션별 수정 면적

| 옵션 | 면적 | 성격 |
|---|---|---|
| (a) 별도 playbook `INTRADAY_ORB_5M` | 11파일(schema·watcher·thesis·policy·classifier·defaults·strategy_spec[유일매핑=신규 StrategySpec 필요]·lens·registry) | 실 트리거 경로·전략 변형으로 등록 |
| (b) key_levels `orb_high_5m` + watcher 전략 파라미터 분기 | 중간(schema 필드+writer+parse+producer+watcher resolve 분기) | 실 트리거·전략 소유 파라미터 |
| (c) 측정 태그+레벨만 | 최소(schema 1필드+writer+producer) | trade-inert — **단 prior-first 하 "관찰만"은 금지 방향** |

⚠️ A/B 병행 트레이드의 구조 제약: 종목당 1슬롯이라 5m/15m 변형이 같은 종목을 경쟁하면 5m이
항상 선점(레인지 종료가 빠름) → 15m 표본 고사 = 진짜 A/B 아님. plan에서 결정.

## 3. EOD 강제청산 삽입 지점 — 루프 레벨(선례 동형)

- **선례 = stale-protection**: live `_stale_protection`(order_loop.py:1204·PROTECT 루프 :2608-2631
  dispatch)·shadow `consider_stale`(shadow_lifecycle.py:950·`_run_shadow_step` step-1 dispatch) —
  둘 다 PositionManager.manage **밖**. 결정적 근거: `manage(position, ctx)`는 ManageContext
  (last_price·data_ok)만 받고 **clock 없음** → 시각 판정은 manage 안에 못 넣음.
- 시각 기준: `KR_CONTINUOUS_CLOSE = 15:20`(market_session.py:38/47). "마감 N분 전" 헬퍼는 부재 —
  신규 비교 필요. shadow `_run_shadow_step`은 now·session_open 인자 가용(:717-718),
  live는 `effective_now` 가용(:3165).

## 4. 전략 플래그 운반 — P4 훅 패턴 재사용

`StrategySpec.eod_flatten: bool` 추가 → 루프에서 `resolve_strategy_id(position.strategy_id)`
직접 조회(EOD는 manage 밖이므로 `_params_for`가 아니라 루프 조회 — 같은 조인 키·같은
None=글로벌 규약). strategy_id는 이미 전 경로 관통(factory:107·store:104,189·shadow:706·재입양:479).

## 잔여(unverified)

fetch_minute_bars 내부 dedup/boundary 전문 미정독 · 5m 봉 라이브 재확인 미실행(다음 장중 probe 후보).
