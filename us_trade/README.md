# us_trade — 미장(US) 코어

KR 코어(`trade/`)와 **같은 골격, 다른 시장**이다. 이 문서는 차이점 중심으로 적는다. `us_trade`는 `trade.shared` 커널만 import 하고 KR 코어의 실행 모듈은 import 하지 않는다.

## KR과 다른 점 (요지)

| 축 | KR (`trade/`) | US (`us_trade/`) |
|---|---|---|
| 데이터 루트 | `data/{state,ledger,learning,observe}` | `data/us/...` (`us_trade/paths.py` SSOT) |
| 유니버스 | KRX | NASDAQ Symbol Directory 파일 (`nasdaq_universe`) |
| 봉 | KIS 국내 | yfinance 벌크(스캔) + KIS 해외(틱·분봉) + 로컬 일봉 원장 |
| 재무 | DART | SEC EDGAR XBRL(`sec_edgar_client` → `sec_facts_store`) |
| 세션 | `trade/shared/market_session` | `trade/shared/us_session` + `us_market_clock`(캘린더 결합) |
| 진입 장부 | 시나리오 큐 | `us_shadow_book`(shadow) / `us_order_runner` 내부 상태(live) |

## 프로세스 구성 (코드 확인)

- **스캔** — 분석 워커(`scripts/ops/stock_analysis_worker.py:4155`)가 `python -m us_trade.infra.us_scan_runner` 를 **one-shot 자식 프로세스**로 띄운다. ET 국면에 따라 PRE/REGULAR/AFTER + 장중 슬롯(`US_SCAN_INTRADAY_SLOTS`, 기본 10:00·11:30·14:00 ET).
- **shadow 계획·틱** — KR 트레이드 러너(`trade/infra/runner.py`)가 **in-process 데몬 스레드 2개**로 돌린다: `us-shadow-plan`(`us_trader_advisor.produce_us_shadow_plan`)과 `us-shadow`(`us_shadow_runner.run_loop`). 별도 프로세스가 아니다.
- **라이브 주문** — `us_trade/infra/us_order_runner.py` 는 **별도 프로세스**이고 현재 **어떤 런처도 기동하지 않는다**. `scripts/restart_bot.py` 가 띄우는 데몬은 `discord_bot`·`trade_runner` 둘뿐이며, 저장소 안에서 `us_order_runner` 를 실행하는 경로는 테스트뿐이다.

## 모듈

### application · entry · strategy

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `application/us_trader_advisor.py` | 후보→분석→결정론 선별→Shadow 승인 계획 | `produce_us_shadow_plan` | trade/infra/runner |
| `application/us_research_bundle.py` | 7소스 리서치 번들 순수 조립 | `build_us_research_snapshot` | produce_us_company_analysis |
| `entry/us_scenario.py` | 후보 → 사다리 진입 계획(limit-only·구조 손절·1R) | `build_us_scenario` | advisor, shadow/order runner, us_shadow_book |
| `entry/us_entry_band.py` | 미장 진입 밴드 상태기계 + wait 정책 | `decide_band_advance`, `evaluate_wait_better` | us_shadow_runner, us_shadow_book, us_catalog |
| `strategy/us_catalog.py` | US 전략 시드 레지스트리(playbook 어휘는 shared 재사용) | `match_seed`, `seed_sleeve` | advisor, shadow runner/book, dashboard |
| `strategy/us_core_screen.py` | 횡단면 펀더멘털 스크린(순수·무네트워크) | `build_us_core_screen` | run_us_core_screen, forward, direction grade |
| `strategy/us_portfolio.py` | USD 리서치 포트폴리오 목표 + 단일 writer 편입 job | `submit_us_portfolio_job`, `drain_us_portfolio_jobs` | dashboard/app, 워커 |
| `paths.py` | `data/us/` 4계층 상수 SSOT | `US_DATA_*` | 전 패키지, 워커, 스크립트 |

### observe (스캔·세션)

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `us_scan.py` | 전 유니버스 스캔 오케스트레이터 | `run_us_scan` | us_scan_runner |
| `us_scout.py` | 통화중립 신호 + 횡단면 demeaned-rank 결합 | `compute_signals`, `score_cross_section` | us_scan, candidate_writer, us_core_screen |
| `us_gates.py` | 데이터 품질(룩어헤드 컷·봉 무결성) + 유동성 게이트 | `check_us_bars_quality`, `check_us_liquidity` | us_scan |
| `us_candidate_writer.py` | 공유 candidate.v1 계약 위 얇은 조립 | `write_us_candidate_file` | us_scan, 워커 |
| `us_intraday.py` | 정규장 증거로 제한된 장중 보강 | `build_us_intraday_evidence` | us_scan, us_scan_runner |
| `us_market_clock.py` | 캘린더를 순수 세션 커널에 결합 | `us_phase`, `latest_completed_session` | runner 2종, us_scan, 스크립트 |
| `us_market_brief.py` | 전일 미국장 브리핑 캐시 + 이벤트 창 | `refresh_us_market_brief`, `us_event_window_stamp` | KR 루프 2종, us_shadow_runner |

