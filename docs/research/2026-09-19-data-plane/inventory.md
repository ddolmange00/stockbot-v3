# DAT-17 입력 — STOCKBOT V3 데이터 원천 인벤토리 (사실만 · 온도/역할 미배정)

작성 2026-09-19 · read-only 조사 · 코드 수정 0 · 네트워크 호출 0 · env 값 출력 0(키 이름만).
브랜치 `s2a-stockbot`, HEAD `e267414e`(대화 시작 시점 git status 기준, 재확인 안 함 = `unverified`).

## 0. 용어 — 상태 열의 층 표기 (PRINCIPLES §1-6 / _SHARED_DOCTRINE §1)

이 표의 "상태"는 **정적 조립층까지** 확인한 결과다. 실제 산출 파일·로그 probe는 하지 않았다.

| 라벨 | 뜻(확인한 층) |
|---|---|
| `LIVE(조립)` | 러너·스캔·루프·표면 export·워커 중 **상시 가동 프로세스의 코드 경로에서 호출/조립**이 확인됨(층 ④의 *코드상* 조립까지. 실제 산출물 존재는 미확인) |
| `PARTIAL(조건부)` | 조립은 되지만 키·env 플래그·캐시 유무로 omit 분기가 코드에 있음 |
| `ON-DEMAND(큐)` | 상시 폴이 아니라 워커가 큐(`--next-pending`)·요청 마커로 심볼별 1회 호출 |
| `SCRIPT-ONLY` | `stockbot/` 코어 소비자 0, `scripts/` CLI·배치에서만 import |
| `PoC-only` | `research/` 아래에만 존재, `stockbot/`·`scripts/` import 0 |
| `MISSING` | `data_requirements.py` 가 `producer=None` 으로 선언 |

## 1. 인벤토리 표

