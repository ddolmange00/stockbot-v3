# Stage 01_discovery — 자료조사

> 발굴 펀넬 4 서브패키지(gates·classify·providers·orchestration)의 이동 안전성 + 보완항 식별. 자료조사 = 코드분석.
> 무기고 동원 결론: gates 4종은 **이미 증거 기반**(V2 검증표·라이브 probe·SSOT 임계)이라 외부 재조사 한계효용 낮음.

## 1. gates (hard 필터 + cheap scout 4종)

| 모듈 | 역할 | 알고리즘 | 결함 |
|---|---|---|---|
| data_quality_gate | STALE/CORRUPT 탐지 | `_is_corrupt` 9 numeric finite + 12 OHLC 불변식·exact-stale(주말/공휴일-safe) | 없음 |
| stock_status | KR 거래상태 hard 필터 | iscd 코드표 OR 전용 Y/N 플래그(union=고recall)·unknown fail-open | 없음 |
| universe_filter | 시총·거래대금·가격 | `passes_kr_universe` SSOT 재사용·turnover 공식값 우선 fallback(50억 경계 오판 제거) | 없음 |
| cheap_scout_runner | RVOL+레벨근접 scout | rvol_score(cap 10x)·level_proximity(0.5ATR=100,2ATR=0)·0.5/0.5 가중·min_rvol 1.5·min_score 40 | 튜닝=측정-게이트(동결) |

- stock_status **정직 한계**: 'Y'=block은 정상 전수 'N' 패턴+명명규약 추론(양성 케이스 미관측)·라이브 데이터 게이트(웹조사 불가).
- 측정-후 보완(prior-first 기록): ①scout 가중·cap·임계 forward edge 재보정 ②stock_status 'Y' 양성확증
  ③data_quality expected_bar_date 항상 주입 여부 점검(legacy heuristic 잔존).

## 2. classify (candidate_type_classifier 113줄)

- `classify(scout, params)` → 다중라벨(EVENT_DRIVEN·GAP_FOLLOW·INTRADAY_{MOMENTUM,ORB,VWAP}·SWING_{BREAKOUT,PULLBACK}).
  dedup(`dict.fromkeys`)·빈 라벨 fallback(INTRADAY_MOMENTUM)·7 임계 `__post_init__` finite>0 검증·env `SCAN_CLASSIFY_*`.
- **결함 발견(원칙 D div-by-zero)**: `_near_vwap = abs(close-vwap)/vwap` — vwap>0 가드 없음. classify는
  `bar.vwap is not None`만 확인·`data_quality_gate._is_corrupt` numeric 검사에 vwap 미포함 → vwap=0 봉이
  게이트 통과 후 classify 도달 → ZeroDivisionError. **채택·수정**(`bar.vwap > 0` 가드·유효데이터 불변).
- 7 임계 defaults(rvol_momentum 2.0·orb 1.5·gap 1%·event 5x·level_prox 50·vwap_tol 0.5%·near_level_atr 0.5) = forward 재보정.

## 3. providers (20 모듈·순수 I/O 배관)

- KIS 8(quote_feed·intraday·order_book·broker·credit·frgnmem·fundamentals·stock_status) · KRX 10(universe·ohlcv·bar·
  breadth·factor·rs·sector·investor_flow·short_interest·session) · naver_news · dart_client.
- 외부 의존 대부분 engine.shared(logging 10·kis.client 7·kis.auth 7·kis_minute_records 6·daily_bar 4). 점수/임계 없음.
- **Codex 배치 스캔 3 MAJOR 잠재결함 적출**(이동 무관·pre-existing·partial-market 빈응답을 정상 둔갑):
  - #1 krx_bar_provider: KOSDAQ 빈응답→KOSPI-only universe(floor가 merged TOTAL만 검사) → **owner 정책결정**(REVERT·미적용).
  - #2 krx_breadth_provider:103: `_build`이 ALL-empty만 검사→partial-empty 시 KOSPI-only breadth → **수정**(per-submarket None+회귀test).
  - #3 live_providers sector RS: partial-empty→KOSPI-only benchmark → **수정**(per-market None+신규 test_live_providers).
  - krx_ohlcv/universe/fundamentals/quote/factor/rs div0·None·lookahead = clean.

## 4. orchestration (scan_orchestrator 650·provider_bundle 93·live_providers 349)

- 오케스트레이션/배선/빌더(점수·임계 0) → byte-identical 이동. scan_orchestrator가 ~15 scanner 모듈 import(대부분
  각 stage 미이동 시점의 과도기 ref·순환 0 확인).
- **Codex C 적출(§5b)**: ScanReport.candidate_count/reject accepted_count = `min(len(ranked),top_n)` 사전계산이나
  candidate_writer가 whitelist 위반 후보 quarantine→backfill → **quarantine ∧ thin-ranked** 조건에서만 불일치(LOW).
  근본=writer가 path만 반환 → 05 candidate_writer 마이그레이션 시 수정(→ 05 research).
