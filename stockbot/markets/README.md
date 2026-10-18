# stockbot/markets — 시장별 소스·달력·비용·틱

두 시장(`kr`·`us`)이 **같은 골격**으로 대칭을 이룬다. 시장 고유의 것만 둔다 — 외부 데이터 어댑터(네트워크 IO), 거래일·세션 달력, 호가단위, 왕복 비용 모델, 유니버스. 시장 무관 커널은 `../market_data` 소관.

```
외부 소스(KIS·KRX·DART·Naver / yfinance·SEC·FRED·Finnhub)
  ─▶ sources ─▶ feed·gates·market_context ─▶ 스캔·전략·분석
달력·세션·틱·비용 ─▶ 슬롯 판정 · 주문 가격 격자 · net 성과
```

- 소비자: `app`(러너·스캔), `strategies`, `market_data`, `analysis`, `learning`, `portfolio`, `surface`, `scripts`

## 공통 축 (KR ↔ US 자매 모듈)

| 축 | KR | US |
|---|---|---|
| 세션·달력 | `kr/calendar/`: `market_session.py`(`session_phase`·`resolve_scan_profile`), `kr_calendar.py` | `us/calendar/`: `us_session.py`, `us_calendar.py` + `us/us_market_clock.py` |
| 유니버스 | `kr/sources/krx_universe.py`(`fetch_universe`) | `us/sources/nasdaq_universe.py`(`load_nasdaq_universe`) |
| 호가단위 | `kr/kr_tick.py`(`round_to_kr_tick`) | Rust `stock-data` `tick.rs`(SEC Rule 612 — Python `us_tick.py` 는 STR-25 삭제) |
| 왕복 비용 | `kr/cost_model.py`(`KrCostModel`) | Rust `stock-data` `cost.rs`(Python `us_cost_model.py` 는 STR-25 삭제) |
| 기업분석 | Rust `stock-analysis company-kr`(`rust/stock-analysis/src/company_kr/`, lake 만 읽음 — Python 생산자 `produce_kr_company_analysis.py` 는 T4.1-KR 2026-10-18 삭제, `kr/analysis/dart_analysis_loaders.py` 는 재무 비교·점수 fixture 용 `build_dart_fundamentals_load` 만 남음) | Rust `stock-analysis company-us`(`rust/stock-analysis/src/company_us/`, lake 만 읽음 — Python 생산자 `us/analysis/` 는 T4.1-B 2026-10-18 삭제) |
| 지수 이력 | `kr/market_context/krx_index_history.py` | lake D1 `SPY`(Rust 조립기 `company_us/price.rs` — `us_index_history.py` 는 T4.1-B 삭제) |

## kr/ — 50 모듈