| 시장 | 원천(provider) | 모듈 경로(file:line 생산 함수) | 생산 데이터(축 id 또는 필드) | 갱신 주기·트리거 | PIT 시각 처리 | 소비처(모듈) | 현재 상태(근거) | 키 필요 여부 |
|---|---|---|---|---|---|---|---|---|
| KR | KRX Open API(키 방식) | `stockbot/markets/kr/sources/krx_openapi_client.py:170 fetch_index_daily` · `:180 fetch_stock_daily` | 전시장 일봉·지수 일봉 원시행 | 스캔 슬롯 호출 시 | 세션 단위(일자), 시각 필드 없음 | `krx_ohlcv.py`, `market_context/krx_index_history.py` | LIVE(조립) — `app/scan/live_providers.py:209` 에서 키 읽어 설치 | `KRX_OPENAPI_KEY` |
| KR | KRX 일봉 배급기 | `stockbot/markets/kr/sources/krx_ohlcv.py:445 fetch_ohlcv_by_ticker` · `:459 _with_source` · `:548 fetch_ohlcv_history` · `:591 fetch_symbols_concurrent` | 종목 일봉 OHLCV(축 `scan.universe_daily_bars` 원천) | 스캔 슬롯(아래 §4 시간표) | 완료 세션 일봉만(`FRESH_COMPLETED_SESSION`) | core 17곳(`live_providers`, `observe_loop`, 측정 다수) | LIVE(조립) — `live_providers.py:64 configure_daily_source` | `KRX_OPENAPI_KEY`(부재 시 로컬 아카이브 2차, `live_providers.py:209-212`) |
| KR | 로컬 봉 아카이브(2차) | `stockbot/markets/kr/sources/archive_daily_source.py:104 ArchiveDailySource` | 과거 일봉 리플레이 소스 | 스캔·측정 호출 시 | `fetched_at` 4회 | `krx_ohlcv.py`, `krx_factor_provider.py`, `learning/run_experiment.py` | LIVE(조립) — 1차 실패 시 폴백 | 없음(로컬) |
| KR | 전시장 per-date OHLCV 캐시 | `stockbot/markets/kr/sources/krx_ohlcv_cache.py:467 MarketOhlcvCache` | 섹터 RS·breadth·RS rating 의 단면 입력 | 스캔 슬롯(캐시 적중 시 콜 0) | `as_of` 10회 · `PRICE_BASIS_UNKNOWN` 명시 | `live_providers`, `krx_breadth_provider`, `krx_universe`, `krx_rs_provider` | LIVE(조립) | 없음(파생 캐시) |
| KR | KIS 유니버스 | `stockbot/markets/kr/sources/krx_universe.py:154 fetch_kis_universe_rows` · `:259 fetch_universe` · `:278 build_universe_fetch` | `scan.market_cap`(`market_cap_krw`) · `scan.turnover`(ACC_TRDVAL, 후보 각인 없음) | 일 1회(`FRESH_DAILY_ONCE`) 스캔 | `as_of` 2회 | `markets/kr/gates/universe_filter.py` | LIVE(조립) | `KIS_*` / `KIS_QUOTE_*` |
| KR | 유동성 바닥 원장 | `stockbot/markets/kr/sources/krx_universe.py:486 collect_liquidity_samples` · `:521 compute_liquidity_floor` · `:670 read_liquidity_floor_ledger` · `:802 refresh_kr_liquidity_floor` | `scan.liquidity_floor`(`data/state/kr_liquidity_floor.json`) | 월 경계 재교정(`FRESH_MONTHLY`) — `scripts/measure_kr_liquidity_floor.py` | 스캔 전역 1값(후보별 각인 없음, `data_requirements.py:208`) | `universe_filter` | LIVE(조립) + 재교정은 SCRIPT-ONLY | 없음 |
| KR | KIS 분봉 | `stockbot/markets/kr/sources/kis_quote_feed.py:95 fetch_intraday_minute_series` · `:136 fetch_intraday_minute_bars` · `:44 build_quote_client` | ORB/VWAP/프리장저·intraday swing 원천(`scan.intraday_orb`·`scan.intraday_vwap`·`scan.premarket_low`) | 스캔 슬롯 + 관리 틱(TTL 90s, `markets/kr/feed/kis_indicator_feed.py:232`) | 완료 분봉만(`FRESH_COMPLETED_MINUTE`) · `fetched_at` = 확정 판정 기준(`kis_indicator_feed.py:253`) | `live_providers`, `kis_indicator_feed`, `kis_intraday_provider`, scripts 14곳 | LIVE(조립) | `KIS_QUOTE_*`(계좌 없는 시세 키) |
| KR | KIS 분봉 provider | `stockbot/markets/kr/sources/kis_intraday_provider.py:48 KisIntradayBarsProvider` | 스캔용 분봉 묶음 | 스캔 슬롯 | `fetched_at` 4 · `trading_date` 1 | `live_providers` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 호가 | `stockbot/markets/kr/sources/kis_order_book_provider.py:78 KisOrderBookProvider.get_order_book` | `entry.spread_bps`(각인 자리 없음) · `scan.order_book_imbalance` 입력 | 틱 스냅샷(`FRESH_TICK_SNAPSHOT`) | 틱 시점 값, 후보·원장 각인 없음(`data_requirements.py:672`) | `entry/activation/conditions.py:SpreadOk` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 종목 상태 | `stockbot/markets/kr/sources/kis_stock_status_provider.py:48 KisStockStatusProvider` | 거래정지·관리종목 hard 필터 입력 | 스캔 슬롯 | 타임스탬프 필드 없음 | `live_providers` → 스캔 필터 | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 순위(거래량·등락) | `stockbot/markets/kr/sources/kis_ranking.py:186 fetch_volume_rank` · `:197 fetch_fluctuation_rank` | 랭크 스냅샷 | 스캔 슬롯 | 타임스탬프 필드 없음 | `app/scan/scan_orchestration.py` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 투자자 수급(일별) | `stockbot/markets/kr/sources/kis_supply_short_providers.py:258 fetch_kis_investor_flow` · `:479 KisSupplyFlowProvider` | `scan.supply_flow`(`SUPPLY_*` 태그) | 일 1회(`FRESH_DAILY_ONCE`) 스캔 | `trading_date` 30회(일자 기준) | `strategies/signals/flow_signals/supply_flow.py` → `screeners` | LIVE(조립) — `live_providers.py:104 build_supply_flow_provider`, client None 이면 정직 omit | `KIS_QUOTE_*` |
| KR | KIS 공매도 거래량 | `stockbot/markets/kr/sources/kis_supply_short_providers.py:280 fetch_kis_short_sale` · `:549 KisShortSaleVolumeProvider` | 공매도 **거래량**(잔고 아님) | 일 1회 스캔 | `trading_date` | `screeners` 경로 | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KRX 공매도 **잔고**(인박스 CSV) | `stockbot/markets/kr/sources/krx_short_balance_inbox.py:571 KrxShortBalanceProvider` · `:714 build_short_balance_provider` | `scan.short_interest`(`SHORT_*`), source=`inbox` | 사람이 CSV 투입 시(이벤트) | `observed_at` 1 · `trading_date` 14 | `app/scan/scan_orchestration.py`, `learning/measurement/live_session_audit.py` | PARTIAL(조건부) — 네트워크 경로 없음, 인박스 파일 의존(`live_providers.py:10-14` 주석) | 없음(수동 투입) |
| KR | KIS 신용잔고 | `stockbot/markets/kr/sources/kis_credit_provider.py:97 KisCreditBalanceProvider` | `scan.credit_balance`(`CREDIT_BALANCE_DROP` 1종) | 일 1회 스캔 | `trading_date` 12 | `strategies/signals/enrich/flow.py` → `candidate_ranker` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 외국계 회원사 | `stockbot/markets/kr/sources/kis_frgnmem_provider.py:82 KisForeignMemberProvider` | `scan.foreign_member_trend`(`FOREIGN_MEMBER_*`) | 일 1회 스캔 | 타임스탬프 필드 없음 | `flow_signals/foreign_member_trend.py` → `candidate_ranker` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 브로커 플로우 | `stockbot/markets/kr/sources/kis_broker_provider.py:137 KisBrokerFlowProvider` | `scan.broker_flow`(`FOREIGN_BROKER_NET_BUY`) | 일 1회 스캔 | 타임스탬프 필드 없음 | `flow_signals/broker_flow.py` → `candidate_ranker` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 재무지표 | `stockbot/markets/kr/sources/kis_fundamentals.py:222 KisFundamentalsProvider` · `:250 fetch_fundamentals` | `scan.earnings_surprise`(`SUE_*`) | 일 1회 스캔 | `as_of` 1 | `strategies/signals/enrich/fundamentals.py` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | DART Piotroski | `stockbot/markets/kr/sources/dart_piotroski_provider.py:18 DartPiotroskiProvider` | `scan.fundamentals`(`FUND_*`, 커버리지 밖은 honest omit) | 일 1회 스캔 | 보고서 기준일(문서 `period_end`) | `enrich/fundamentals.py` → `screeners` | PARTIAL(조건부) — `live_providers.py:986` 키 없으면 omit | `DART_API_KEY` |
| KR | DART 공시검색 | `stockbot/markets/kr/sources/dart_client.py:256 fetch_disclosure_list` · `:271 load_disclosure_list_cached` · `:342 DartDisclosureProvider` | `scan.disclosure_flags`(`DISCLOSURE_*`) | 이벤트(`FRESH_EVENT`) — 스캔 + `NEWS_CHECK_INTERVAL_SEC` 300s 보유 폴(`observe_loop.py:4748`) | **rcept_dt = 8자리 YYYYMMDD(시각 없음)** `dart_client.py:56-57`·`markets/kr/signals/dart_disclosure.py:114` → PLAN `DAT-11` 룩어헤드 결함(당일 공시를 00:00 으로 취급) | `live_providers`, `observe_loop`, `order_loop`, `watchlist_disclosure_feed` | PARTIAL(조건부) — `live_providers.py:1126-1128` 키 없으면 태그 omit | `DART_API_KEY` |
| KR | DART 지배구조 이벤트 | `stockbot/markets/kr/sources/dart_governance_events.py:447 load_governance_events` · `:736 GovernanceScanTagLoader` | `scan.governance_events`(`GOVERNANCE_*`) | 이벤트, 스캔 콜 예산 상한(`DEFAULT_SCAN_CALL_BUDGET`) | `filed_date` = `rcept_dt`/접수번호 앞 8자리(`:149`) — **일자 해상도** | `live_providers`, `enrich/fundamentals.py` | PARTIAL(조건부) | `DART_API_KEY` |
| KR | Naver 뉴스 | `stockbot/markets/kr/sources/naver_news.py:82 fetch_naver_news` · `:164 NaverNewsProvider` | `scan.news_velocity`·`scan.catalyst_age`(`catalyst_age_sec`)·`score.catalyst_freshness` | 이벤트 + 데스크 5분 cadence(`kr_market_news`) | `pubDate` 7회(기사 발행 시각 보유 = 이 원천은 시각 해상도 있음) | `live_providers`, `refresh_desk_market_data`, `produce_kr_company_analysis` | PARTIAL(조건부) — `live_providers.py:391` `NAVER_CLIENT_ID` 없으면 omit | `NAVER_CLIENT_ID`/`NAVER_CLIENT_SECRET` |
| KR | KRX 섹터 마스터 | `stockbot/markets/kr/sources/krx_sector.py:119 build_sector_members` + `kis_sector_master.py:842 build_taxonomy` · `:920 load_or_build_taxonomy` | 섹터 분류·`scan.sector_rs` 입력 | 스캔 슬롯 + `premarket_catchup` 08:30 마스터 신선화(`app/README.md:26`) | `fetched_at` 50회 | `live_providers`, `runner.py`, `sector_flow`, 분석 다수 | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KRX RS 레이팅 | `stockbot/markets/kr/sources/krx_rs_provider.py:88 KrxRsRatingProvider` | `scan.rs_rating`·`score.leadership`(`RS_LEADER`/`RS_LAGGARD`) | 스캔 슬롯(완료 세션) | `as_of` 4 | `shared/quant/candidate_grade.py`, `playbook_score` | LIVE(조립) | 없음(캐시 파생) |
| KR | KRX 팩터 모멘텀 | `stockbot/markets/kr/sources/krx_factor_provider.py:143 KrxFactorMomentumProvider` | `scan.residual_momentum`(`RESIDUAL_MOMENTUM_*`·`COUNTER_TREND_*`) | 스캔 슬롯 | `as_of` 5 | `market_data/factor_momentum.py` → `candidate_grade` | LIVE(조립) | 없음 |
| KR | KRX 시장폭 | `stockbot/markets/kr/sources/krx_breadth_provider.py:107 KrxMarketBreadthProvider` · `:377 build_breadth_from_cache` | breadth internals(상승/하락·MA 상회율) | 스캔 슬롯 + `kr_market_context` 60s cadence | `as_of` 2 | `market_context_builder`, `live_providers` | LIVE(조립) | 없음(캐시) |
| KR | KRX 보드 컨텍스트 | `stockbot/markets/kr/sources/krx_board_context.py:70 KrxBoardContextProvider` | 보드(KOSPI/KOSDAQ) 지수·수급 컨텍스트 | 스캔 슬롯 | 타임스탬프 필드 없음 | `live_providers` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 시장 투자자 플로우 | `stockbot/markets/kr/sources/kis_market_investor_flow.py:130 fetch_kis_market_investor_flow` | 시장 단위 투자자 순매수 | 보드 컨텍스트 호출 시 | 타임스탬프 필드 없음 | `krx_board_context.py` | LIVE(조립, 간접) | `KIS_QUOTE_*` |
| KR | KIS 실시간 지수 | `stockbot/markets/kr/sources/kis_index_realtime.py:352 fetch_realtime_index` · `:375 fetch_sector_quotes` · `:430 fetch_kosdaq_index` · `:717 KisIndexRealtimeProvider` | 지수·섹터 현재가(표면 `index_live`) | 표면 export 데몬 10s + TTL 60s(`surface_export.py:3948 _KR_INDEX_TTL_SEC`, 장마감 후 1800s `:3847`) | `fetched_at` 11 · `trading_date` 6 | `surface/surface_export.py`, `portfolio/core_rebalance.py` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | KIS 지수 일봉 레코드 | `stockbot/markets/kr/market_context/kis_index_records.py:55 parse_index_daily_bars` | 지수 일봉 파싱 | 레짐 캐시 갱신 시 | 일자 | `kospi_regime_feed`, `krx_index_history`, `kis_krx_fallback` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | 지수 히스토리 캐시 | `stockbot/markets/kr/market_context/krx_index_history.py:114 refresh_cache` · `:426 build_regime_bar_source` · `:449 build_kis_krx_regime_bar_source` | 레짐용 지수 일봉 캐시 + provenance | 스캔·관측 부트 + `scripts/warmup_regime_index.py` | `load_provenance:205`(소스 출처 보존), 시각 필드 없음 | `live_providers`, `market_context_builder`, `observe_loop` | PARTIAL(조건부) — `live_providers.py:1248-1250` `KRX_OPENAPI_KEY` 없으면 KIS/inert 폴백 | `KRX_OPENAPI_KEY`(폴백 시 `KIS_QUOTE_*`) |
| KR | KOSPI 레짐 | `stockbot/markets/kr/market_context/kospi_regime.py:87 compute_kospi_regime` · `:137 classify_kospi_state` · `kospi_regime_feed.py:70 KospiRegimeFeed` | `scan.market_regime`(`KOSPI_REGIME_*`)·`manage.regime_state` | 완료 세션 | `trading_date` 17(feed) | `observe_loop`, `order_loop`, `live_providers`, `position/exit_forecast.py` | LIVE(조립) | 간접(`KIS`/`KRX_OPENAPI_KEY`) |
| KR | 시장 컨텍스트 빌더 | `stockbot/markets/kr/market_context/market_context_builder.py:135 build_market_context` · `:468 record_market_internals_history` · `:542 refresh_market_context_cache_fallback` | 시장 컨텍스트 스냅샷(보드별 레짐·internals) | `kr_market_context` cadence 60s(`refresh_desk_market_data.py:138`) + 러너 폴백 폴 `MARKET_CONTEXT_FALLBACK_SEC` 기본 300s(`runner.py:723-739`) | `trading_date` 3 | `runner.py`, `observe_loop`, `order_loop`, `scan_orchestrator` | LIVE(조립) | 간접 |
| KR | 섹터 플로우 | `stockbot/markets/kr/market_context/sector_flow.py:189 aggregate_sector_flow` | 섹터별 수급 집계(EOD) | `scripts/run_eod_sector_flow.py`(EOD 배치) + 워커 `_SECTOR_FLOW_CHECK_SEC=300`(`stock_analysis_worker.py:390`) | `asof` 파싱(`:132`) | `surface/surface_export.py` | LIVE(조립) | 간접(KIS) |
| KR | KIS 일봉 폴백 | `stockbot/markets/kr/sources/kis_krx_fallback.py:86 KisDailyBarBackend` | KRX 실패 시 일봉 | 스캔 슬롯 | `as_of` 7 | `live_providers`, `reject_tracker/verdict_runner.py` | LIVE(조립) | `KIS_QUOTE_*` |
| KR | 한국 실적 캘린더 | `stockbot/markets/kr/sources/kr_earnings_calendar.py:119 refresh_kr_earnings_calendar` · `:191 load_kr_earnings_soon` | 실적 예정일(이벤트 창) | `kr_earnings` cadence 300s(`refresh_desk_market_data.py:132`) + `premarket_catchup` 08:30 강제 | `trading_date` 3 | `holding_events`, `observe_loop`, `order_loop`, `market_data/event_windows.py`, `runner.py` | LIVE(조립) | `DART_API_KEY`(`surface_export.py:3703` blank 사유) |
| KR | 한국 매크로 캘린더 | `stockbot/markets/kr/sources/kr_macro_calendar.py:616 collect_kr_macro_calendar` · `:738 refresh_kr_macro_calendar` · `:966 load_kr_macro_event_soon` | 국내 매크로 일정 | `kr_macro_calendar` cadence 24h(`refresh_desk_market_data.py:137`) | `trading_date` 2(사전 공표 일정) | `refresh_desk_market_data`, `surface_export` | PARTIAL(조건부) — `KR_MACRO_CALENDAR_ENABLED` 플래그 | 없음(공개 HTML/XLSX) |
| KR | ECOS(한국은행) | `stockbot/markets/kr/sources/ecos_macro.py:366 build_ecos_fetch` · `:570 build_derived` · `:650 EcosMacroProvider` | 국내 매크로 지표(표면 `macro_kr`) | 표면 export TTL 6h(`surface_export.py:4847 _MACRO_KR_TTL_SEC=21600`) | `as_of` 6 · `trading_date` 2 | `surface/surface_export.py:4946` | PARTIAL(조건부) — 키 없으면 `NOT_CONFIGURED`(`surface_export.py:316`) | `BOK_API_KEY` |
| KR | 관세청 무역통계 | `stockbot/markets/kr/sources/customs_trade.py:447 build_customs_fetch` · `:815 build_dataset_observation` · `:939 CustomsTradeProvider` | 수출입 슬롯 관측(표면 컨텍스트) | 표면 export TTL 12h(`surface_export.py:4986 _CUSTOMS_TRADE_TTL_SEC=43200`) | `as_of` 6 · `trading_date` 2 | `surface/surface_export.py:5131` | PARTIAL(조건부) — 키 없으면 blank | `CUSTOMS_API_KEY` |
| KR | 야간시장(야후/바이낸스/하이퍼리퀴드/KIS 야간선물) | `stockbot/markets/kr/sources/night_market.py:225 fetch_yahoo_quotes` · `:1267 fetch_binance_marks` · `:1285 fetch_hyperliquid_marks` · `:1304 fetch_kis_night_futures` · `:1331 NightMarketProvider` | 야간 선물·토큰화 주식·고래 마크 | 표면 export TTL: 야간 90s(`:4355`), 토큰화 300s(`:4358`), whale 900s(`:4361`) | `as_of` 32 · `fetched_at` 24 · `observed_at` 51 (이 저장소에서 PIT 스탬프가 가장 촘촘한 모듈) | `surface_export`, `observe_loop`, `us_shadow_runner`, `benchmark_race`, `vix_term_structure` | LIVE(조립) | KIS(야간선물) · 나머지 무키 |
| KR | FnSpace 컨센서스 | `stockbot/markets/kr/sources/fnspace_consensus.py:85 fetch_fnspace_consensus` | 컨센서스 추정치 | `analyze_stock` 큐(심볼별 1회) | 타임스탬프 필드 없음 | `markets/kr/analysis/produce_kr_company_analysis.py` | ON-DEMAND(큐) | 미확인(키 이름 코드에서 특정 못 함) |
| KR | KIS 리서치 축 | `stockbot/markets/kr/sources/kis_research_axes.py:343 fetch_consensus_opinions` · `:402 fetch_investor_flow_rows` · `:444 fetch_short_sale_rows` · `:512 fetch_credit_balances` · `:536 fetch_loan_balances` | 기업분석용 컨센서스·수급·신용 | `analyze_stock` 큐 | `trading_date` 4 | `produce_kr_company_analysis.py` | ON-DEMAND(큐) | `KIS_QUOTE_*` |
| KR | DART 기업 재무(캐시) | `stockbot/markets/kr/sources/dart_company_fundamentals.py:240 load_company_profile_cached` · `:273 load_full_financial_report_cached` | 기업 프로필·재무제표 | `analyze_stock` 큐 | 타임스탬프 필드 없음(`period_end`은 하위 모듈) | `dart_analysis_loaders`, `dart_deep_financials`, `dart_piotroski_provider` | ON-DEMAND(큐) | `DART_API_KEY` |
| KR | DART 심층 재무 | `stockbot/markets/kr/sources/dart_deep_financials.py:291 DartDeepFinancialCollector` | 심층 재무 시계열(core screen deep) | `scripts/run_core_screen_deep.py` | `as_of` 15 · `period_end` 2 | `strategies/ranking/core_screen.py` | SCRIPT-ONLY(+core screen 배치) | `DART_API_KEY` |
| KR | DART 사업보고서 | `stockbot/markets/kr/sources/dart_business_report.py:183 load_latest_business_report_receipt_cached` · `:226 load_business_document_cached` | 사업보고서 원문 | `analyze_stock` 큐 | 타임스탬프 필드 없음 | `produce_kr_company_analysis.py` | ON-DEMAND(큐) | `DART_API_KEY` |
| KR | DART 문서 계량 | `stockbot/markets/kr/sources/dart_document_metrics.py:460 load_document_html_cached` · `:492 load_supply_contract_cached` · `:507 load_preliminary_earnings_cached` | 공급계약·잠정실적 수치 | `analyze_stock` 큐 · 관심종목 공시 폴 300s(`watchlist_disclosure_feed.py:41`) | `period_end` 10 | `watchlist_disclosure_feed`, `dart_analysis_loaders` | ON-DEMAND(큐)/LIVE(폴) | `DART_API_KEY` |
| KR | DART 구조화 위험 | `stockbot/markets/kr/sources/dart_structured_risk.py:297 load_dart_structured_risk` | 위험 문구 구조화 | `analyze_stock` 큐 | `as_of` 16 · `rcept_dt > as_of` 컷(`:125` = 명시적 룩어헤드 차단) | `dart_analysis_loaders`, `produce_kr_company_analysis` | ON-DEMAND(큐) | `DART_API_KEY` |
| KR | 네이버 리포트 수집 | `stockbot/markets/kr/sources/naver_report_discovery.py:175 download_report_pdf` | 증권사 리포트 PDF(→ `data/inbox`) | `analysis/discover_broker_reports.py` 호출 시 | 타임스탬프 필드 없음 | `analysis/discover_broker_reports.py` | PARTIAL(조건부) — core 소비자 1 | 없음(공개) |
| KR | KRX 수급/공매도(구 경로) | `stockbot/markets/kr/sources/krx_supply_short_providers.py:49 DailySeriesProvider` | 일별 시계열 제네릭 기반 | — | `trading_date` 10 | `kis_supply_short_providers.py`만 | 기반 클래스(자체 원천 아님) — KRX MDC 로그인 경로는 제거됨(`live_providers.py:6-9`) | 없음 |
| US | yfinance 일봉 벌크 | `stockbot/markets/us/sources/yf_bar_provider.py:110 fetch_yf_daily_bars_bulk` | `scan.us_daily_bars`(`capture_price`) | US 주 스캔 슬롯 21:00~21:45 KST(자식 프로세스, `runner.py:193`) | 시각 필드 없음 — PIT 는 스캔 `pit_cutoff` 헤더가 담당 | `app/us_scan_runner.py`, `strategies/us_scan.py`, `us_ohlcv_backfill` | LIVE(조립) | 없음 |
| US | NASDAQ 스크리너 유니버스 | `stockbot/markets/us/sources/nasdaq_universe.py:206 load_nasdaq_universe` · `:256 refresh_us_universe_master` | `scan.us_universe`(후보 각인 없음) | 일 1회(`FRESH_DAILY_ONCE`) + 워커 마스터 갱신(`stock_analysis_worker.py:5258`) | `fetched_at` 1 | `us_scan_runner`, `us_scan`, `data_requirements` | LIVE(조립) | 없음 |
| US | KIS 미국 심볼 마스터 | `stockbot/markets/us/sources/kis_us_symbol_master.py:130 load_kis_us_symbol_names` | 종목명 매핑 | 유니버스 갱신 시 | 없음 | `nasdaq_universe.py` | LIVE(조립, 간접) | `KIS_QUOTE_*` |
| US | US 일봉 원장 | `stockbot/markets/us/sources/us_ohlcv_history_store.py:160 UsMarketOhlcvStore` | 장기 일봉 원장(백테스트·등급) | 스캔·측정 호출 시 | `fetched_at` 15 + `price_basis` 경계(`market_data/bar_integrity.py:205`) | `us_scan`, `us_shadow_runner`, `candidate_grade_forward`, `us_stock_direction_grade` | LIVE(조립) | 없음 |
| US | US 일봉 백필 | `stockbot/markets/us/sources/us_ohlcv_backfill.py:452 read_month_panel` · `:574 load_progress` | 월 패널 백필 | `scripts/backfill_us_ohlcv_history.py` 수동 | `fetched_at` 19 | (core 0) | SCRIPT-ONLY | 없음 |
| US | US 섹터 | `stockbot/markets/us/sources/us_sector_provider.py:190 load_us_sectors` · `:222 build_us_sector_members` | 섹터 분류·섹터 RS 입력 | US 스캔 슬롯 | 타임스탬프 필드 없음 | `us_scan`, `us_scan_runner`, `us_stock_direction_grade` | LIVE(조립) | 없음 |
| US | US 팩터 모멘텀 | `stockbot/markets/us/sources/us_factor_provider.py:185 resolve_us_residual_params` · `:227 UsFactorMomentumProvider` | `scan.residual_momentum`(US 측) | US 스캔 슬롯 | `as_of` 3 | `us_scan`, `candidate_schema`, `signal_unit_registry` | LIVE(조립) | 없음 |
| US | US 시장폭 | `stockbot/markets/us/sources/us_breadth_provider.py:118 UsBreadthProvider` | US breadth internals | US 스캔 슬롯 | `as_of` 3 | `us_scan`, `us_scan_runner`, `krx_breadth_provider`(공유 계약) | LIVE(조립) | 없음 |
| US | SEC EDGAR FTS 8-K 인덱스 | `stockbot/markets/us/sources/us_edgar_fts.py:446 collect_8k_index_for_date` · `:579 refresh_us_8k_event_index` · `:709 read_8k_events` | 8-K 이벤트 존재축(방향성 없음) | 워커 벌크 데몬: 일 1회(KST `refresh_date` 스탬프, 재시도 체크 3600s `stock_analysis_worker.py:391`) | `filed_at` 21 · `acceptance` 7 · `pit_` 11 — **접수 시각 보유**(KR DART 와 대조) | `us_scan`, `us_scan_runner`, `stock_analysis_worker` | LIVE(조립) | 없음(SEC 공개·UA 필요) |
| US | SEC companyfacts 저장소 | `stockbot/markets/us/sources/sec_facts_store.py:280 build_us_sec_facts` · `:447 load_us_sec_facts` · `:504 collect_us_sec_facts` | 재무 팩트(core screen 입력) | 워커 벌크 일 1회(`_run_us_sec_facts_bulk_once:4395`) | `fetched_at` 15 · `period_end` 14 | `strategies/us_core_screen.py`, `scripts/run_us_core_screen.py` | LIVE(조립) | 없음 |
| US | SEC EDGAR 클라이언트 | `stockbot/markets/us/sources/sec_edgar_client.py:263 fetch_sec_document` · `:914 SecEdgarClient` | EDGAR 원문·제출 목록 | 상위 모듈 호출 시 | `period_end` 6 | SEC 계열 8개 모듈 + `produce_us_company_analysis` | LIVE(조립) | 없음(UA) |
| US | SEC submissions | `stockbot/markets/us/sources/sec_submissions.py:104 SecSubmissionsClient` | 제출 이력(접수시각 포함) | 분석 큐·8-K 인덱스 | `acceptance` 2 · `pit_` 5 | `sec_company_filing`, `sec_form4`, `sec_research`, `sec_schedule13` | LIVE(조립) | 없음 |
| US | SEC 8-K 항목 분류 | `stockbot/markets/us/sources/sec_8k_items.py:14 Sec8KItemSpec` · `:83 normalize_8k_item` | 8-K item 코드 해석 | 상위 호출 시 | 없음(사전) | `sec_company_filing`, `sec_submissions`, `us_edgar_fts` | LIVE(조립, 파생) | 없음 |
| US | SEC 기업 공시 | `stockbot/markets/us/sources/sec_company_filing.py:206 build_sec_disclosures` · `:338 build_sec_business_facts` · `:371 SecCompanyFilingClient` | 공시 요약·사업 사실 | `analyze_stock` 큐 | `filed_at` 2 · `pit_` 6 | `produce_us_company_analysis` | ON-DEMAND(큐) | 없음 |
| US | SEC Form 4(내부자) | `stockbot/markets/us/sources/sec_form4.py:209 SecForm4Client` | 내부자 매매 | `analyze_stock` 큐 | `acceptance` 3 · `pit_` 7 | `produce_us_company_analysis` | ON-DEMAND(큐) | 없음 |
| US | SEC 13F | `stockbot/markets/us/sources/sec_13f.py:52 build_institutional_ownership` · `:501 build_sec13f_index` · `:688 Sec13FCacheClient` | 기관 보유 | `scripts/ingest_sec_13f.py` + 분석 큐 | `filing_date` 7 · `pit_` 10 | `produce_us_company_analysis` | ON-DEMAND(큐)/SCRIPT | 없음 |
| US | SEC N-PORT | `stockbot/markets/us/sources/sec_nport.py:73 build_sec_nport_index` · `:210 SecNportCacheClient` | 펀드 보유 | `scripts/ingest_sec_nport.py` + 분석 큐 | `filing_date` 9 · `pit_` 2 | `produce_us_company_analysis` | ON-DEMAND(큐)/SCRIPT | 없음 |
| US | SEC FTD | `stockbot/markets/us/sources/sec_ftd.py:50 build_sec_ftd_index` · `:162 SecFtdCacheClient` | 결제 실패(FTD) | `scripts/ingest_sec_ftd.py` + 분석 큐 | `as_of` 1 · `pit_` 2 | `produce_us_company_analysis` | ON-DEMAND(큐)/SCRIPT | 없음 |
| US | SEC Schedule 13D/G | `stockbot/markets/us/sources/sec_schedule13.py:178 SecSchedule13Client` | 대량보유 변동 | `analyze_stock` 큐 | `acceptance` 1 · `pit_` 5 | `produce_us_company_analysis` | ON-DEMAND(큐) | 없음 |
| US | SEC 리서치 파생 | `stockbot/markets/us/sources/sec_research.py:96 build_capital_quality_component` · `:173 build_equity_supply_component` · `:353 build_segment_component` | 자본질·주식공급·세그먼트 축 | `analyze_stock` 큐 | `as_of` 3 · `observed_at` 2 · `period_end` 10 · `pit_` 10 | `produce_us_company_analysis` | ON-DEMAND(큐) | 없음 |
| US | FINRA 공매도 | `stockbot/markets/us/sources/finra_short.py:170 FinraShortClient` | 일별 공매도 거래량 | `analyze_stock` 큐 | `trading_date` 3 | `produce_us_company_analysis` | ON-DEMAND(큐) | 없음 |
| US | Finnhub | `stockbot/markets/us/sources/finnhub_client.py:366 FinnhubClient` | 실적 캘린더·기업 지표·US 브리핑 | `us_market_brief` cadence 300s(`refresh_desk_market_data.py:128`) + 분석 큐 | `period_end` 2 | `us_market_brief`, `refresh_desk_market_data`, `produce_us_company_analysis` | PARTIAL(조건부) — 키 없으면 섹션 unavailable(`produce_us_company_analysis.py:1190`) | `FINNHUB_API_KEY` |
| US | FRED | `stockbot/markets/us/sources/fred_client.py:28 fetch_us_econ_calendar` | 미 경제 캘린더 | `us_market_brief` 300s 경로 | 타임스탬프 필드 없음 | `analysis/us_market_brief.py` | PARTIAL(조건부) | `FRED_API_KEY` |
| US | Alpha Vantage | `stockbot/markets/us/sources/alpha_vantage.py:737 refresh_news_sentiment` · `:875 refresh_put_call_ratio` · `:1028 refresh_alpha_vantage_daily` | 시장 뉴스 감성·SPY put/call(표시 전용, 가중 0) | 워커 일 1회 KST(`stock_analysis_worker.py:4705-4746`), 체크 3600s | `as_of` 4 · `fetched_at` 2 + `put_call_session_date` 명시(`:4729` — 안 넘기면 as-of 가 "latest" 로 미확정) | `surface_export`, `stock_analysis_worker` | PARTIAL(조건부) — `surface_export.py:3440` 키 미배선 blank · 무료 25콜/일 예산 원장 | `ALPHA_VANTAGE_API_KEY` |
| US | AAII 심리 설문 | `stockbot/markets/us/sources/aaii_sentiment.py:340 collect_aaii_sentiment` · `:410 refresh_aaii_sentiment` · `:514 load_aaii_sentiment` | 개인투자자 심리(주간) | KST 목·금·토만 일 1회(`stock_analysis_worker.py:4671` `_AAII_PUBLISH_WEEKDAYS={3,4,5}`) | `as_of` 10 · `fetched_at` 10 · 신선도 8일 임계(`surface_export.py:3418`) | `surface_export`, `desk_trader_advisor` | PARTIAL(조건부) — `AAII_SENTIMENT_ENABLED` 기본 False(`:4685`) | 없음(공개 HTML) |
| US | SPDR 섹터 보유 | `stockbot/markets/us/sources/spdr_sector_holdings.py:392 collect_spdr_holdings` · `:473 refresh_us_sector_etf_holdings` · `:584 load_us_sector_etf_holdings` | 섹터 ETF 보유 구성 | 워커 일 1회(체크 3600s) | `as_of` 16 · `fetched_at` 1 | (core 0) `stock_analysis_worker.py` | SCRIPT-ONLY(워커 전용) — `SPDR_SECTOR_HOLDINGS_ENABLED` 플래그 | 없음 |
| US | 공식 섹터 데이터 | `stockbot/markets/us/sources/official_sector_data.py:109 OfficialSectorDataClient` | 공식 섹터 분류(분석용) | `analyze_stock` 큐 | `as_of` 2 · `pit_` 6 | `produce_us_company_analysis` | ON-DEMAND(큐) | 없음 |
| US | 공식 매크로 발표 | `stockbot/markets/us/sources/official_macro_releases.py:826 collect_macro_releases` | 매크로 발표 원장(actual/consensus) | `official_macro` cadence 24h(`refresh_desk_market_data.py:120`) | `as_of` 6 | `refresh_desk_market_data` | LIVE(조립) | 없음 |
| US | 매크로 반응 수집 | `stockbot/markets/us/sources/macro_reaction_collector.py:163 compute_reaction_points` · `:243 collect_macro_reactions` | 발표 후 +30분 4축 반응 | `macro_reactions` cadence 900s(`:127`), 최대 96회 재시도(`:118`) | 발표 시각 기준 창(대상 없으면 콜 0) | `refresh_desk_market_data`, `public_figure_digest` | LIVE(조립) | 없음 |
| US | Polymarket 매크로 | `stockbot/markets/us/sources/polymarket_macro.py:488 collect_polymarket_macro_probabilities` | 예측시장 확률(CONTEXT_ONLY 명시) | `macro_predictions` cadence 3600s(`:125`) | `observed_at` 3 | `refresh_desk_market_data` | LIVE(조립) | 없음 |
| US | VIX 기간구조 | `stockbot/markets/us/sources/vix_term_structure.py:314 VixTermStructureProvider` · `:399 load_term_structure` | VIX 기간구조(콘탱고/백워데이션) | `vix_term_structure` cadence 3600s(`:122`), provider 자체 6회/일·30분 간격 | `as_of` 7 · `fetched_at` 11 · `observed_at` 5 · `trading_date` 11 | `refresh_desk_market_data`, `desk_trader_advisor`, `dashboard/app.py` | LIVE(조립) | 없음(야후 경유 `night_market.fetch_yahoo_quotes`) |
| US | KIS 미국 시세(계좌없는 키) | `stockbot/markets/us/sources/kis_us_quote_feed.py:206 fetch_us_quote` · `:262 fetch_us_session_trade` · `:353 fetch_us_daily_bars` · `:540 fetch_us_minute_bars` · `:602 fetch_us_minute_history` | US 현재가·세션 체결·일/분봉 | US 섀도우 러너 폴 `US_SHADOW_POLL_SEC` 기본 10s(`us_shadow_runner.py:1550`) · 주문 러너 `US_LIVE_POLL_SEC` 기본 10s(`us_order_runner.py:843`) · 스캔 REGULAR 구간 | 타임스탬프 필드 없음(호출자 스탬프 의존) | `us_order_runner`, `us_scan_runner`, `us_shadow_runner`, `us_intraday`, `produce_us_company_analysis` | LIVE(조립, 섀도우) — **US 주문 러너는 미기동**(`stockbot/app/README.md:73`) | `KIS_QUOTE_*` |
| US | KIS 미국 실시간 지수·섹터 | `stockbot/markets/us/sources/kis_us_realtime.py:251 fetch_us_quotes` · `:284 fetch_us_index` · `:289 fetch_us_sectors` · `:294 KisUsRealtimeProvider` | 표면 `index_live`·`sectors_live` | 표면 export 10s 데몬 + TTL: 지수 60s(`surface_export.py:4238`), 섹터 300s(`:4239`) | `fetched_at` 8 | `surface/surface_export.py` | LIVE(조립) | `KIS_QUOTE_*` |
| US | US 지수 히스토리 | `stockbot/markets/us/us_index_history.py:83 refresh_us_index_history` · `:136 load_us_benchmark` | 벤치마크 지수 일봉 | 팩터·분석 호출 시 | 미확인(타임스탬프 필드 grep 범위 밖) | `us_factor_provider`, `produce_us_company_analysis` | LIVE(조립, 간접) | `KIS_QUOTE_*` |
| US | US 마켓 클락·캘린더 | `stockbot/markets/us/us_market_clock.py:28 us_phase` · `:47 latest_completed_session` · `markets/us/calendar/us_calendar.py` · `calendar/us_session.py` | 세션 국면(PRE/REGULAR/POST)·개장일 | 매 틱 | 세션 경계 판정(파생) | core 20곳(`runner`, `idle_policy`, `observe_loop`, US 러너 전부) | LIVE(조립) | 없음 |
| US | US 체결 단위·비용 | `stockbot/markets/us/us_tick.py:55 us_tick_size` · `us_cost_model.py:30 UsCostModel` · `:93 realized_costs_usd` | 틱 사이즈·수수료/세금 모델 | 계산 시 | 해당 없음(계약 상수) | `us_kis_order_client`, `us_shadow_book`, `us_core_rebalance`, `us_scenario` | LIVE(조립, 파생) | 없음 |
| 공통 | 스캔 산출 PIT 스탬프 | `stockbot/app/scan/scan_orchestrator.py:825 pit_cutoff` · `:884 ScanRunEvidence.pit_cutoff` · `:1062 후보별 pit_cutoff` | 후보 파일·증거의 PIT 컷오프 | 스캔 1회마다 | **이 저장소의 실질 PIT 기제**. 위반은 `market_data/bar_integrity.py:233-235 CODE_BAR_AFTER_PIT_CUTOFF → LOOKAHEAD` 로 판정 | `candidate_writer`, `us_scan`, 측정 | LIVE(조립) | 없음 |
| 공통 | Bigdata MCP(외부) | `research/mcp_research_poc/local_bigdata_mcp_*.py`, `research_gate_shadow_v1.py` | 실적 서프라이즈·애널리스트 타깃·뉴스 감성 스냅샷 | 수동 실행(PoC) | 스냅샷만(리비전 이력 없음 — `RESEARCH_GATE_V1_AXES.md:7-8`) | 없음(`stockbot/`·`scripts/` import 0) | **PoC-only** — `.mcp.json` 에 `mcpServers.bigdata`(http, `mcp.bigdata.com`) 등록은 Claude 측 MCP 서버이지 봇 코드 경로 아님 | `BIGDATA_API_KEY` |
| 공통 | Alpaca(외부) | `research/mcp_research_poc/alpaca_smoke5.py`, `alpaca_bigdata_combo100.py`, `alpaca_limit_probe.py` | US 시세/옵션 probe | 수동 실행(PoC) | 미확인 | 없음 | **PoC-only** | `ALPACA_API_KEY`·`ALPACA_SECRET_KEY` |