### observe/providers

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `nasdaq_universe.py` | NASDAQ 심볼 디렉터리 = 상장 범위 정본 | `load_nasdaq_universe` | us_scan, us_scan_runner, 워커 |
| `yf_bar_provider.py` | yfinance 벌크 일봉(스캔 피드) | `fetch_yf_daily_bars_bulk` | us_scan, backfill |
| `us_ohlcv_history_store.py` | 벌크 봉의 write-through 일봉 원장 | `UsMarketOhlcvStore` | us_scan, shadow runner, grade, backfill |
| `us_ohlcv_backfill.py` | 다년 일봉 백필(계획→spool→병합) | `plan_backfill`, `spool_months` | backfill_us_ohlcv_history |
| `kis_us_quote_feed.py` | KIS 해외 read-only 시세·분봉 | `build_us_quote_client`, `fetch_us_minute_bars` | runner 2종, 워커, analyze_stock |
| `kis_us_symbol_master.py` | KIS 공개 마스터의 한글 종목명 | `load_kis_us_symbol_names` | nasdaq_universe |
| `us_sector_provider.py` | NASDAQ 스크리너 섹터·시총 | `load_us_sectors` | us_scan, us_scan_runner, 워커 |
| `spdr_sector_holdings.py` | SPDR 섹터 ETF 보유(관측 전용 2차 소스) | `collect_spdr_holdings` | 워커 |
| `us_factor_provider.py` | 잔차 모멘텀 + 하락일 파티션(역행 강도) | `UsFactorMomentumProvider` | us_scan |
| `us_breadth_provider.py` | A/D·이평 상회·52주 신고저 내부지표 | `UsBreadthProvider` | us_scan, us_scan_runner |
| `sec_edgar_client.py` | SEC EDGAR + XBRL 재무 정규화(미장 재무 정본) | `SecEdgarClient`, `normalize_sec_financials` | SEC 계열 전부, analyze_stock, ingest 스크립트 |
| `sec_facts_store.py` | companyfacts compact 정규화 캐시 | `collect_us_sec_facts`, `load_us_sec_facts` | run_us_core_screen, us_core_screen |
| `sec_submissions.py` | PIT-safe 제출 메타데이터 | `SecSubmissionsClient` | SEC 계열, analyze_stock, 워커 |
| `sec_company_filing.py` | 공시 메타 + 10-K Item 1 발췌 | `SecCompanyFilingClient` | analyze_stock, produce_us_company_analysis |
| `sec_8k_items.py` | 8-K Item 레지스트리 + 위험 정책 | `item_spec`, `normalize_8k_items` | sec_company_filing, us_edgar_fts |
| `us_edgar_fts.py` | EDGAR 전문검색 8-K 사건유형 축 | `collect_8k_index_for_date` | us_scan, us_scan_runner, 워커 |
| `sec_form4.py` | Form 4 내부자 시장거래 정규화 | `SecForm4Client` | analyze_stock, produce_us_company_analysis |
| `sec_schedule13.py` | Schedule 13D/G 정규화 | `SecSchedule13Client` | analyze_stock, produce_us_company_analysis |
| `sec_13f.py` | 13F 벌크 → 불변 CUSIP SQLite 인덱스 | `build_sec13f_index` | ingest_sec_13f, analyze_stock |
| `sec_nport.py` | N-PORT 벌크 스트리밍 인덱스 | `build_sec_nport_index` | ingest_sec_nport, analyze_stock |
| `sec_ftd.py` | fails-to-deliver 불변 인덱스 | `build_sec_ftd_index` | ingest_sec_ftd, analyze_stock |
| `sec_research.py` | 자본질·주식공급·세그먼트 부가 사실 | `build_segment_component` | produce_us_company_analysis |
| `finnhub_client.py` | 시세·뉴스·재무 read-only 클라이언트 | `FinnhubClient` | analyze_stock, us_market_brief, desk refresh |
| `finra_short.py` | FINRA 공매도 잔고·Reg SHO | `FinraShortClient` | analyze_stock, produce_us_company_analysis |
| `fred_client.py` | FRED 경제지표 발표 일정 | `fetch_us_econ_calendar` | us_market_brief |
| `official_macro_releases.py` | 공식 매크로 일정 + PIT 전망 병합 | `collect_macro_releases` | refresh_desk_market_data |
| `macro_reaction_collector.py` | 발표 후 크로스에셋 반응 관측 | `collect_macro_reactions` | refresh_desk_market_data, public_figure_digest |
| `polymarket_macro.py` | 라이선스 게이트 매크로 확률 | `collect_polymarket_macro_probabilities` | refresh_desk_market_data |
| `official_sector_data.py` | ClinicalTrials·openFDA·USAspending | `OfficialSectorDataClient` | analyze_stock, produce_us_company_analysis |
| `alpha_vantage.py` | 뉴스 감성 · 지수 대용 put/call (일 25콜 하드캡) | `parse_news_sentiment`, `reserve_call` | 워커, probe |

### execute · manage · infra · learn

