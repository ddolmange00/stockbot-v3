# 데스크 시장 데이터 완결 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 데스크 단독 실행만으로 KR·US 최신 시장 데이터, 수급·공매도·US 후보·13F 기관보유·1/5/15분봉이 동일한 정본 경로에서 자동 갱신되고 화면까지 소비되게 한다.

**Architecture:** 트레이드 러너와 데스크 워커가 각자 복제한 pre-refresh 로직을 `trade.application`의 주문 불능 시장 데이터 서비스로 통합한다. `quote_poll`은 고빈도 현재가 SSOT로 유지하되 표면 조립 시 watchlist/scenario 마크에 명시적으로 overlay하고, EOD/분기 배치는 durable artifact와 manifest를 남긴다. KR·US 분봉은 1분 원천을 한 번 수집해 1/5/15분 ChartSeries로 영속하고 WS 부분봉과 동일한 epoch 키로 병합한다.

**Tech Stack:** Python 3.11, FastAPI, KIS quote-only REST/WebSocket, SEC 13F bulk TSV, pytest, vanilla JavaScript, Lightweight Charts.

**Safety boundary:** 실주문·잔고 API·자동매매 러너 기동·env 변경·launchd·commit/push는 수행하지 않는다. 모든 외부 호출은 기존 quote-only 또는 공개 데이터 client만 사용한다.

---

### Task 1: 시장 데이터 pre-refresh 진입점 통합

**Files:**
- Create: `trade/application/refresh_desk_market_data.py`
- Modify: `scripts/ops/stock_analysis_worker.py`
- Modify: `trade/infra/runner.py`
- Test: `tests/unit/test_refresh_desk_market_data.py`
- Test: `tests/unit/test_stock_analysis_worker_surface.py`

- [x] `refresh_desk_market_data(settings, *, earnings_symbols, now)`가 미국 일일 브리핑, KR 실적 캘린더, KR 지수 캐시·레짐을 동일 순서로 호출한다는 실패 테스트를 작성한다.
- [x] 테스트가 함수 부재 또는 호출 누락으로 실패하는지 확인한다.
- [x] 기존 두 진입점의 pre-refresh를 새 서비스로 이동하고 러너·워커가 같은 함수를 호출하게 한다.
- [x] 같은 거래일 캐시와 fail-soft 영수증을 유지하고 관련 테스트를 통과시킨다.

### Task 2: quote_poll 표면 overlay

**Files:**
- Modify: `trade/infra/surface_export.py`
- Test: `tests/unit/test_surface_export.py`
- Test: `dashboard/progress_reader.py`

- [x] `quote_poll.v1`의 신선한 market+symbol 행이 watchlist와 watching/entered scenario의 `current_price`, `current_price_asof`, `price_basis`를 덮고 stale 행은 덮지 않는 실패 테스트를 작성한다.
- [x] 현재 surface가 `watch_marks`만 읽어 테스트가 실패하는지 확인한다.
- [x] `read_quotes(resolve_state_dir(settings))`를 export 1회당 한 번만 읽고 기존 mark 조립기에 주입한다.
- [x] fixture와 실제 quote poll→surface→API 경로에서 신선한 mark 소비를 검증한다.

### Task 3: KR 시장·업종 수급과 공매도

**Files:**
- Modify: `trade/application/refresh_desk_market_data.py`
- Modify: `trade/observe/market_context/market_context_builder.py`
- Modify: `scripts/run_eod_sector_flow.py`
- Modify: `scripts/analyze_stock.py`
- Test: `tests/unit/test_market_context_builder.py`
- Test: `tests/unit/test_sector_flow.py`
- Test: `tests/unit/test_produce_kr_company_analysis.py`

- [x] KIS board flow provider가 `flow_asof_session`·`flow_source`와 함께 market context에 들어가는 실패 테스트를 작성한다.
- [x] 종목별 KIS 투자자 순매수를 섹터로 집계한 durable snapshot이 데스크 별도 EOD daemon에서 생성되는 실패 테스트를 작성한다.
- [x] `KrxShortInterestProvider`가 검색 분석 경로에 주입돼 `short_interest`가 생성되는 실패 테스트를 작성한다.
- [x] provider 호출 실패와 정상 무자료를 구분하고, KRX T+6·10일 stale 규칙 및 `005930` 기존 PBR/재무를 회귀 검증한다.