### 1-1. PoC 실측 수치(파일에서 읽은 값만)

| 항목 | 값 | 출처 |
|---|---|---|
| 리서치 게이트 shadow v1 입력 후보 | 839 (거래 후보 839 전원 보존) | `research/mcp_research_poc/output/research_gate_shadow_v1.json` `input_candidates`·`trading_candidates_preserved` |
| 레인 분포 | DEEP 126 / LIGHT 210 / NO_RESEARCH 503 | 동 파일 `lane_counts` |
| 트리거 분포 | EARNINGS_SURPRISE_ABS15 179 · NEWS_SENTIMENT_ABS035 119 · ANALYST_TARGET_GAP_ABS20 116 · SEC_8K_EVENT 74 | 동 파일 `trigger_counts` |
| 외부 데이터 정합 | VALID 432 / MISMATCH_OR_NULL 53 / UNKNOWN 354 | 동 파일 `external_status_counts` |
| 축 상태 | earnings_surprise·analyst_target·news_sentiment = `WIRED_SNAPSHOT*`, analyst_revision = `PENDING_DURABLE_SNAPSHOTS` | 동 파일 `axes_status` |
| 영속 감사(2026-09-17 런) | 입력 839 → 고유 엔티티 484 · RESOLVED 485 / UNRESOLVED 14 / NOT_QUERIED 340 · data_complete_rows 421 | `output/runs/2026-09-17/summary.json` |
| 가격 정합 | SYMBOL_CURRENCY_COMPATIBLE 432 / RETURNED_TICKER_MISMATCH 53 / NO_RICH_DATA 354 | 동 파일 `price_status_counts` |
| Bigdata MCP 처리량 | 839종목 5배치 = 26.4~47.2초(3회 반복), found 483 | `output/local_mcp_test/bulk839/summary.json` |
| 실행 권한 | `execution_authorized=false`, `eligibility_status=NOT_EVALUATED_NO_RESEARCH_POLICY` | `output/runs/2026-09-17/summary.json` |