- **루트 (2)**: `cost_model.py`, `kr_tick.py`
- **feed/ (5)**: `kis_feed.py`(`KisDataFeed` — 소비자 0, VI 필드 파서가 Rust 미이식이라 유지), `kis_daily_records.py`, `kis_minute_records.py`, `kis_daily_minute_records.py`, `lake_minute_sessions.py`
- **gates/ (1)**: `stock_status.py`(정지·관리) — 구 스캔의 `universe_filter.py` 는 스캔과 함께 삭제(STR-25 2026-10-04, 임계·판정식은 `krx_universe.py` 에 남음)
- **market_context/ (5)**: `market_context_builder.py`(`build_market_context` — 단일 생산자), `kospi_regime.py`, `kis_index_records.py`, `krx_index_history.py`, `sector_flow.py`
- **signals/ (2)**: `dart_disclosure.py`, `limit_up.py` (공시 제목 해석 `dart_disclosure_enrich.py` 는 Rust `company_kr/disclosures.rs` 로 이관·삭제, 2026-10-18)
- **sources/KIS (9)**: `kis_quote_feed`, `kis_fundamentals`, `kis_market_investor_flow`, `kis_supply_short_providers`, `kis_stock_status_provider`, `kis_sector_master`, `kis_research_axes`, `kis_index_realtime`(구 스캔 일봉 백엔드 `kis_krx_fallback` 은 2026-10-04 삭제 — 일봉 = lake KR D1)
- **sources/KRX (9)**: `krx_universe`, `krx_ohlcv`, `kr_lake_daily`(lake KR D1 판독기 — 2026-10-04 퇴역한 per-date JSON 원장 `krx_ohlcv_cache` 대체), `krx_openapi_client`, `krx_board_context`, `krx_breadth_provider`, `krx_supply_short_providers`, `krx_short_balance_inbox`
- **sources/DART (7)**: `dart_client`, `dart_company_fundamentals`, `dart_business_report`, `dart_deep_financials`, `dart_document_metrics`, `dart_governance_events`, `dart_structured_risk`
- **sources/기타 (6)**: `desk_collectors`(데스크 수집 빌더), `naver_news`, `naver_report_discovery`, `kr_night_futures`(야간선물 근월물 · 파서 — 야간 provider 는 Rust desk-collect, 2026-10-18), `archive_daily_source`, `kr_macro_calendar` (국장 실적 캘린더 `kr_earnings_calendar` 는 Rust `stock-surface desk-collect` `kr_earnings` 축으로 이관·삭제, 2026-10-14 · 소비자 없던 `fnspace_consensus` 는 KR 생산자와 함께 삭제, 2026-10-18)
- **analysis/ (1)**·**calendar/ (2)**: 위 표 참조
- 삭제(STR-25 1-D2): 구 KR 라이브 스캔 전용 어댑터 `kis_broker_provider`·`kis_credit_provider`·`kis_frgnmem_provider`·`kis_intraday_provider`·`kis_ranking`·`krx_factor_provider`·`krx_sector`·`dart_piotroski_provider`·`market_context/kospi_regime_feed` — 소비자(`app/scan/live_providers`)와 함께. 판단·수학 원본(`strategies/signals/flow_signals/*`·`market_data/factor_momentum`·`market_data/sector_rs`·`kospi_regime`)은 남는다.
- 삭제(STR-25 정리 2026-10-04, 가동 진입점 import 폐포 밖): 구 실시간 지표 피드 `feed/kis_indicator_feed`(분봉 RVOL pace·확정 분봉 — Rust `stock-data` `intraday.rs` 포트, 소비자 observe/order loop 는 S1 삭제)·구 KR 스캔 RS 어댑터 `sources/krx_rs_provider`(수학 = `strategies/signals/factors/rs_rating.py`·Rust `screen/rs_rating.rs`).
- 삭제(STR-25 S3, 구 데스크 export 와 함께): `scan_profile`(구 스캔 슬롯 정책)·`sources/kis_order_book_provider`(구 스캔 호가 enrich)·`sources/ecos_macro`·`sources/customs_trade`(구 export 의 네트워크 축 — 금리·환율 축은 `stockbot_io` `market_context` 작업이 수집).

## us/ — 24 모듈

