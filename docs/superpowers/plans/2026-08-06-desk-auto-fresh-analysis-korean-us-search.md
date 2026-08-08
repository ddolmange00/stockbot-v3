# 데스크 자동 최신 분석 및 미장 한글 검색 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 앱 기동 시 시장 스냅샷이 자동 갱신되고, 종목 선택 시 항상 그 선택에서 발행한 최신 분석 결과를 기다리며, KIS 공식 미국 종목 한글명으로 NASDAQ 포함 미국 전체 유니버스를 검색한다.

**Architecture:** 네트워크 호출은 기존 자격증명 워커에만 두고 데스크는 저장된 스냅샷과 요청 마커만 소비한다. 미국 검색 마스터는 NASDAQ Symbol Directory의 상장 범위를 정본으로 유지하면서 KIS 공개 해외종목 마스터의 한글명을 심볼 기준으로 보강한다. 분석 UI는 기존 결과를 계속 표시하되 새 `request_id`의 terminal receipt를 확인한 뒤 해당 revision으로 다시 렌더한다.

**Tech Stack:** Python 3.11, FastAPI, vanilla JavaScript, pytest, KIS 공개 해외종목 마스터, NASDAQ Symbol Directory

---

### Task 1: KIS 미국 한글 종목명 공급자

**Files:**
- Create: `us_trade/observe/providers/kis_us_symbol_master.py`
- Modify: `us_trade/observe/providers/nasdaq_universe.py`
- Test: `tests/unit/test_kis_us_symbol_master.py`
- Test: `tests/unit/test_nasdaq_universe.py`

- [x] **Step 1: 실패 테스트 작성**

  CP949 탭 구분 원문에서 첫 행을 잃지 않고 `Security type=2` 종목의 `symbol/name_ko/name_en`을 파싱하는 테스트와, ZIP 내부 예상 파일만 읽는 테스트를 작성한다. AAPL=애플, TSLA=테슬라, NVDA=엔비디아 픽스처를 포함한다.

- [x] **Step 2: RED 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_kis_us_symbol_master.py -q`

  Expected: 모듈이 아직 없어 collection 또는 import 단계에서 FAIL.

- [x] **Step 3: 최소 구현**

  `nas/nys/ams` 고정 URL만 허용하고, 응답 크기 제한·ZIP 멤버명 검증·CP949 decode·24열 검증·주식(type 2) 필터를 수행한다. TLS 검증을 끄지 않고 HTTP 함수는 테스트에서 주입 가능하게 만든다.

- [x] **Step 4: NASDAQ 정본에 한글명 결합**

  `refresh_us_universe_master()`가 기존 영문 상장 범위를 바꾸지 않고 KIS 심볼 맵을 left join하여 `name_ko`, `name_en`과 커버리지 카운트를 저장하게 한다. 한글 보강 메타가 없는 당일 v1 파일은 no-op 하지 않고 한 번 재생성한다.

- [x] **Step 5: GREEN 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_kis_us_symbol_master.py tests/unit/test_nasdaq_universe.py -q`

  Expected: PASS.

### Task 2: 한글명 검색 및 표시

**Files:**
- Modify: `dashboard/universe_reader.py`
- Modify: `dashboard/templates/desk.html`
- Test: `tests/unit/test_dashboard_routes.py`

- [x] **Step 1: 실패 테스트 작성**

  미국 마스터의 `name_ko=애플`, `name=Apple Inc.`를 적재하고 `애플`, `Apple`, `AAPL`이 모두 같은 US 결과를 반환하며 화면에는 한글명과 영문명이 함께 보이는 계약을 작성한다.