## 2. MISSING 축 — `data_requirements.py` 99축 중 생산자 부재 2건

`.venv/Scripts/python.exe -c "from stockbot.market_data.data_requirements import requirements_summary; ..."` 실행 결과(2026-09-19):
`axis_count=99`, `stage_counts={scan:42, score:20, scenario:8, entry:7, manage:22}`.

| 축 id | 단계 | 시장 | 선언된 사유(원문 요지) | 위치 |
|---|---|---|---|---|
| `scan.us_screener_layer` | scan | US | "미장에는 검색식 층 자체가 없다 → 등급 SCREENER_HIT 축이 구조적 결측" | `stockbot/market_data/data_requirements.py:503-509` |
| `score.premarket_range` | score | both | "S07 이 ScoreAxis(absent=True) 로 명시 선언한 생산자 부재 축" + 그 선언 근거였던 'premarket_low 가 구조적으로 항상 None' 은 실데이터와 어긋난다(재판정은 STR-17 소관) | `data_requirements.py:569-573` |

**주의(과대평가 방지)** — `always_present=True` 4축은 "키가 늘 있다"는 뜻이지 "값이 늘 찬다"가 아니다(`data_requirements.py:132-136`):
`scan.scout_score`, `scan.candidate_types`, `entry.activation_required`, `entry.risk_flags`.