| 파일 | 역할 | 진입점 | 소비자 |
|---|---|---|---|
| `execute/us_kis_order_client.py` | US 해외 주문 클라이언트(4중 게이트·limit-only) | `UsKisOrderClient` | us_order_runner |
| `execute/us_order_state.py` | US 주문 상태기계(PENDING 합법) | `UsOrderStateMachine` | us_order_runner, us_fill_reconcile |
| `execute/us_order_query.py` | 미체결(nccs)·체결내역(ccnl) 조회·파서 | `fetch_fills`, `parse_open_orders` | us_fill_reconcile, us_order_runner |
| `execute/us_fill_reconcile.py` | ccnl 체결진실 → OSM 델타 + 브로커 대조 | `apply_fills`, `reconcile_open_orders` | us_order_runner |
| `execute/us_cash_ledger.py` | 현금/BP 차감 장부(fundable 하드 게이트) | `UsCashLedger` | us_order_runner |
| `execute/us_order_churn.py` | 반복 발주 차단 가드 | `ChurnGuard` | us_order_runner |
| `execute/us_kill_switch.py` | US durable kill gate | `UsKillSwitch`, `read_active` | us_order_runner, us_shadow_runner |
| `manage/us_shadow_book.py` | pending limit·포지션 수명·crash-only 영속(실주문 0) | `UsShadowBook`, `replay_journal` | shadow/order runner, rebuild 스크립트 |
| `manage/us_trade_journal.py` | US TradeEvent 원장 writer | `UsTradeJournalWriter` | runner 2종 |
| `manage/us_entry_deny.py` | US armed-but-denied 원장 | `UsEntryDenyLedger` | us_shadow_runner |
| `manage/us_core_rebalance.py` | 미장 CORE 슬리브 월 1회 리밸런스(반사실) | `run_us_core_lane` | us_shadow_runner |
| `infra/us_scan_runner.py` | 전 유니버스 스캔 one-shot CLI(read-only) | `main` | 워커 자식 프로세스 |
| `infra/us_shadow_runner.py` | shadow 매매 러너(후보→시나리오→틱) | `run_loop`, `run_tick` | trade/infra/runner 스레드 |
| `infra/us_shadow_approval.py` | US 전용 revision 고정 승인 계약 | `publish_us_shadow_approval`, `UsShadowApprovalGate` | advisor, us_shadow_runner |
| `infra/us_order_runner.py` | 라이브 주문 러너(별도 프로세스·현재 미기동) | `run_us_order_loop`, `main` | (테스트만) |
| `learn/us_core_screen_forward.py` | 스크린 forward 등록·정산 | `settle_us_core_screen_forward` | run_us_core_screen, desk_methodology |
| `learn/measurement/us_stock_direction_grade.py` | US 종목 방향 등급 2팔 정산 | `register_observation`, `load_ledger` | 워커, dashboard |

## 계약·불변식

- **shadow는 실주문 0**. `us_shadow_runner`·`us_shadow_book`은 브로커에 상태변경 요청을 보내지 않는다.
- **발주 유일 지점 = `us_kis_order_client`**, 그리고 그 구성 자체가 `prod ∧ ENABLE_TRADING ∧ CONFIRM_LIVE`를 강제한다 — shadow(paper) env에서는 클라이언트를 만들지 못하고 러너가 exit≠0 으로 죽는다.
- **체결은 ccnl 에서만 온다**. 발주 응답(`rt_cd=0`)을 체결로 해석하지 않는다.
- **limit-only**: 시장가 매도가 없으므로 합성 스톱도 marketable limit 으로 낸다.
- **EXIT-always**: 청산은 kill·breach 로 게이트하지 않는다.
- **부팅 귀속 불가 = HALT**.
- US kill 파일명은 shadow·order 러너가 **같은 파일**을 본다.

## 상태 파일 (`us_trade/paths.py` · `trade/shared/paths.py`)

`us_core_fills_path`/`us_core_book_path`/`us_core_status_path` · `us_sec_facts_dir`/`_path` · `us_core_screen_forward_path` · `us_stock_direction_grade_ledger_path`/`_report_path` · `us_universe_master_cache_path` · `us_cik_map_cache_path` · `us_8k_event_index_path` · `us_sector_etf_holdings_path` · `us_intraday_evidence_log_path` · `us_market_ohlcv_cache_dir` · `alpha_vantage_state_path` · `shadow_comparison_book_dir` · `watchlist_path`

## 테스트

`tests/unit/` 중 `us_trade` 를 import 하는 파일 71개 — `test_us_scan.py`, `test_us_shadow_book.py`, `test_us_order_runner.py`, `test_us_core_screen.py`, `test_sec_*.py` 계열.

## 알려진 한계

- `us_order_runner`는 구현·테스트만 있고 **가동 경로가 없다**(런처 미배선). 라이브 점화는 대표님 승인 사항.
- `polymarket_macro`는 현재 서버 리전에서 공개 엔드포인트가 차단돼 Polygon 확정 체결 경유로만 수집한다.
- `spdr_sector_holdings`는 관측 전용 2차 소스다 — 섹터 소속 정본은 NASDAQ 쪽이며 두 소스는 불일치한다.
- `alpha_vantage`는 무료 티어 일 25콜 하드캡 안에서만 돈다.
