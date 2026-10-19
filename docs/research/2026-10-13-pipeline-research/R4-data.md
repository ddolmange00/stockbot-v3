# R4 — 수집 데이터 전수 목록과 매매 판단 사용 여부 (2026-10-13)

## 0. 조사 범위와 분류 기준

- 근거 코드 = 릴리스 worktree `C:\t\33-int` (HEAD `ada257c59`). 아래의 파일:줄은 이 트리 기준이다. 경로 접두 `host/` = `rust/stock-host/src/composition/`, `stream/` = `rust/stock-stream/src/`, `jobs/` = `scripts/ops/data_jobs/`.
- 주기 = `schtasks /query /v`(읽기 전용, 2026-10-13 시점)의 `\STOCK\` 작업이다. "사용 안 함" 작업은 비활성으로 적었다.
- data/·env 파일은 읽지 않았다. 데이터셋 이름과 소비 관계는 코드에서만 확인했다.
- "미소비" 판정의 검색 범위 = `git grep`으로 `rust/`(테스트·fixture 제외)·`python/`·`scripts/`·`ui/desk/src`, 그리고 `rust/stock-host/src/composition` 전체를 읽은 결과다. 이 범위 밖(예: 설치된 C:\stock 별도 스크립트)은 확인하지 않았다.

**판단 경로(이 빌드에서 매매에 닿는 곳은 여기뿐이다)**: 발견(`host/discovery.rs`: 돌파·셋업·장중 모멘텀) → 유니버스 관문(`universe_gate.rs`·`us_universe_gate.rs`) → 시나리오 팩토리 → 진입 관문(`host/plan.rs:40-73` 표) → 점수표(`score_inputs.rs`·`score_geometry.rs`, 임계 미달 거부와 등급별 위험 단계, `plan.rs:2804-2832`) → 사이징(1R·ADV 1 %·명목 상한, `sizing_context` `runner.rs:7219~`) → 보유 관리·청산(`manage.rs`, `forecast_inputs.rs`, `disclosure.rs` ⑤).

**분류 기호**
- **결정** = 위 경로의 관문·발견·사이징·관리·청산 값이 이 데이터로 바뀐다.
- **결정-한정** = §3-3 등급과 HIDDEN_GEM 등급을 거쳐 **스타터(§5-2) 등급·소스 축에만** 닿는다(`runner.rs:8964` `screen_inputs` → `runner.rs:8986` `plan_account_starters`). 그것도 셋업 쌍의 timing이 `LineCross`인 경우뿐이다(`plan.rs:1607` `takes_starter`). S11은 스타터가 없다.
- **간접** = 다른 데이터셋을 거쳐 결정에 닿는다(예: 기업행위 → 가격 기준).
- **관측** = 기록만 하고 가중은 0이다(candidate_tags·tag_edge·CAPITAL_DECISION 각인).
- **데스크** = 화면만 쓴다.
- **미소비** = 검색 범위 안에 읽는 쪽이 없다.

---

## 1. 전수 표

### A. 실시간 수집기(`stock-stream`, 장중 상주)

| # | 데이터 | 시장 | 원천/TR | 주기·가용(PIT) | 저장 | 생산자 | 결정 소비 | 그 밖 | 분류 |
|---|---|---|---|---|---|---|---|---|---|
| A1 | S1 체결봉 | KR/US | KIS WS `H0STCNT0` / `HDFSCNT0` | HOT 종목만, 실시간(소켓 40 wire unit, KR은 종목당 체결+호가 2칸). `bars.v2` 행마다 수신 시각 | lake `bars/tf=S1` | `stream/pipeline.rs` | `host/lake_tail.rs:206-216`(Prints) → 보유 마크 `on_mark`, `SESSION.ACTIVITY`(tick_rvol·누적대금, `derive.rs`), 마켓 이벤트 15분 관문(`plan.rs:60`), 종가 확인 | 데스크 차트 | **결정** |
| A2 | REST 분봉 테이프 | KR/US | `FHKST03010200` / `HHDFS76950200` | HOT 수요 종목마다 분당 1회, 완료된 분만 기록(MINUTE_SETTLE) | lake `bars_rest/tf=M1` | `stream/tape.rs` | `lake_tail.rs:208,217` → M5/M15/M30/H1 레인, CONFLUENCE 장중 재계산, 점수 `vwap_position_sigma`·`intraday_change_pct`, S11 시나리오·트리거(`discovery.rs:150-160`), confirm_tf M5 | — | **결정** |
| A3 | REST 연장세션 분봉 | KR/US | 같음(장전·장후 분) | 같음 | lake `bars_rest_ext` | `stream/tape.rs` | 없음 | `surface_http/analysis/chart.rs` | **데스크** |
| A4 | 최우선 호가 | KR/US | WS `H0STASP0`/`HDFSASP0`. REST `FHKST01010200`/`HHDFS76200100`는 M15 경계에 소켓 밖 종목, 그리고 `pending_book` 수초 주기 | 초 단위. REST 행은 수신 시각을, WS 행은 이벤트 시각을 신선도로 본다 | lake `quotes`(`quotes.v2`) | `stream/quotes.rs`, `pending_book.rs` | `plan.rs:61` 호가 관문(없음·STALE 30 s·비정상이면 DATA_NOT_READY), 스프레드 50bp 각인(`plan.rs:66`, 거부 안 함), 관리 측 호가 부재 | — | **결정** |
| A5 | **5호가 잔량 합** (`bid_depth`/`ask_depth`) | KR(US는 NULL) | 같은 호가 | 같음 | `quotes.v2` 열 | `stream/quotes.rs:198-259` | **없음**. stock-host 전체에서 읽는 곳 0건 | 없음 | **미소비** |
| A6 | 10단계 호가·총잔량 | KR | WS `H0STASP0`, REST `FHKST01010200` | 수신은 하지만 lake에는 상위 5합만 남기고 나머지는 버린다 | 데스크 `live_view.v2` 캐시만(`stream/live/fetch.rs:426`) | — | 없음 | 데스크 종목 화면 | **데스크**(lake에서 버림) |
| A7 | 체결강도 CTTR | KR | `H0STCNT0` 필드 | `fields.rs`에 있으나 디코드하지 않음(STR-32 §4 a) | — | — | 없음 | 없음 | **수신 후 버림** |
| A8 | 매수·매도 주도(TradeSide) | KR | `H0STCNT0` | 디코드하지만 M1 집계에서 버림(STR-32 §4 a) | — | — | 없음 | 없음 | **수신 후 버림** |
| A9 | NXT 체결 | KR | `H0NXCNT0` | 구독 안 함(`stream/collector.rs:1186`, 소켓 칸 절약). 파이프라인은 세기만 한다(`pipeline.rs:80`) | — | — | 없음 | 없음 | **미수집** |
| A10 | VI 상태 | KR | `FHKST01010100` `vi_cls_code`/`ovtm_vi_cls_code` | hot_demand의 KR 보유·주문·시나리오 준비 종목, 10초 폴. 최대 나이 30 s | lake `vi_state`(`vi_state.v1`) | `stream/vi.rs` | `plan.rs:62-63` X-3(VI_ACTIVE·60 s 보류·VI_UNKNOWN), 관리 `add_gate`(스타터·사다리·⑥.5) | — | **결정** |
| A11 | 순위 목록 | KR: VOLUME `FHPST01710000`·FLUCT `FHPST01700000`(보드 0001/1001). US: `US_UP` `HHDFS76290000`·`US_AMOUNT` `HHDFS76320010` (`host/../deploy.rs:201`) | 정규장 매분, 목록당 30줄. `RANK_MAX_AGE` 지나면 stale | lake `rank_snap`(`rank_snap.v1`) | `stream/ranks.rs` | 발견: `discovery.rs:1391-1398` S11 장중 모멘텀(**두 시장 순위책을 모두 돈다**. `runner.rs:7640` KR·US 루프와 `gate_us_discoveries` `runner.rs:7799`). 점수: `intraday_rank`·`intraday_change_pct`·`sector_hot_count`·`sector_return_today_pct`(`runner.rs:6708-6760`, `score_inputs.rs`) | 체결강도 목록 `FHPST01680000`은 배포 설정에 없음 | **결정** |
| A12 | 구독 커버리지 | KR/US | 수집기 내부 | 구독 구간마다 | lake `stream_coverage` | `stream/coverage.rs` | 없음(읽는 곳은 `lake_gc`뿐) | 없음 | **미소비**(진단) |
| A13 | 시장지도 스윕 | KR 업종지수 `FHPUP02100000`(46코드), KR 멀티시세 `FHKST11300006`, US `HHDFS00000300` | 정규장 cadence. 시점 계약 없음 | `<state>/live_sweep.v1.sqlite` | `stream/live/sweep.rs` | 없음("the runner never reads its file") | 데스크 장중 지도 | **데스크** |
| A14 | 데스크 라이브 뷰 | KR/US | `FHKST03010230`·`FHKST01010200`·`HHDFS76950200`·`HHDFS76200100` | 사람이 볼 때만 | `live_view.v2.sqlite` | `stream/live/watch.rs` | 없음 | 데스크 차트 | **데스크** |

### B. 봉·세션 값·기준 원장(배치)

| # | 데이터 | 시장 | 원천 | 주기·가용 | 저장 | 생산자 | 결정 소비 | 그 밖 | 분류 |
|---|---|---|---|---|---|---|---|---|---|
| B1 | D1 일봉 | KR | KRX Open API 보드(`--provider krx`) | S+1 08:15·09:20(`STOCK Ingest D1 KR morning` = `kr-morning-chain.cmd`). 커밋 시계 | lake `bars/tf=D1` | `scripts/ops/ingest_daily.py` | 전 경로: `lake_daily.rs` → `derive.rs`(ATR·돌파·셋업·존·CONFLUENCE·추세), 발견, 유니버스, 등급, 점수 기하, 국면·시장폭, 전망 | 데스크 | **결정** |
| B2 | D1 일봉 | US | KIS `kis_us` | 07:00·08:00 KST 매일, 확정 20:20 화~토(`us-daily-final.cmd`), 아틀라스 5세션 07:15 | 같음 | `ingest_daily.py`, `backfill_us_daily.py` | 같음 | 아틀라스(US 명부 전 종목) | **결정** |
| B3 | 기준지수·참조 ETF D1 | KR KOSPI · US SPY·QQQ·섹터 SPDR 11 | KIS | KOSPI·SPY = `ingest_daily.py:25-31`이 매 실행 창 전체를 다시 받는다(B1·B2와 같은 시각). QQQ·SPDR = `reference_etfs` 화~토 07:30 | `bars/tf=D1` | `jobs/reference_etfs.py` | KOSPI·SPY·QQQ: `regime_basis.rs`(regime_mult·vol_mult, **곱수는 기록만**), `BENCHMARK.MA50_MA200`, `REGIME.COMPOSITE`(점수 `regime_index_vs_sma200_pct`), 전망 국면 바이어스(`forecast_inputs.rs`) | 섹터 SPDR 11종 = 가중 0(`regime_basis.rs` 모듈 문서) | **결정**(SPDR는 미소비) |
| B4 | W1 | KR/US | D1 롤업 | 러너 내부 | 메모리 | `bars.rs` | 존, CONFLUENCE `trend_w1` | — | **결정** |
| B5 | 과거 M1(제공자 백필) | KR | KIS 국내 분봉 이력 | 평일 20:05, 대금 상위 4,000종목 1세션(`minute-kr-daily.cmd`). 백필 시점 수정가 함정이 있다(메모리 10-12) | lake `bars/tf=M1` | `scripts/ops/backfill_minute_bars.py` | **간접**: 부팅 때 M15/M30/H1 레인 시드(`lake_intraday.rs`, 오늘 이전 세션만) | 데스크 차트, `volume_profiles` 원천 | **간접** |
| B6 | 과거 M1 | US | KIS 해외 분봉 | 화~토 10:20, 500종목(`minute-us.cmd 1 500`) | 같음 | 같음 | 같음 | 같음 | **간접** |
| B7 | 연장세션 분봉(제공자) | KR 16–20시 / US 장전·장후 | 같은 백필 | 같음 | lake `bars_ext` | `backfill_minute_bars.py` | **간접**: KR 정규장 거래량 계산 입력(`kr_regular_session_values.py:157`) | 데스크 차트 | **간접**(애프터마켓 체결 자체는 미소비) |
| B8 | 정규장 거래량 | KR | B1 − 애프터마켓(B5·B7) | 08:15 체인 1b + 20:05 저녁. 수신 +15분 | lake `regular_session_values` | `scripts/ops/kr_regular_session_values.py` | `derive.rs` STRUCTURE.SETUPS 거래량 대체(없으면 `REGULAR_VOLUME_UNKNOWN`) | — | **결정** |
| B9 | 공식 거래대금 | KR | KRX 보드 `ACC_TRDVAL` | 08:15 체인 7단계. 수신 +15분 | lake `daily_values` | `scripts/ops/backfill_kr_values.py` | `universe_gate.rs`(20세션 평균 대금 ≥10억, n≥5), `liquidity_floor.rs`, `derive_grade.rs`, ADV(`forecast_inputs::indicator_adv` → `plan.rs:66` ADV 1 %) | — | **결정** |
| B10 | 공식 거래대금 | US | KIS `HHDFS76240000` `tamt` | **정기 예약 없음**(`us-values.cmd`를 부르는 작업이 schtasks·C:\stock\bin·scripts/ops/bin에 없다). 다만 US D1 자체가 KIS `tamt`를 대금으로 싣는다(`providers/us/kis_daily.py:242-245`, 없으면 DEGRADED). 그래서 이 값은 대금이 빠진 봉만 메운다 | 같음 | `backfill_us_values.py` | `us_universe_gate.rs`(20세션 평균 대금 1,000만 USD) | — | **결정**(보조. 예약이 없어도 영향은 대금 없는 봉에 한정) |
| B11 | 세션 매물대 | KR | lake M1 또는 크레온 5분 | **1회성**(예약 없음) | lake `volume_profiles` | `scripts/ops/build_session_profiles.py` | 없음. `derive.rs:458-465` `vp_evidence = NOT_READY` | — | **미소비**(생산 대기) |
| B12 | 기업행위 원장 | KR/US | events의 `dart_ds005`·`kis_ksd`·`kis_us_rights`·`massive_ca`·`tiingo_actions` | 커밋 KR 평일 20:40, US 화~토 07:40 | lake `corporate_actions` | `jobs/corporate_actions.py` | `derive_basis.rs:56` 가격 기준(ATR·돌파·셋업·존·등급 전부), 상한가 계산 `runner.rs:6601` | 데스크 보유 사건 | **결정** |
| B13 | 분할 팩트체크 판정 | US | 수동 CSV | 수동, `pending breaks US` 22:30 | lake `break_verdicts` | `commit_break_verdicts.py` | `derive_basis.rs:15`(DATA_ERROR면 자름) | 차트 | **결정** |
| B14 | 종목 마스터 | KR/US | KIS·KRX·SEC·Massive | 수시, `kr_listing_history` 화~토 08:15, us_identity 21:20·21:40·21:55 | lake `symbol_master` | `stock-symbol`, `stockbot_io.jobs.*identity*` | 식별자 해석(`runner_inputs.rs` "Identity") | — | **결정**(식별) |
| B15 | 종목 참조(섹터·시총) | KR `kis_sector_master`·`kis_value_master`·`krx_openapi_daily`. US `nasdaq_screener` | US 매일 08:30, KR 08:15 체인 5단계. 원천 공개 시각과 수신 시각 | 분석 lake `instrument_reference` | `jobs/analysis_universe.py`(US 스크리너 캐시는 `us_market_daily` 화~토 07:45) | `derive_reference.rs:57,263` → KR 시총 500억 관문, US 3억 USD 관문, 등급 섹터 RS, US 레짐 기준 지수 선택, 점수 `sector_leader_rank`·`sector_rs_strength`·`sector_return_today_pct` | 아틀라스 | **결정** |
| B16 | 유니버스 판본 | US | 월 판본 파일 | 매월 1일 08:00 | `us_universe` 파일 | `us-universe-monthly.cmd` | `deploy.rs:1274-1279` `latest_valid` → 러너 US 종목 집합(건수는 이번에 확인 안 함) | — | **결정** |
| B17 | 셋업 자본 우선순위 표 | KR/US | L2 측정 작업 | 배포 시 고정(sha256) | `strategies/capital/setup_priority.v1.json` | L2 작업 | `setup_priority.rs` → 계획기 자본 순위 | — | **결정**(배포 고정) |

### C. features(종목 범위, `data/lake/features`)

| # | 세트 | 시장 | 원천/TR | 주기·가용 | 생산자 | 결정 소비 | 그 밖 | 분류 |
|---|---|---|---|---|---|---|---|---|
| C1 | `kr_status` | KR | `FHKST01010100` 상태 칸 | 평일 07:40 전 종목, 09:00–15:30 15분마다 HOT(`kr_status_hot`). 실행 +15분 | `jobs/symbol_features.py` | `plan.rs:58-59` A16 지정 차단, `universe_gate.rs` 지정 | — | **결정** |
| C2 | `scrin_fund` (`fund_quality_strong`·`sue_premium`) | KR/US | 분석 lake `fundamental_periods` | KR S+1 08:15 체인 3단계, US 화~토 20:45 | `jobs/screen_inputs.py` → `stock-analysis screen-inputs` | §3-3 등급 → 스타터(`runner.rs:8964`) | candidate_tags | **결정-한정** |
| C3 | `scrin_flow` (`supply_streak`·`supply_accel`) | KR | `state/acc_inputs/KR` 최신 문서의 flows(← `investor_flows`) | 같음 | 같음 | 같음 | 같음 | **결정-한정** |
| C4 | `scrin_short` (`short_cover` / `short_surge`·`_proxy`) | KR | `kr_loan`·`kr_ssts`·`state/krx_supply_short`(MDC CSV) | 같음 | 같음 | `short_cover` 등급만. surge 2종은 관측(`runner_inputs.rs:130-135`) | 같음 | **결정-한정**/관측 |
| C5 | `scrin_select` | KR | 선택 품질 규칙·D3 필터 | 같음 | 같음 | 없음(가중 0, `runner.rs:5018`) | candidate_tags | **관측** |
| C6 | `scan_setup` | KR/US | `stock-analysis setup-facts` | KR 체인 2단계, US 화~토 20:50 | `jobs/setup_facts.py` | 없음(`runner.rs:5014` 태그만). 발견은 러너가 D1에서 직접 만든 `STRUCTURE.SETUPS`를 읽는다 | candidate_tags | **관측** |
| C7 | `kr_est` | KR | `HHKST668300C0` 종목 추정실적 | 평일 20:10 | `symbol_features.py` | 없음 | 없음 | **미소비** |
| C8 | `kr_pgm_stk`·`kr_trdvol` | KR | `FHPPG04650201` 종목 프로그램매매 · `FHKST03010800` 일별 매수/매도 체결량 | 평일 20:30 | 같음 | 없음(rust git grep 0건) | 없음 | **미소비** |
| C9 | `kr_loan`·`kr_ssts` | KR | `HHPST074500C0` 대차 · `FHPST04830000` 공매도 | 평일 20:50 | 같음 | 간접 → C4 | — | **간접** |
| C10 | `us_rank`·`us_ind` | US | KIS 해외 순위 5종 × NAS/NYS/AMS, 업종 구성 | 화~토 07:00 | 같음 | 없음(러너의 `us_rank_book`은 A11 `rank_snap`이지 이 세트가 아니다) | `us_ind`는 `surface_http/models.rs` | **미소비**/데스크 |
| C11 | `us_shint` | US | FINRA 공매도 잔고 | 매일 07:45 | `jobs/open_data.py` | 없음. US `short_cover_finra`는 산출되지만 러너가 채택하지 않음(`runner_inputs.rs:130-135`) | — | **관측** |
| C12 | 시장 범위 features (`scope=MARKET`): KIS daily·preopen·intraday 지수·등락, `kr_fear_greed`, `kr_breadth_*`, ECOS, CNN, `kis_obs`(KR 시장 프로그램매매·시장자금·USD/KRW, US 해외지수), `us_breadth_*` | KR/US | KIS·KRX·ECOS·CNN | KR 07:30·07:50/18:40·08:25부터 5분 반복·19:20, US 매시·08:10, 07:45 | `jobs/market_context.py`, `us_market_daily.py` | 없음. 러너가 읽는 MARKETWIDE 행은 `macro_releases`뿐이다(`runner_inputs.rs:791`). 국면·시장폭은 러너가 D1에서 다시 계산한다(`derive_regime.rs`) | `/api/v1/market-context`, 브리핑, 공포탐욕 팝오버 | **데스크** |

### D. 이벤트(lake `events`)·상태 파일

| # | 데이터 | 시장 | 원천 | 주기·가용 | 생산자 | 결정 소비 | 그 밖 | 분류 |
|---|---|---|---|---|---|---|---|---|
| D1 | `dart_list_poll` | KR | DART `list.json` B·I, HOT 대상 | 평일 07:00부터 5분 반복(작업 정의에 종료 시각 없음. 문서 권장은 19:00까지). 최초 수신 +2분 | `poll_adverse_disclosures.py` | A11 같은 세션 차단(`disclosure.rs`, `plan.rs:56`), ⑤ 청산, 감자·유증 동결, 점수 `catalyst_today`·`no_news_window`(`runner.rs:7112-7160`, `7176`) | — | **결정** |
| D2 | SEC 제출 폴(8-K 등) | US | SEC submissions, HOT 대상 CIK | 월~토 18:00부터 5분마다. `sec_filings_us`(유니버스 전체) 단계는 **예약 없음** | 같음 | 없음. 러너는 KR 원천만 읽는다(`runner_inputs.rs:119`). `disclosure.rs:395-401` `US_8K_NOT_WIRED` | — | **미소비** |
| D3 | `macro_releases` (+FOMC) | GLOBAL | 매크로 일정 원장 | 07:05 FOMC, 07:15·21:15. 수신 +2분 | `runner_inputs.py` | `plan.rs:1086` **기록만**("recorded, never applied (decision h)") | 데스크 | **관측** |
| D4 | `dart_ds005` | KR | 주요사항 36종, 분할·병합, 배당 | 평일 19:40 | `jobs/kr_events.py` | 간접 → B12 | 보유 사건 | **간접** |
| D5 | `kis_ksd` | KR | 예탁원 일정 12종 | 평일 20:00 | 같음 | 간접 → B12 | `holding_events.rs`, `execution/share_actions.rs`(참조 존재까지만 확인) | **간접** |
| D6 | `kis_vi` | KR | VI 현황 `FHPST01390000`(최근 7일) | 평일 16:10 | 같음 | 없음(실시간 VI는 A10) | 없음 | **미소비** |
| D7 | `kis_us_rights`·`massive_ca` | US | KIS 해외 권리(패키지 US 135종목), Massive 분할·배당 | 화~토 07:10, 07:20 | 같음 | 간접 → B12 | — | **간접** |
| D8 | `luxalgo_mt` | US | 13F·Form 3/4/5 덤프 | 매일 02:10 | `open_data.py us_trackers` | 없음 | 없음 | **미소비** |
| D9 | `av_estimates` | US | Alpha Vantage 추정치(일 20콜) | 매일 09:40 | `open_data.py` | 없음 | 없음 | **미소비** |
| D10 | `acc_inputs.v1` | KR | DART 재무·자사주·내부자·B/I 공시 목록, KIS 투자의견, `investor_flows` 수급, 실적일 | 평일 19:30. 생성 +120 s | `ingest_acc_inputs.py` | A11 90일 차단·미상 관문(`plan.rs:56-57`), ⑤ 청산·동결, `catalyst_today`·`no_news_window`, `HIDDEN_GEM.GRADE`(`derive_acc.rs`) → S04 1.6.0 스타터 소스(CONFIRMATORY), `THESIS.INVALIDATION` | `hidden_gem.rs` 화면 | **결정** |
| D11 | `acc_inputs.v1` | US | SEC companyfacts, Form 4 제출일, 8-K 2.02·10-Q/K 제출일. 커버리지·자사주·수급·공시 목록은 UNSUPPORTED | 화~토 19:30 | 같음 | HIDDEN_GEM 등급 입력만. US A11은 NotApplicable(통과) | — | **결정-한정** |
| D12 | `ownership_events.v1` | KR/US | 지분 변동 공시 | KR 12:10·19:10, US 11:30·21:00 | `ingest_ownership.py` | 없음 | `surface_http/briefing.rs` | **데스크** |

### E. 수급·공매도

| # | 데이터 | 시장 | 원천 | 주기·가용 | 저장 | 결정 소비 | 그 밖 | 분류 |
|---|---|---|---|---|---|---|---|---|
| E1 | 투자자별 일별 순매수(종목) | KR | KIS `FHPTJ04160001` | 평일 18:40 당일분(기준일 = 마감+150분, `ingest_investor_flows.py:10-13`). LIVE 읽기 +15분 | lake `investor_flows` | 러너 직접 읽기 없음. **간접**: D10 flows → HIDDEN_GEM ③, C3 → 스타터. 전망의 수급 축은 없다(`forecast_inputs.rs` "The flow axis is absent") | `surface_http/refdata.rs` → 데스크 FlowDays·FlowSummary | **결정-한정**(간접) |
| E2 | 장중 투자자 수급 추정·시장 합계 | KR | KIS 시세 키 | 장중 09:40·11:30·13:30 외, 마감 18:10 | `observe/investor_flow/*.json` | 없음 | `surface_http/analysis/overview.rs:779` | **데스크** |
| E3 | 업종 수급 합산 | KR | E1 단면 × KIS 업종 | 평일 19:40·22:10 | `sector_flow.v1` | 없음 | `briefing.rs` | **데스크** |
| E4 | FINRA 장외 공매도 거래량 | US | FINRA | 화~토 07:40 | `us/observe/finra_short_volume` | 없음 | 데스크(소비 화면은 확인 안 함) | **데스크/미확인** |
| E5 | 대차거래(KSD SLB) | KR | data.go.kr | 평일 19:50 | events/features | 없음(rust git grep 0건) | 없음 | **미소비** |
| E6 | 신용·시장자금(KOFIA) | KR | data.go.kr | 평일 08:05 | features | 없음 | 없음 | **미소비** |

### F. 오픈 데이터·관계·분석 산출물

| # | 데이터 | 시장 | 주기 | 저장 | 결정 소비 | 그 밖 | 분류 |
|---|---|---|---|---|---|---|---|
| F1 | CFTC COT | US | 토 08:20 | features | 없음 | 없음 | **미소비** |
| F2 | CBOE 지수·풋콜 | US | 화~토 07:50 | features | 없음 | 없음 | **미소비** |
| F3 | SEC FSDS → `fundamentals.v1` | US | 일 03:30 | canonical `fundamentals` | 없음 | `stock-analysis read.rs`(종목분석) | **데스크** |
| F4 | `relations.v1` (N-PORT, Sampoq, TNIC, KRX 지수 구성, 대회 유니버스) | KR/US | 일 04:00·05:00, 1회성 | canonical `relations` | 대회 유니버스만: `execution/kis_venue.rs:480` → 모의 계좌 거래 가능 목록 | 아틀라스 `supply.rs` | **결정**(모의 계좌만)/데스크 |
| F5 | `fundamental_periods` | KR/US | 분석 유니버스 작업 | 분석 lake | 간접 → C2 | 연구 | **간접** |
| F6 | analysis_universe/evaluations/scores/deep/chart_series/latest/artifacts/filing_documents/filing_digests/knowledge_events/provider_cache | KR/US | US 08:30, KR 체인, scores 30분, company_analysis 하루 3회 | 분석 lake | 없음 | `overview.rs`, `refdata.rs`, `outlook.rs` | **데스크** |
| F7 | core_screen(_rows) | KR/US | KR 체인 6단계, US 화~토 20:55 | 분석 lake | 없음 | `surface_http/discover.rs` | **데스크** |
| F8 | edge_events/edge_stats | KR/US | 평일 19:05, 화~토 08:40 | 분석 lake | 없음 | 차트 edge | **데스크**(연구) |
| F9 | tag_edge_obs/stats | KR/US | 평일 19:00, 화~토 08:50 | 분석 lake | 없음 | discover | **관측**(측정) |
| F10 | setup_events | KR/US | 일 11:00·11:20 | 분석 lake | 없음(B17 표의 측정 원료) | — | **관측** |
| F11 | acc_inputs_rows(lake 사본) | KR/US | D10과 같음 | 분석 lake | 없음(러너는 JSON을 읽는다) | 화면 | **데스크** |
| F12 | 시가 갭 시계열 | KR | 08:40 capture, 19:00 label | observe | 없음(모델 없음) | 브리핑 | **데스크** |
| F13 | 섹터 ETF 편입 | KR/US | 평일 18:30 | state | 없음 | 아틀라스 `sources.rs` | **데스크** |
| F14 | 종목명 사전 | KR/US | 07:40·21:30 | state | 없음 | 데스크 전역 | **데스크** |
| F15 | LLM 계열(Brief 9·Sem 4·outlook_summaries) | — | **사용 안 함**(개발 중 LLM 끔) | — | 없음 | 데스크 | **비활성** |

---

## (a) 수집하지만 판단에 쓰지 않는 데이터 — 매매 가치 순

순위는 판단이다. 측정한 엣지가 아니다. 근거는 STRATEGY §9의 가설과 STR-32 계획, 정민님 급등주 방향(10-12·10-13)이다.

1. **호가 깊이와 체결 성격(KR)**: A5 5호가 합, A6 10단계, A7 CTTR, A8 매수/매도 주도.
   - 가치가 큰 이유: PB-BRK의 "피벗 매도 잔량 소진"과 S11 장중 모멘텀 확인에 바로 쓰이는 값이다.
   - 상태: 5호가 합은 이미 lake에 쌓이는데 읽는 곳이 0이다. 10단계는 데스크 캐시에만 있고 lake에서 버린다. CTTR은 디코드하지 않는다. TradeSide는 디코드한 뒤 M1 집계에서 버린다.
   - STR-32 §4는 `BOOK.IMBALANCE`·`ASK_AT_LEVEL`·`EXEC.STRENGTH`·`EXEC.AGGRESSOR`를 OPTIONAL·기록 먼저로 계획했다(WP4b·4c, `kr_book_levels` 신설 결정). 지금은 미구현이다. 비용이 가장 낮은 것은 IMBALANCE다. quotes.v2 열이 이미 있으므로 읽기와 기록만 붙이면 된다.
2. **장중 투자자 수급 추정(E2)과 종목 프로그램매매(C8 `kr_pgm_stk`)**.
   - 가치: 급등주의 "외국인·기관·프로그램 동반 매수"를 장중에 볼 수 있는 유일한 원천이다.
   - 상태: E2는 데스크만 쓴다. C8은 아무도 읽지 않는다. 일별 매수/매도 체결량 `kr_trdvol`도 미소비다.
3. **장중 업종지수(A13 `FHPUP02100000`)**.
   - 가치: 정민님이 "상한가 종목은 섹터로 몰린다"(10-13 05:3x)고 짚은 축이다.
   - 상태: 데이터는 이미 수집되지만 데스크 전용 파일에만 들어간다. 러너의 `sector_return_today_pct`는 순위 줄과 HOT M1으로 만든 대리값이다. `score_inputs.rs` 문서도 "no KR sector-index poll"이라고 적고 있는데, 정확히는 러너용 수집이 없다는 뜻이다.
4. **투자자별 일별 순매수(E1)를 직접 읽는 경로**. 지금은 스타터 등급과 HIDDEN_GEM ③에만 간접으로 닿는다. 다음 셋에는 없다.
   - 발견·점수표에 수급 지표가 없다.
   - 전망 수급 축이 없다(`forecast_inputs.rs`).
   - 시장 국면 수급 축도 없다(같은 문서: 레거시는 데스크 스냅샷을 읽었다).
5. **공매도·대차**: C9 → C4는 KR `short_cover`만 등급에 닿는다. surge 2종(관측), E5 SLB(미소비), US FINRA(C11 관측, E4 데스크)는 판단 밖이다. 그리고 KR 잔고 CSV가 2026-09-02 이후 없어 `short_cover`는 사실상 전부 미결이다(`plan/DAT.md:177` 10-04 실측).
6. **US 8-K·SEC 폴(D2)**. 수집 중인데 미소비다. 그래서 US의 `catalyst_today`·`no_news_window`는 `US_8K_NOT_WIRED`로 남고, A11·⑤ 악재 청산도 US에는 없다.
7. **추정치·실적 서프라이즈**: C7 `kr_est`(KR 추정 변경 이력), D9 `av_estimates`(US). PEAD·추정 상향 가설(§9)의 재료인데 미소비다. SUE는 `fundamental_periods` 연간 EPS가 부족해서 전부 미결이다(DAT.md:177).
8. **애프터마켓 체결(B7, A3)**. KR 16–20시와 US 장전·장후 분봉은 차트에만 쓰고, 정규장 거래량을 빼는 데만 간접으로 쓰인다. 다음 날 갭 방향 예측에 쓰이는 곳은 없다(F12 갭 모델도 미검증).
9. **시장 맥락(C12)**: 시장 프로그램매매, USD/KRW, 해외지수, VIX·풋콜(F2), 공포탐욕, 시장폭(KR·US). 국면 판단에 쓰일 수 있지만 전부 데스크 전용이다. 러너는 기준지수 D1로 국면을 따로 계산한다.
10. **매크로 일정(D3)**: 이벤트 창 곱수 ×0.5는 결정 h에 따라 기록만 한다. STRATEGY §9 표에는 아직 "창 열림 = ×0.5"로 적혀 있어 명세와 코드가 어긋난다.
11. **US 13F·Form 4 덤프(D8), COT(F1), KOFIA 신용(E6), VI 일 이력(D6)**. 가설이 약하거나 중복이다. 신용잔고는 §9에 "반대매매 압력" 가설이 있다.
12. **B11 매물대**: 생산기는 있지만 1회성이고, CONFLUENCE가 읽지 않는다(NOT_READY). 앵커 VWAP도 같다.
13. **A12 구독 커버리지**: 판단용이 아니라 "왜 S1 행이 없는가"를 설명하는 진단 데이터다. 데스크나 점검 스크립트에도 소비자가 없다.

## (b) 명세가 요구하는데 생산자가 없는 입력

**① 생산자 자체가 없는 것**
- **THEME_CLUSTER_MEMBER·THEME_LEADER_CANDIDATE**: 원천이 없다(`rust/stock-data/src/screen/inputs.rs:1-5`. 레거시는 Naver 뉴스 군집이었고 DAT-24에서 제외됐다. taxonomy DAT-18 미구축). 늘 Unknown이다.
- **장중 업종지수의 러너 입력**: (a)-3. 데이터는 있고 배선이 없다.
- **`vp_evidence` 세션 매물대 + 앵커 VWAP**: `derive.rs:137,458-465`. STR-32 WP4a "E2 매물대 — vp 필드 생산자 없음".
- **`BOOK.IMBALANCE`·`BOOK.ASK_AT_LEVEL`·`EXEC.STRENGTH`·`EXEC.AGGRESSOR`·`kr_book_levels`**: STR-32 §4. 원료(A5–A8)는 수신 중이다.
- **US 종목 지정(A16) 원천**: `DesignationGate::NotApplicable`(`runner.rs:7196`). US 거래정지·상폐 예고 차단이 없다.
- **US RISK_ONLY 공시 원천**: `disclosure.rs:40-43, 395-401`. 원료(D2)는 수집 중이다.
- **전망 국면의 수급 축**과 **전망의 국면·선제손절 streak·호재 공시·섹터 RS 입력**: `plan/STR.md:68` (다) "생산자 부재(현재 0 기여)". 이 중 섹터 RS는 그 뒤 `forecast_inputs.rs` "§3-3 sector strength"로 들어갔다. 이번 조사에서 전 항목의 현재 상태는 다시 확인하지 않았다.
- **HIDDEN_GEM ② "외국인·기관 합산 보유율"**: KR·US 모두 UNSUPPORTED(`ingest_acc_inputs.py` 문서, `plan/STR.md:39`).
- **`PROMOTION.SWING_TO_ACCUMULATE`**: `plan/STR.md:37`, 항상 NOT_READY. ACC 폐지(10-06)로 실효성은 낮다.
- **KOSPI 변동성 목표**: `regime_basis.rs` "KOSPI not measured yet" → KR `vol_mult`는 늘 NOT_READY. 곱수가 기록 전용이라 매매 영향은 없다.
- **장전 고정 스캔과 KR 당일 D1 부재**: KR D1이 S+1 08:15에 들어오므로 그날 저녁 발견은 전날 봉 기준이다(메모리 10-12). 명세 결손은 아니고 일정상 결손이다.

**② 생산자는 있지만 입력이 끊겨 사실상 Unknown인 것**
- SUE: DART 2019~2022 사업보고서 백필이 없다. `dart_annual_backfill`이 매일 00:10에 진행 중이다.
- KR 공매도 잔고 CSV: 09-02 이후 없다.
- US_FOMC 일정: DAT.md:178은 "원천 없음 → NOT_READY"라고 적었다. 지금은 `collect_fomc_schedule` 작업이 07:05에 등록되어 있다. 해소됐는지는 확인하지 않았다.

**③ 점수표 결손이 거래에 미치는 영향(정민님 10-13 "모르는 값이 없게"와 관련)**
- 점수표에서 원인 코드로 빠진 지표가 많아 coverage가 낮은 카드는 등급 B로 매겨지고 그대로 진입한다(`plan.rs:2817`).
- 다음 세 축은 생산자가 없어서 해당 지표 자리가 늘 원인 코드다. 실제 위험 단계는 B 기준으로 정해진다.
  - US: `catalyst_today`·`no_news_window` = `US_8K_NOT_WIRED`
  - US: `intraday_rank`는 US 순위책이 Ready일 때만 값이 있다
  - KR: `vp_evidence`

## (c) KR 대 US 격차

| 축 | KR | US | 근거 |
|---|---|---|---|
| 공시 악재 차단(A11)·⑤ 청산·동결 | 있음(DART 일자 목록 + 300 s 폴) | **없음**(NotApplicable, 통과) | `disclosure.rs:38-43` |
| 종목 지정(A16) | 있음(07:40 + 15분 HOT) | **없음**(통과) | `runner.rs:7196` |
| VI(X-3) | 있음(10 s 폴) | 해당 없음 | `vi.rs` |
| 호가 | 1단계 + 5호가 합(미소비) | 1단계만(depth NULL) | STR-32 §4 c |
| 순위 | VOLUME·FLUCT, 보드별 | US_UP·US_AMOUNT. 두 시장 모두 S11 발견과 점수에 쓰인다 | `deploy.rs:201`, `discovery.rs:1395` |
| 투자자 수급 | 일별 + 장중 추정(데스크) | **원천 없음**. acc_inputs flows도 UNSUPPORTED | `ingest_acc_inputs.py` |
| HIDDEN_GEM 입력 | 재무·커버리지·자사주·내부자·수급·공시 | 재무·내부자·실적일만. 커버리지·자사주·수급·공시 목록 UNSUPPORTED → ②·③ 판정 범위가 좁다(US A 등급 도달 가능성은 커널로 확인 안 함) | 같음 |
| 검색식 태그 | fund·flow·short(잔고 CSV 끊김) | fund만. short는 FINRA 변형이 산출되지만 미채택. flow 없음 | `runner_inputs.rs:130-175` |
| 공식 거래대금 | KRX 보드, 매일 체인 | D1 봉의 KIS `tamt`가 우선. 보조 원장 `daily_values`는 정기 예약 없음 | B10 |
| 국면 곱수 | KOSPI(vol 목표 없음) | SPY/QQQ 섹터별(vol 목표 12.4/16.2) | `regime_basis.rs`. 두 시장 모두 곱수는 기록만 |
| 장중 섹터 | 업종지수 수집(데스크), 러너는 대리값 | 섹터 지수 없음. 섹터 SPDR D1은 가중 0 | A13, B3 |
| 과거 분봉 시드 | 대금 상위 4,000/일 | 500/일 | B5·B6 |
| 기업행위 | DART·예탁원 | KIS 권리(135종목 한정)·Massive·Tiingo + 팩트체크 판정 | D5·D7·B13 |
| 8-K·SEC | — | 수집만(D2), 미소비 | `disclosure.rs:395-401` |
| 대회 유니버스 | 있음(모의 계좌) | — | `kis_venue.rs:480` |

KR 쪽 남은 결손: SUE 미결, 공매도 잔고 끊김, THEME 원천 없음, 호가 깊이 미소비. US 쪽은 구조 결손이다. 위험 차단 관문(공시·지정)이 통과로 처리되고, 수급 원천이 없고, 점수표의 촉매·뉴스 축이 늘 비어 있다.

## 남은 불확실성

- 표의 "미소비"는 §0의 검색 범위 기준이다. 설치본(C:\stock)의 별도 스크립트나 Python 데스크 서버의 동적 읽기는 일부만 확인했다.
- E4(FINRA 거래량)와 F12의 데스크 소비 화면은 열어 보지 않았다.
- `execution/share_actions.rs`의 `kis_ksd` 사용 의미(모의 계좌 주식 사건 대조로 추정)는 확인하지 않았다.
- US 월 유니버스 건수, `kr_status_hot`의 실제 성공률, 각 작업의 최근 실행 결과(LastResult)는 이번 범위가 아니다.
- `discovery.rs:135, 487`의 "KR universe only" 문서와 실제 코드(두 시장 순위책 루프, `discovery.rs:1395`)가 어긋난다. 코드 기준으로 US 모멘텀 발견이 돈다고 판단했다. 실가동 증거로는 확인하지 않았다.