**채움률 측정 불가(`EV_NONE`) 축** — 생산자는 있으나 관측 아티팩트에 각인 자리가 없는 축: `scan.turnover`, `scan.liquidity_floor`, `scan.us_universe`, `entry.rvol_band`, `entry.spread_bps`, 그리고 `manage.*` 22축 중 20축(`data_requirements.py:707-759` — payload 에 `symbol·decision·priced·snapshot_age_sec` 만 실린다). 이것은 "데이터 없음"이 아니라 "측정 자리 없음"이다(같은 파일 20-22행).

## 3. env 키 이름 — `env/trade.env` (값 미출력)

코드 소비자가 확인된 키:

| 키 이름 | 소비 지점(file:line) |
|---|---|
| `KIS_ENV`·`KIS_BASE_URL`·`KIS_APP_KEY`·`KIS_APP_SECRET`·`KIS_ACCOUNT_NO`·`KIS_ACCOUNT_PD` | 주문·계좌 경로(`shared/kis/config.py` 계열, TraderEnvGuard) |
| `KIS_QUOTE_ENV`·`KIS_QUOTE_BASE_URL`·`KIS_QUOTE_APP_KEY`·`KIS_QUOTE_APP_SECRET`·`KIS_QUOTE_CALLS_PER_SEC` | 시세 전용 2번째 앱키(`.claude/rules/security.md` P2-6 예외) |
| `KRX_OPENAPI_KEY` | `app/scan/live_providers.py:209`·`:1248` |
| `DART_API_KEY` | `live_providers.py:986`·`:1126`, `scan_orchestration.py:1063`, `observe_loop.py:4732`, `order_loop.py:8744`, `scripts/analyze_stock.py:428` |
| `NAVER_CLIENT_ID`·`NAVER_CLIENT_SECRET` | `live_providers.py:391`, `scripts/analyze_stock.py:750` |
| `BOK_API_KEY` (ECOS) | `surface/surface_export.py:4946` |
| `CUSTOMS_API_KEY` | `surface/surface_export.py:5131` |
| `FINNHUB_API_KEY` | `markets/us/sources/finnhub_client.py:371`, `produce_us_company_analysis.py:1190`, `surface_export.py:5175` |
| `FRED_API_KEY` | `markets/us/sources/fred_client.py:7` |
| `ALPHA_VANTAGE_API_KEY` | `markets/us/sources/alpha_vantage.py:155 ALPHA_VANTAGE_KEY_ENV` |
| `BIGDATA_API_KEY` | `research/mcp_research_poc/*` 만(PoC) + `.mcp.json` 헤더 |
| `ALPACA_API_KEY`·`ALPACA_SECRET_KEY` | `research/mcp_research_poc/alpaca_*.py` 만(PoC) |
| `KR_MACRO_CALENDAR_ENABLED`·`SPDR_SECTOR_HOLDINGS_ENABLED`·`AAII_SENTIMENT_ENABLED` | 각 provider 게이트(`stock_analysis_worker.py:4685` 등) |
| `TELEGRAM_BOT_TOKEN`·`TELEGRAM_CHAT_ID`·`OLLAMA_*`·`LOG_*`·거래 파라미터(`MAX_POSITIONS` 등) | 데이터 원천 아님(표면·실행) |