- [x] **Step 2: RED 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_dashboard_routes.py -k 'universe and korean' -q`

  Expected: `애플` 검색 결과가 없어 FAIL.

- [x] **Step 3: 검색 인덱스 구현**

  `UniverseReader`가 `name_ko`, `name_en`, 기존 `name`을 모두 검색 대상으로 삼고, 한글명이 있으면 표시명으로 사용하되 영문명을 별도 필드로 보존한다. 검색 랭킹은 정확 티커 우선 규칙을 유지한다.

- [x] **Step 4: 화면 문구 및 결과 행 구현**

  입력 예시에 `애플, 테슬라, 엔비디아`를 추가하고 미국 결과에 한글명과 영문명을 함께 표시한다.

- [x] **Step 5: GREEN 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_dashboard_routes.py -k universe -q`

  Expected: PASS.

### Task 3: 선택 즉시 최신 분석 및 정확한 작업 폴링

**Files:**
- Modify: `dashboard/templates/desk.html`
- Test: `tests/unit/test_desk_interactive_chart.py`

- [x] **Step 1: 실패 테스트 작성**

  기존 분석이 있어도 일반 `openAnalysis(code)`가 새 분석을 요청하고, 폴러가 단순히 과거 `findAnalysis(code)` 존재 여부가 아니라 POST 응답의 정확한 `request_id`와 `SUCCEEDED/FAILED` 상태를 확인하는 정적 계약 테스트를 작성한다.

- [x] **Step 2: RED 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_desk_interactive_chart.py -q`

  Expected: 기존 `if(!an)` 및 request-id 없는 폴링 때문에 FAIL.

- [x] **Step 3: UI 구현**

  기존 리포트는 유지한 채 `최신 데이터 갱신 중` 상태를 표시하고 새 요청을 자동 발행한다. `pollAnalysis(code, requestId, tries)`는 `SNAP.analysis_jobs.items`에서 정확한 job을 찾고, `SUCCEEDED`일 때만 자동 요청을 생략하는 render-only 경로로 다시 그리며 `FAILED` 원인을 노출한다.

- [x] **Step 4: GREEN 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_desk_interactive_chart.py tests/unit/test_dashboard_routes.py -q`

  Expected: PASS.

### Task 4: 앱 기동 자동 최신화 계약과 운영 검증

**Files:**
- Modify: `scripts/ops/stock_analysis_worker.py`
- Test: `tests/unit/test_stock_analysis_worker_surface.py`

- [x] **Step 1: 실패 테스트 작성**

  워커 시작 직후 별도 버튼 없이 네트워크 보강 스냅샷을 한 번 수행하고, 이후 주기 갱신을 계속하는 계약을 테스트한다.

- [x] **Step 2: RED 또는 기존 계약 확인**

  Run: `.venv/bin/python -m pytest tests/unit/test_stock_analysis_worker_surface.py -q`

  Expected: 기존 동작이 계약을 이미 충족하면 PASS하고 불필요한 코드 변경은 하지 않는다. 미충족이면 FAIL을 유지한 채 구현한다.

- [x] **Step 3: 필요한 최소 구현**

  기존 즉시 갱신이 입증되면 회귀 테스트만 강화한다. 미충족이면 최초 주기 전에 `_refresh_snapshot()`을 호출하되 자동매매 러너와 외부 주문은 기동하지 않는다.

- [x] **Step 4: 전체 회귀와 실데이터 검증**

  Run: `.venv/bin/python -m pytest tests/unit/test_kis_us_symbol_master.py tests/unit/test_nasdaq_universe.py tests/unit/test_dashboard_routes.py tests/unit/test_desk_interactive_chart.py tests/unit/test_stock_analysis_worker_surface.py -q`

  Run: `.venv/bin/python -m ruff check us_trade/observe/providers/kis_us_symbol_master.py us_trade/observe/providers/nasdaq_universe.py dashboard/universe_reader.py tests/unit/test_kis_us_symbol_master.py tests/unit/test_nasdaq_universe.py tests/unit/test_desk_interactive_chart.py`

  Run: `git diff --check`

  Expected: 모두 PASS. 이후 워커를 안전 재기동하고 `애플/테슬라/엔비디아` 검색, 새 `request_id` 성공, 최신 surface 시각을 실측한다.

  저장소 계약상 대표님 승인 없는 commit/push는 수행하지 않는다.