- **루트 (1)**: `us_market_clock.py` (`us_cost_model`·`us_tick` 은 STR-25 삭제 — Rust `stock-data` 가 정본; `us_index_history` 는 T4.1-B 삭제)
- **sources/SEC·EDGAR (5)**: `sec_edgar_client`, `sec_submissions`, `sec_facts_store`, `sec_8k_items`, `sec_research` (US 기업분석 생산자만 쓰던 `sec_company_filing`·`sec_form4`·`sec_13f`·`sec_schedule13`·`sec_nport`·`sec_ftd` 는 T4.1-B 2026-10-18 삭제 — Rust `stock-filings`·`stock-analysis` 가 정본; 8-K 전문검색 색인 `us_edgar_fts` 는 소비자였던 미장 스캔과 함께 STR-25 S4 삭제)
- **sources/시세·유니버스 (5)**: `nasdaq_universe`, `us_lake_daily`(lake US D1 판독 — 2026-10-04 에 yfinance 일자별 JSON 원장 `us_ohlcv_history_store`·`yf_bar_provider`·`us_ohlcv_backfill` 을 대체), `kis_us_quote_feed`, `kis_us_realtime`, `kis_us_symbol_master`
- **sources/매크로·심리 (3)**: `official_macro_releases`, `macro_reaction_collector`, `alpha_vantage` (AAII 심리 설문 `aaii_sentiment` 는 2026-10-18 삭제 — 약관에 자동 수집·저장 조항이 없고 Disclaimer 를 읽지 못해 우리 자동 이용이 명시적으로 허락되지 않는 상용 원천, 리드 결정 · `docs/research/2026-10-18-source-terms-addendum.md` C9, 저장된 파일은 그대로(owner 결정); FRED 발표일 클라이언트 `fred_client` 는 소비자인 미장 브리핑과 함께 Rust `stock-surface desk-collect` 로 이관·삭제, 2026-10-14)
- **sources/섹터·breadth·팩터 (2)**: `us_sector_provider`, `us_market_daily`(공식 섹터 기록 `official_sector_data` 는 T4.1-B 삭제 — Rust `stock-filings official-records`; 미장 일 수집 — 스크리너 캐시 + lake US D1 → `features` `MKT:US` 시장 폭(`stockbot_io.derive.us_breadth`, Rust `stock_data::breadth`); 2026-10-04 에 OHLCV·시장 폭 JSON 원장과 `us_breadth_provider` 를 대체. 잔차 모멘텀 `us_factor_provider` 는 Rust `derive_grade` 포트로 대체돼 삭제. SPDR 섹터 ETF 보유종목 `spdr_sector_holdings`(ssga.com)는 2026-10-18 삭제 — 발행처 약관이 우리 자동 이용을 명시적으로 허락하지 않음, 리드 결정 · 같은 부록 C10, 저장된 `us_sector_etf_holdings.json` 은 그대로(owner 결정))
- **sources/기타 (2)**: `finnhub_client`, `finra_short`
- **calendar/ (2)**: 위 표 참조 (`analysis/` 는 T4.1-B 삭제)

## 계약·불변식

- **KIS 는 읽기 전용**이다. 주문은 Rust `stock-execd` 한 곳뿐, 여기 어댑터는 조회만.
- 시세 전용 2번째 앱키(`KIS_QUOTE_*`)는 계좌 필드 없는 `KisQuoteOnlyConfig` 로만 빌드된다.
- 가격은 주문 전 시장 격자에 정렬한다(`kr_tick` · US 는 Rust `tick.rs`).
- 성과는 왕복 비용 모델을 통과한 **net** 기준(세금·수수료·슬리피지).
- 세션 판정은 달력 모듈이 단독으로 한다 — 스캔 슬롯·룩어헤드 컷이 여기 종속.
- 외부 응답은 `../shared/contracts` 로 파싱하고 결측·stale 을 0 으로 강등하지 않는다.

## 상태 파일 (`../shared/paths.py` · `../shared/us_paths.py`)

KR: `market_ohlcv_cache_dir()`, `krx_supply_short_cache_dir()`, `krx_short_balance_ledger_dir()`, `kis_sector_master_cache_path()`, `kr_liquidity_floor_path()`, `index_history_cache_path()`
US: `us_universe_master_cache_path()`, `us_cik_map_cache_path()`, `us_sec_facts_dir()`, `us_8k_event_index_path()` (일봉·시장 폭은 lake — `us_lake_daily`, `features` `MKT:US`)

## 테스트

`tests/unit/` — `test_market_session.py`, `test_us_session.py`, `test_kr_tick.py`, `test_us_tick.py`, `test_quant_cost_model.py`(KR), `test_us_cost_model.py`, `test_krx_universe.py`, `test_market_context_builder.py`, `test_{kis,krx,dart,sec}_*.py` 다수

## 알려진 한계

- US 스캔 시세는 yfinance(비공식 API)에 의존한다. 주문 계약은 KIS 해외, US 주문 러너는 현재 미기동.
- 개별 소스의 rate-limit·키 요구는 각 모듈 docstring에 있다. 실제 키 보유 여부는 `미확인`.

## 관련 문서

`../../ARCHITECTURE.md` §4 · `../../STRATEGY.md` · `../../PLAN.md`