**env 에 존재하나 `*.py` 소비자 미발견**(확인 범위: 저장소 `*.py` 전체 grep): `NEWS_API_KEY`, `POLYGON_API_KEY`, `TIINGO_API_KEY`, `TWELVE_DATA_API_KEY`, `SIM_FIN_API_KEY`, `KOSDAQ_INDEX_ISCD`(상수 소비 미확인), `KRX_ID`/`KRX_PW`(가드 훅에만 등장 — KRX MDC 로그인 경로는 `live_providers.py:6-9` 에서 제거됨), `ARM_R`.

## 4. 갱신 주기 SSOT — 코드 상수 모음

**러너 스캔 슬롯** `stockbot/app/runner.py:166-200` (`_SCAN_SLOTS`, 표 순서 = 우선순위, 한 tick 한 슬롯):

| 슬롯 | 모드 | KST 창 | 비고 |
|---|---|---|---|
| `premarket` | PREMARKET | 07:00 ~ 08:10(`_PREMARKET_LATEST_START_HHMM`, 예산 50분 `:153`) | KR 주 스캔 |
| `premarket_catchup` | PREMARKET_CATCHUP | 08:30 ~ 08:50 | 후보 재생성 0 — 공시·마스터 신선화만(`app/README.md:26`) |
| `orb0906` / `intraday1` / `intraday2` | INTRADAY_UPDATE | 09:06~10:00 / 10:00~11:30 / 11:30~15:20 | 신규 키 적재 없음(갱신·rescue) |
| `us_premarket` | US_PREMARKET | 21:00 ~ 21:45 | **자식 프로세스**(`stockbot.app.us_scan_runner`, timeout 2400s `runner.py:244`) |
| `measurement` | MEASUREMENT | 16:10 ~ 23:59 | |
| `weekly_review` | WEEKLY_REVIEW | 일요일 10:00 ~ 12:00 | 요일 게이트 배타 |

