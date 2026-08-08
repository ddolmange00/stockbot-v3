# Session-aware Realtime Quotes and Charts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 종목 선택 시 KR/US 현재 세션 가격과 기준 등락률을 즉시 표시하고, 1·5·15분봉을 프리·정규·애프터·데이/NXT 체결까지 실시간 갱신한다.

**Architecture:** KIS 원본 세션 식별자(`MTYP`, 미국 D/R 구독키, 국내 KRX/NXT TR)를 수집 경계에서 typed session으로 정규화한다. 시세 스냅샷은 기존 필드를 보존하면서 세션별 가격 사전을 추가하고, 차트 봉은 각 체결의 세션을 보존한다. 대시보드는 이 정본만 5초/2초 간격으로 읽으며 가격을 추정하지 않는다.

**Tech Stack:** Python 3.12, KIS REST/WebSocket, atomic JSON state, FastAPI, Lightweight Charts, pytest.

---

### Task 1: 세션 계약과 KIS 파서

**Files:**
- Modify: `us_trade/observe/providers/kis_us_quote_feed.py`
- Modify: `trade/application/quote_poll.py`
- Test: `tests/unit/test_kis_us_quote_feed.py`
- Test: `tests/unit/test_quote_poll.py`

- [ ] `HHDFS76200300` 최신 체결의 `mtyp`을 `PRE/REGULAR/AFTER`로 파싱하고, BAQ/BAY/BAA 데이터는 `DAY`로 구분하는 실패 테스트를 작성한다.
- [ ] 테스트가 현재 세션 타입·세션 가격 필드 부재로 실패하는지 확인한다.
- [ ] 기존 `price/prev_close/change_pct` 호환 필드를 유지하면서 `session_prices`, `session_change_pct`, `regular_close`를 추가한다.
- [ ] 국장 현재가 TR 시장 코드를 `UN`으로 바꾸고 KRX/NXT 통합 시세임을 source에 각인한다.
- [ ] 대상 테스트를 다시 실행해 통과시킨다.

### Task 2: WebSocket 세션 보존과 장외 봉 집계

**Files:**
- Modify: `trade/application/kis_live_chart_stream.py`
- Modify: `trade/application/live_chart_bars.py`
- Test: `tests/unit/test_kis_live_chart_stream.py`
- Test: `tests/unit/test_live_chart_bars.py`

- [ ] 미국 D/R 이중 구독, `MTYP`, 국내 `H0NXCNT0` 파싱 실패 테스트를 작성한다.
- [ ] 현재 코드가 R 구독·NXT TR·장외 체결을 거부해 실패하는지 확인한다.
- [ ] `TradeTick.session`과 봉의 `session`을 추가하고 서버가 식별한 세션만 허용한다.
- [ ] 미국은 D+R, 국장은 KRX+NXT 구독 요청을 생성하고 재연결 때 동일 집합을 원자 교체한다.
- [ ] 중복·역순·주말·부분봉·누적거래량 가드가 그대로 통과하는지 확인한다.

### Task 3: 활성 종목 실시간 주기와 화면

**Files:**
- Modify: `scripts/ops/stock_analysis_worker.py`
- Modify: `dashboard/templates/desk.html`
- Test: `tests/unit/test_stock_analysis_worker_surface.py`
- Test: `tests/unit/test_desk_interactive_chart.py`
- Test: `tests/unit/test_quote_routes.py`

- [ ] 미국 장중인데 한국장이 닫혀 있으면 활성 폴이 60초로 느려지는 회귀 테스트를 작성한다.
- [ ] 활성 종목은 어느 지원 세션이든 7초 REST, 화면은 5초 quote refresh가 되도록 수정한다.
- [ ] 분석 헤더에 현재 세션·현재가·전일 대비와 DAY/PRE/REGULAR/AFTER 또는 KRX/NXT 가격 슬롯을 표시한다.
- [ ] 차트 as-of 문자열이 2초마다 누적되는 버그를 고정 문자열 재렌더로 수정한다.
- [ ] 1·5·15분봉 모두 live 1분봉을 합성하고 마지막 부분봉을 `update()` 경로로 반영한다.

### Task 4: 전체 검증과 운영 반영

**Files:**
- Verify only; no production-order or launchd changes.

- [ ] 변경 대상 단위 테스트와 005930/AAPL 종목 분석 회귀 게이트를 실행한다.
- [ ] `aibrain/CHECKS.md`에서 해당 게이트를 찾아 실행한다.
- [ ] `ruff`와 `git diff --check`를 실행한다.
- [ ] 데스크와 분석 워커만 안전 재기동하고 trade runner가 꺼져 있음을 전후 확인한다.
- [ ] `/api/quotes`, `/api/stock/chart/live`, 실제 화면에서 세션·가격·신선도를 검증한다.

