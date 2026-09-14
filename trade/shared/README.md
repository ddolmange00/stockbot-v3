# trade/shared — 기저 계층(계약·수학·유틸·KIS 조회)

**역할**: 시장·전략 중립인 값객체(계약), 순수 수학(quant), 경로·원자쓰기·시각 유틸, 조회 전용 KIS 스택.
입력 = 상위가 건네는 raw dict·봉 배열·설정값 → 결정 = 스키마 검증(불법이면 raise)·순수 계산 → 출력 = 값객체·수치·`data/` 절대경로.
흐름 위치 = **모든 폴더의 아래**. 상위 코어 9패키지 import 0(`test_layer_boundary.py` 강제).

## 모듈

### 최상위 — 달력·경로·원장 (소비자: 전 계층 + dashboard·surface·scripts·us_trade)

`paths.py` **`data/` 경로 SSOT**(모든 영속 경로의 출처) · `market_session.py`·`us_session.py` KR·US 세션 단계(`session_phase`·`resolve_scan_profile`) · `kr_calendar.py`·`us_calendar.py` KR 휴장(로컬 XKRX)·NYSE 휴장/조기폐장 · `watchlist.py` 관심종목 원장·수명주기(`WatchlistCurationStore`) · `market_freshness.py`·`local_llm.py` 신선도 임계·로컬 LLM 설정 · `indicators/daily_indicators.py` ATR(Wilder)·평균거래량·RSI·SMA·볼린저

### `contracts/` — 값객체·JSON 스키마 (소비자: 최상위와 동일)

- **스캔→진입**: `candidate_schema.py` 후보 파일 `candidate.v1`(`parse_candidate_file`) · `scenario_match.py` 후보×플레이북 매치셋 · `entry_decision_schema.py` 진입 결정 · `scanner_models.py` 펀넬 모델 · `strategy_catalog.py` **전략 정체성 1곳**
- **원장**: `trade_journal.py` 청산+사건 · `portfolio_ledger.py` **목표** 원장 · `core_book.py`·`us_core_book.py` CORE 체결 · `external_broker_snapshot.py` 외부(토스) 관측
- **시장 데이터**: `daily_bar.py` 일봉 · `chart_series.py` 내용주소 시리즈 · `bar_integrity.py` 봉 무결성 · `feed_models.py` `DataFeedProtocol` seam · `market_context.py` 시장 환경
- **리서치**: `company_analysis.py` 시점고정 종목분석 정본 · `core_screen.py`·`core_screen_deep.py` CORE 스크린·DART 재무 2층 · `instrument_evidence.py` 증거 · `market_brief.py` 브리핑 · `us_research.py` 미장 · `broker_report.py` 리포트
- **큐레이션·실험**: `watchlist.py` 논지·provenance · `strategy_proposal.py`·`knowledge_item.py` 전략 후보·지식 · `experiment.py`·`shadow_comparison.py` LAB·실험 팔 · `dashboard_state.py` 대시보드 스냅샷 · `grant_reconstruction.py` 부여 재구성

### `quant/` — 순수 수학·측정 (소비자: strategy·entry·risk·manage·learn·infra·us_trade)

- **사이징·청산**: `risk_sizer.py` ATR 스톱+리스크 예산 사이징 · `tranche_plan.py` 분할 사다리 · `setup_geometry.py` 스톱 하한·좌표 지문 · `chandelier.py` ATR 트레일 · `limit_reaper.py` 미체결 회수 · `slippage.py` 크기 인지 슬리피지 · `cost_model.py`·`us_cost_model.py` 왕복 비용
- **시장·신호**: `market_regime.py` 추세·변동성 레짐 · `breadth_internals.py` A/D·이평·신고저 · `sector_rs.py`·`factor_momentum.py` 섹터 RS·잔차/동적 모멘텀 · `candidate_grade.py`·`direction_grade.py` 후보 등급·방향 등급 · `event_windows.py` 이벤트 창 · `swings.py` 지그재그 · `bar_integrity.py` TF 정합 커널
- **측정·통계**: `trade_attribution.py` MFE/MAE · `trade_journal_cohort.py` 아키타입 net-R · `backtest.py`·`triple_barrier.py`·`multi_horizon.py` 라벨링·비용차감 · `risk_metrics.py` VaR·CVaR·MDD · `information_coefficient.py`·`stratified_test.py` rank-IC·층화검정 · `multiple_testing.py`·`overfitting.py` FDR·DSR/PBO · `cross_validation.py` CPCV · `_numeric.py` 가드

### `utils/` — 영속·env·시각 (소비자: 최상위와 동일)

`atomic_json.py` **원자 쓰기(fsync→replace)**·`write_json`·`append_jsonl` · `env_loader.py` 명시 경로 env+`SurfaceEnvGuard`·`TraderEnvGuard` · `file_lock.py` 배타 파일락 · `time_utils.py` tz-aware 시각·거래일·만료 · `log_partition.py`·`logging.py` 날짜 파티션 로그·구조화 JSON 로깅 · `provenance.py`·`policy_lineage.py` run_id·git sha·정책 지문 · `kr_tick.py`·`us_tick.py` KRX 호가단위·SEC Rule 612 격자 · `text_hygiene.py` 텍스트 오염 검출 · `process_probe.py` 프로세스 probe·기동

### `kis/` — 조회 전용 KIS 스택 (소비자: observe·execute·infra·us_trade·scripts)

`config.py` 설정+TR_ID 맵·`KisQuoteOnlyConfig`(계좌 필드 없음) · `auth.py` OAuth 토큰 캐시 · `transport.py` 인증 전송 · `client.py` 조회 전용 REST · `order_records.py` 잔고/체결 파서 · `rate_limiter.py` 레이트 리미터 · `holiday_calendar.py` 휴장일 캘린더

## 계약·불변식

- **base 계층**: 상위 코어 import 0(third-party 허용).
- **후보 파일 금지 필드**: `action`·`buy`·`sell`·`order_side`·`trade_eligible` — 파싱 시점 거부. 후보 파일은 매수 신호가 아니라 감시 계약서.
- **원자 쓰기**: 임시파일 → fsync → `os.replace`(정전에도 0x00 없음). 파서는 손상·버전 불일치를 강등하지 않고 raise한다.
- **키 분리**: `KisQuoteOnlyConfig` 에 계좌 필드가 없어 주문 클라이언트를 못 만든다. env 는 `load_env(명시경로)` 만.

## 상태 파일·원장

경로를 **정의**하는 쪽이다(`paths.py`). 스스로 쓰는 곳은 `watchlist.py`(`watchlist_path`)와 `contracts/`의 저장 함수(`save_core_book`·`append_core_fill`·`save_target_set`·`append_ledger_event`)뿐. 4계층 = `../../ARCHITECTURE.md` §6.

## 테스트

`tests/unit/` 평면·모듈명 대응 — `test_candidate_schema.py`·`test_trade_journal.py`·`test_risk_sizer.py`·`test_atomic_json.py`·`test_layer_boundary.py`.

## 알려진 한계

- `contracts/grant_reconstruction.py`·`quant/cross_validation.py` 는 **테스트 외 소비자가 없다**.
- `contracts/candidate_schema.py` docstring은 생산자를 옛 이름으로 적는다(현재 = `observe/orchestration/candidate_writer.py`).
- `paths.py` 는 1,800줄대라 경로는 상단 `__all__` 부터 본다.