**루프·데몬 주기**

| 주기 | 값 | 위치 |
|---|---|---|
| observe/order 루프 틱 | 기본 5.0s | `app/runtime/observe_loop.py:3390`, `order_loop.py:7783` |
| 유휴 틱(세션 닫힘) | 기본 120s(10~300 범위) | `app/runtime/idle_policy.py:66-69` |
| 표면 export 데몬 | 10.0s(유휴 60.0s) | `app/runner.py:252`·`:258` |
| 공시 체크(보유) | `NEWS_CHECK_INTERVAL_SEC` 기본 300.0s | `position/news_invalidation.py:63` |
| rescue | `RESCUE_INTERVAL_SEC` 기본 180s | `observe_loop.py:3816` |
| 포트폴리오 마크 폴 | 60.0s | `observe_loop.py:2037` |
| 워치리스트 인테이크 | 15.0s | `runner.py:757` |
| 시장컨텍스트 폴백 폴 | `MARKET_CONTEXT_FALLBACK_SEC` 기본 300s | `runner.py:723-739` |
| KR 분봉 TTL | 90.0s | `markets/kr/feed/kis_indicator_feed.py:232` |
| 데스크 시세 폴 | base 15.0s / active 7.0s | `analysis/quote_poll.py:83-85` |
| 관심종목 공시 폴 | 300s | `analysis/watchlist_disclosure_feed.py:41` |

**데스크 소스 cadence** `stockbot/analysis/refresh_desk_market_data.py:119-145` (`_SOURCE_CADENCE_SECONDS`, 초):
`official_macro` 86400 · `vix_term_structure` 3600 · `macro_predictions` 3600 · `macro_reactions` 900 · `us_market_brief` 300 · `kr_market_news` 300 · `watchlist_news` 900 · `kr_earnings` 300 · `holding_events` 86400 · `kr_macro_calendar` 86400 · `kr_market_context` 60 · `stock_ownership` 900 · `public_figures` 600 · `public_figure_reactions` 900 · `open_gap_forecast` 300 · `linked_ideas` 300. 클레임 lease 300s(`analysis/desk_source_health_store.py:97`).