### Task 4: US 자동 스캔

**Files:**
- Modify: `scripts/ops/stock_analysis_worker.py`
- Modify: `us_trade/infra/us_scan_runner.py`
- Modify: `us_trade/observe/us_candidate_writer.py`
- Test: `tests/unit/test_stock_analysis_worker_surface.py`
- Test: `tests/unit/test_candidate_writer.py`
- Test: `tests/unit/test_us_scan.py`

- [x] ET 거래일·세션별 1회, 유효 산출물 재사용, 완료 마커 중복 방지, 주문 capability 0을 검증하는 실패 테스트를 작성한다.
- [x] PRE/AFTER/CLOSED catch-up 슬롯에서 워커가 별도 daemon으로 기존 US scan CLI를 호출하게 한다.
- [x] CLOSE 후보 만료를 다음 NYSE 거래일 20:00 ET로 고정하고 주말·휴일 및 만료된 done-marker 복구를 검증한다.
- [x] 후보 파일이 `/api/us/scan` 소비 경로에 자동 생성되고 실패 시 기존 후보를 보존하는지 검증한다.

### Task 5: SEC 13F 전종목 인덱스

**Files:**
- Modify: `us_trade/observe/providers/sec_13f.py`
- Modify: `scripts/ingest_sec_13f.py`
- Modify: `trade/application/produce_us_company_analysis.py`
- Test: `tests/unit/test_sec_13f.py`

- [x] 공식 bulk ZIP 전체를 한 번 순회해 CUSIP별 기관 보유 집계와 manifest를 atomic하게 만드는 실패 테스트를 작성한다.
- [x] amendment 재생, PUT/CALL 제외, SH 단위, malformed/as-filed 품질 경고, 동일 ZIP 무변경 재빌드 skip을 검증한다.
- [x] NASDAQ master·SEC structured filing에서 검증된 CUSIP→ticker 연결만 symbol index에 기록하고 모호한 매핑은 제외한다.
- [x] US producer가 per-symbol 캐시 대신 전종목 index를 읽고 AAPL 외 대표 fixture에서도 기관보유를 투영하는지 검증한다.

### Task 6: KR·US 1분·5분 과거봉 백필

**Files:**
- Modify: `trade/shared/contracts/chart_series.py`
- Modify: `trade/application/produce_kr_company_analysis.py`
- Modify: `trade/application/produce_us_company_analysis.py`
- Modify: `dashboard/stock_chart_reader.py`
- Modify: `dashboard/templates/desk.html`
- Test: `tests/unit/test_chart_series.py`
- Test: `tests/unit/test_stock_chart_reader.py`
- Test: `tests/unit/test_desk_interactive_chart.py`

- [x] 같은 1분 원천에서 1m·5m·15m ChartSeries 세 개가 독립 revision으로 영속되는 실패 테스트를 작성한다.
- [x] API가 interval별 exact revision을 반환하고 DST/KST timezone-aware epoch가 WS 봉과 중복 없이 병합되는 실패 테스트를 작성한다.
- [x] 화면이 1m/5m에서도 저장 과거봉을 base로 사용하고 WS 부분봉만 update하는지 검증한다.

### Task 7: 종결 검증

**Files:**
- Modify: `flow_V2/PLAN.md`
- Modify: 관련 `flow_V2/*/README.md`
- Modify: `aibrain/state/STATUS.md`

- [x] 축별 단위·통합 테스트와 실제 `005930`·AAPL 산출물 무회귀를 검증한다.
- [x] `aibrain/CHECKS.md` 해당 게이트, Ruff, JS parse, `git diff --check`를 실행한다.
- [x] 데스크·분석 워커만 재기동하고 자동매매 러너가 꺼져 있음을 재확인한다.
- [x] `005930`과 AAPL의 실제 분석, `/api/surface`, `/api/us/scan`, 1m/5m/15m 차트를 실데이터로 검증한다.
- [x] 각 요구사항의 producer artifact, API consumer, 화면 DOM을 하나씩 대조한 뒤 완료 판정한다.
