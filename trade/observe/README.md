# trade/observe — 관측(유니버스·수집·시장맥락·스캔 펀넬)

**역할**: 외부 소스에서 사실을 모아 품질을 검사하고 펀넬을 돌려 "오늘 감시할 후보" 파일을 낸다(흐름 1).

```
get_universe_bars → filter_universe(시총·거래대금) → check_quality(STALE/CORRUPT·불량 제외)
→ run_scout(RVOL·레벨) → classify → route → run_all_specialists → rank → write_candidate_file(atomic)
```

아래로 `shared`·`levels`·`strategy`를 쓰고 `infra`(러너)가 이 패키지를 호출한다.

## 모듈

### `orchestration/` — 펀넬 배선 (소비자: infra·learn)

`scan_orchestrator.py` 펀넬 1회 실행 SSOT(`run_scan`) · `candidate_writer.py` 랭킹→`candidate.v1` 원자 쓰기 · `live_providers.py` settings→provider 조립 · `provider_bundle.py` 묶음 타입

### `gates/`·`classify/`·`scan_profile.py` — 필터·분류 (소비자: orchestration·infra)

`universe_filter.py` 시총·거래대금·가격 · `data_quality_gate.py` STALE/CORRUPT · `stock_status.py` 관리·정지·경고 · `cheap_scout_runner.py` 경량 스카우트 · `classify/candidate_type_classifier.py` 후보 유형 태깅 · `scan_profile.py` 슬롯 실행 정책

### `feed/`·`market_data/` — 봉·시세 seam (소비자: infra·application)

`kis_feed.py` `DataFeedProtocol` · `kis_indicator_feed.py` rvol/atr · `kis_daily_records.py`·`kis_daily_minute_records.py` 일봉·분봉 · `replay_feed.py` 리플레이 · `market_data/kis_minute_records.py` 분봉 파서 · `market_data/resample.py` 1분→60m/240m

### `market_context/` — 시장 환경 (소비자: infra·application·learn·strategy)

`market_context_builder.py` `MarketContext` **단일 생산자** · `board_context.py`·`breadth.py` seam · `market_breadth.py` 내부지표 레짐 · `kospi_regime.py`·`kospi_regime_feed.py` 레짐 수치+BULL/SIDEWAYS/BEAR · `krx_index_history.py` 지수 history · `kis_index_records.py` 지수 일봉 파서 · `sector_flow.py` 업종 자금흐름 · `theme_cluster.py` 테마 클러스터 · `interpretation_brief.py` LLM 브리핑

### `providers/` — 외부 소스 어댑터 (소비자: orchestration·infra·application)

- **KIS**: `kis_krx_fallback.py` KR 완료 일봉 · `kis_sector_master.py` 업종+밸류 · `kis_ranking.py` 순위 seed · `kis_research_axes.py` 컨센서스·대차 · `kis_supply_short_providers.py` 투자자·공매도 · `kis_quote_feed.py` · `kis_intraday_provider.py` · `kis_stock_status_provider.py` · `kis_order_book_provider.py` · `kis_broker_provider.py` · `kis_credit_provider.py` · `kis_frgnmem_provider.py` · `kis_fundamentals.py` · `kis_index_realtime.py`·`kis_us_realtime.py` · `kis_market_investor_flow.py`
- **KRX·일봉**: `krx_universe.py` universe+유동성 하한 · `krx_ohlcv_cache.py` per-date 전시장 캐시 · `krx_short_balance_inbox.py` 공매도 잔고 인박스 · `archive_daily_source.py` 로컬 2차 · `krx_bar_provider.py` · `krx_ohlcv.py` · `krx_openapi_client.py` · `krx_board_context.py` · `krx_breadth_provider.py`·`krx_factor_provider.py`·`krx_rs_provider.py` · `krx_sector.py` · `krx_supply_short_providers.py`
- **DART**: `dart_deep_financials.py` 정본 재무 · `dart_document_metrics.py` 공급계약·잠정실적 · `dart_governance_events.py` 내부자·5%·자사주 · `dart_client.py` · `dart_company_fundamentals.py` · `dart_business_report.py` · `dart_structured_risk.py` · `dart_piotroski_provider.py` · `fnspace_consensus.py`
- **매크로·심리**: `ecos_macro.py` 한국은행 · `customs_trade.py` 관세청 · `kr_macro_calendar.py` · `kr_earnings_calendar.py` · `vix_term_structure.py` · `aaii_sentiment.py` · `macro_interpretation.py`
- **뉴스·인물·데스크**: `benchmark_race.py` 봇 vs 버크셔·ARK·지수 · `naver_news.py` · `naver_report_discovery.py` · `public_figure_feed.py` · `market_flow_analysis.py` · `linked_ideas.py` · `open_gap_forecast.py` · `stock_ownership_radar.py` · `night_market.py` · `tokenized_markets.py` · `stock_whale_positions.py`

## 계약·불변식

- **후보 파일은 매수 신호가 아니다**: `action`·`buy`·`sell`·`order_side`·`trade_eligible` 금지. 진입 권위는 시나리오 큐.
- **품질 게이트는 가리지 않는다**: stale·corrupt를 병렬 수집해 사유별로 기록한다. 불량 심볼은 스카우트에서 빼되 status 는 스탬프.
- **완료 봉만**: 분봉 `confirmed_minute_bars`, 일봉 완료 세션 기준.
- **provider seam**: 오케스트레이터는 `BarProvider`·`DailyHistoryProvider`·`StockStatusProvider` 프로토콜만 알고 어댑터는 `live_providers` 가 주입.
- **출력 경로 주입**: `write_candidate_file` 은 `output_dir` 를 받고 해석은 `infra/scan_orchestration.py` 가 한다.

## 상태 파일·원장 (`trade/shared/paths.py`)

`candidates_dir` 후보 파일 · `market_ohlcv_cache_dir` 전시장 OHLCV · `kr_liquidity_floor_path` 유동성 하한 · `index_history_cache_path` · `kis_sector_master_cache_path`·`kis_sector_names_cache_path`·`kis_value_master_cache_path` · `market_internals_history_path`·`market_context_fallback_path` · `krx_supply_short_cache_dir` · `inbox_krx_short_balance_dir`→`krx_short_balance_ledger_dir` · `aaii_sentiment_path`·`vix_term_structure_path`

## 테스트

`tests/unit/` 평면·모듈명 대응 — `test_scan_orchestrator.py`·`test_candidate_writer.py`·`test_data_quality_gate.py`·`test_krx_universe.py`·`test_market_context_builder.py`·`test_kis_*_provider.py`·`test_dart_*.py`. 전부 fixture 기반(네트워크 0).

## 알려진 한계

- `providers/open_gap_forecast.py`는 **프로덕션 소비자가 없다**. 데스크의 `open_gap_forecast.v1`은 `application/refresh_desk_market_data.py`가 빈칸으로 쓴다.
- `aaii_sentiment.py`·`kr_macro_calendar.py`는 약관 판단이 걸린 플래그 구동 소스.
- `live_providers.py` 는 1,300줄대 조립 모음이라 켜지는 provider 는 `settings` 플래그로 갈린다.

구조 지도 = `../../ARCHITECTURE.md`