**워커 데몬 체크 주기** `scripts/ops/stock_analysis_worker.py:389-418`:
`_INTERPRETATION_CHECK_SEC 60` · `_SECTOR_FLOW_CHECK_SEC 300` · `_US_BULK_REFRESH_CHECK_SEC 3600` · `_KR_SCAN_CHECK_SEC 300` · `_US_SCAN_CHECK_SEC 300` · `_FILING_DIGEST_CHECK_SEC 60` · `_PUBLIC_FIGURE_DIGEST_CHECK_SEC 300` · `_EXTERNAL_JUDGMENT_CHECK_SEC 300` · `_EVALUATE_SCENARIOS_CHECK_SEC 300` · `_RETENTION_CHECK_SEC 3600` · `_EOD_BATCH_CHECK_SEC 900` · `_REGIME_PLAN_CHECK_SEC 600`(`:4800`) · `_RUNNER_WATCHDOG_CHECK_SEC 300`(`:4859`).
US 벌크(SEC facts → core screen → 8-K 인덱스 → SPDR → AAII → Alpha Vantage)는 **단일 데몬 직렬**이며 각 잡의 "일 1회" 게이트는 KST `refresh_date` 스탬프 파일이 소유한다(`:4749-4775`). 워커의 US 프리마켓 폴백 개시 = 21:45 KST(`:398`), 러너 `us_premarket` 슬롯 만료와 같은 값(이중 실행 방지).

**표면 export 블록별 TTL** `stockbot/surface/surface_export.py`: KR 지수 60s(`:3948`) · US 지수 60s(`:4238`) · US 섹터 300s(`:4239`) · 야간 90s(`:4355`) · 토큰화 300s(`:4358`) · whale 900s(`:4361`) · 벤치마크 레이스 6h(`:4691`) · 국내 매크로 6h(`:4847`) · 관세 12h(`:4986`) · 장마감 후 공통 하한 1800s(`:3847`) · 하트비트 alive 임계 90s(`:379`).

## 5. PIT 처리 — 저장소 전역 사실

1. **`available_at` 필드는 사실상 부재**: 저장소 전체 `stockbot/` grep 결과 `available_at` 은 `app/runtime/shadow_lifecycle.py` 1회 + `surface/dashboard/templates/stockbotplan.html` 3회뿐이다. 즉 카탈로그 설계(`00_DATA_PLANE.md`)가 전제하는 축별 `available_at` 은 **현재 코드에 없다**.
2. **실질 PIT 기제 = `pit_cutoff`**: 55개 파일 308회. 스캔이 런당 1개 컷오프를 찍고(`scan_orchestrator.py:825`) 후보·증거에 전파하며(`:884`·`:1062`), 봉 시계열이 컷오프 뒤 봉을 물면 `LOOKAHEAD` 로 판정한다(`market_data/bar_integrity.py:233-235`). 컷오프 tz 취급 결함(UTC↔KST 9시간)은 `bar_integrity.py:108-114` 에 수정 이력과 함께 명시돼 있다.
3. **알려진 룩어헤드 결함(미해결)**: `PLAN.md:69 DAT-11` — DART 공시는 접수 **시각**이 없어(`rcept_dt` = YYYYMMDD, `dart_client.py:56-57`) 당일 공시가 00:00 으로 stamp 된다. 요구 수리 = `available_at ≤ decision_at` 필터.
4. **US 측은 접수 시각 보유**: SEC 계열은 `filed_at`·`acceptance`·`pit_*` 를 싣는다(`us_edgar_fts.py` filed_at 21·acceptance 7·pit_ 11, `sec_13f.py` pit_ 10, `sec_form4.py` pit_ 7 등) — KR/US 비대칭이 온도·역할 배정의 입력이다.
5. **US 스프레드·RVOL 결손**: `PLAN.md:71 DAT-12` — US 후보 파일에 결정 시점 spread/RVOL 생산자가 없어 RiskEngine 전 체인을 US 에 적용 못 한다(현재 `portfolio_gates` 4판정식만).

## 6. 확인한 범위 (읽은 파일 · 실행한 명령)

읽음:
- `.claude/agents/_SHARED_DOCTRINE.md`
- `stockbot/market_data/data_requirements.py`(전문 879행)
- `stockbot/app/runner.py:150-280`, `stockbot/app/README.md`
- `stockbot/app/scan/live_providers.py:1-120`
- `stockbot/analysis/refresh_desk_market_data.py:112-151`(cadence 표)
- `scripts/ops/stock_analysis_worker.py:4652-4820`
- `research/mcp_research_poc/COVERAGE_MATRIX_V0.md`, `RESEARCH_GATE_V1_AXES.md`, `MCP_RESEARCH_POC_README.md`
- PoC 산출 JSON 키: `output/runs/2026-09-17/summary.json`, `output/research_gate_shadow_v1.json`, `output/local_mcp_test/bulk839/summary.json`, `output/local_mcp_test/batch5/summary.json`

grep 범위(전수):
- `stockbot/markets/kr/sources/*.py`·`stockbot/markets/us/sources/*.py` 최상위 `def`/`class` 시그니처(생산 함수 line 확보)
- 같은 파일들의 PIT 필드 출현수(`available_at`·`as_of`·`fetched_at`·`observed_at`·`filed_at`·`filing_date`·`acceptance`·`period_end`·`trading_date`·`pubDate`·`pit_`)
- 모듈별 소비자 매핑: `stockbot/`·`scripts/`·`tests/` 전 `*.py` 에서 각 모듈 dotted path 문자열 출현(스크립트 = scratchpad `map_consumers.py`)
- 주기 상수: `stockbot/app/**`, `scripts/ops/stock_analysis_worker.py`, `stockbot/surface/surface_export.py`
- 키 이름: `env/trade.env` 좌변만(`^[A-Z0-9_]+`, 값 미출력) + 저장소 `*.py` 의 키 이름 사용처

실행:
- `.venv/Scripts/python.exe -c "... requirements_summary() ..."` → `axis_count=99`, `axes_without_producer=[scan.us_screener_layer, score.premarket_range]`
- `python .../map_consumers.py`(읽기 전용 문자열 스캔), `python .../pit_probe.py`(읽기 전용)
- `.mcp.json` 키 구조 출력(비밀값 `<redacted>` 치환)

## 7. 미확인 (`unverified`)

1. **런타임 산출물 probe 안 함** — 이 표의 `LIVE(조립)` 은 "상시 프로세스의 코드 경로에 조립돼 있다"까지다. `data/observe`·`data/state` 실제 파일의 존재·신선도·채움률은 확인하지 않았다(층 ④ 실산출 미확인). 채움률 실측은 `scripts/run_data_completeness.py`·`stockbot/learning/measurement/data_completeness` 소관.
2. `fnspace_consensus` 의 인증 키 이름 — 모듈에서 특정하지 못했다(`env/trade.env` 좌변에도 대응 이름 미발견).
3. `us_index_history.py` 의 PIT 필드 — 내 PIT grep 대상 디렉터리(`markets/*/sources`, `kr/market_context`) 밖이라 미조사.
4. `KOSDAQ_INDEX_ISCD`·`ARM_R` 의 소비 지점 — `*.py` grep 에서 매칭 없음(설정 상수 경로일 수 있음, 확인 범위에서 미발견).
5. `STRATEGY.md` §9(가설 있는 데이터 목록)과 이 인벤토리의 항목별 대조 — 이번 조사 범위 밖(lead 가 온도·역할 배정 시 대조 필요).
6. 각 provider 의 **호출량·rate limit 실측** — 코드 주석의 예산(예: Alpha Vantage 25/일, VIX 6회/일)만 읽었고 실제 콜 로그는 보지 않았다.
7. `research/lab/GPT_FEEDBACK/GPT_GOAL/DATA/*.md` 설계 문서 본문 — 파일 목록(11개)만 확인하고 본문은 읽지 않았다(지시 범위가 "KR 빈칸 채우기"의 입력 수집이라 코드 사실 우선).
8. KR 공매도 잔고 인박스 CSV 의 실제 투입 여부·최근 일자 — 파일 probe 안 함.
