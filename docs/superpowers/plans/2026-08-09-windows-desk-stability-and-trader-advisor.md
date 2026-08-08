# Windows STOCK DESK Stability and Trader Advisor Implementation Plan

> **For agentic workers:** 이 계획은 `/executing-plans`(이 데크)로 태스크 단위 실행한다. Steps use checkbox (`- [ ]`) syntax for tracking. 구현 주체는 lead — 기계적 반복 작업만 `coder` 위임(AGENTS §3·PIPELINE 구현행), 서브에이전트는 탐색·검증·병렬 기계작업만.

**Goal:** Windows 노트북에서 STOCK DESK가 화면 안 중앙에 안정적으로 열리고, 저장된 전체 관측 축과 기존 전략·시나리오 계약을 읽는 `ADVISORY_ONLY` 트레이더 브리핑을 명시적 버튼으로 제공한다.

**Architecture:** Windows 셸은 기존 `stock_desk.py --ensure` 경로만 사용하고 UTF-8 자식 프로토콜·Windows atomic replace 재시도·GUI 실패 로그로 기동 실패를 가시화한다. 트레이더 조언은 `surface_snapshot.v1`을 작은 사실 시트로 투영한 뒤, `STRATEGY_CATALOG`와 이미 생성된 `trading_scenario_views/scenarios`의 ID만 선택하도록 검증한다. LLM 산출은 어떤 state/ledger/scenario queue/order 경로에도 쓰지 않고 별도 파생 캐시와 Desk API/UI만 소비한다.

**Tech Stack:** Python 3.12 Windows venv, pywebview 6.2.1/WebView2, FastAPI, Ollama `qwen2.5:14b`, PyInstaller, pytest, ruff.

## Global Constraints

- 자동매매 runner는 시작하지 않으며 `/api/control`의 `runner_alive=false`를 유지한다.
- LLM은 기존 `strategy_id/playbook/scenario_id`만 인용하고 새 전략·좌표·주문을 만들지 않는다.
- 기존 dirty worktree와 `data/` 원장은 보존한다. 테스트 probe는 `tmp_path` 또는 read-only API를 사용한다.
- 새로고침은 `/api/surface` 등 저장 산출물 조회만 수행하며 LLM 호출을 묶지 않는다.
- 완료 증거는 영향 pytest, ruff, `git diff --check`, EXE 창 좌표, HTTP 200, runner OFF, 새 로그 오류 0건이다.

---

### Task 1: Windows 셸과 파일 쓰기 실패 재발 방지

**Files:**
- Modify: `trade/shared/utils/atomic_json.py`
- Modify: `desktop/stock_desk_windows.py`
- Modify: `tests/unit/test_atomic_json.py`
- Modify: `tests/unit/test_stock_desk_windows.py`

**Interfaces:**
- Consumes: `process_probe.run_without_console`, `process_probe.configure_utf8_stdio`, pywebview screen frame.
- Produces: `desktop/stock_desk_shell.log`의 실패 기록, Windows `PermissionError` 한정 atomic replace 재시도, 화면 작업영역 안 중앙 좌표.

- [x] **Step 1: Windows replace 재시도 실패 테스트 작성**

  `os.replace`를 두 번 `PermissionError`로 실패시킨 뒤 성공시키고, 정확히 3회 호출·최종 JSON·임시 파일 0개를 단언한다. Windows가 아닌 테스트 호스트에서도 분기 검증이 가능하도록 모듈의 플랫폼 판정 seam을 사용한다.

- [x] **Step 2: atomic 테스트 실패 확인**

  Run: `.\.venv\Scripts\python.exe -m pytest tests\unit\test_atomic_json.py -q`

- [x] **Step 3: transient permission만 제한 재시도**

  `write_json`은 `PermissionError`만 지수 백오프로 최대 6회 재시도하고, 다른 `OSError`는 즉시 `AtomicWriteError`로 올리며, 모든 실패에서 sibling `.tmp`를 제거한다.

- [x] **Step 4: GUI 최상위 실패 로그 테스트와 구현**

  `run_entrypoint(main_fn)`을 추가해 frozen/windowed 환경에서도 traceback을 UTF-8로 `data/observe/stock_desk_shell.log`에 append하고 비정상 종료코드를 반환하게 한다. 정상 `main_fn`은 로그를 쓰지 않는다.

- [x] **Step 5: 영향 테스트 통과**

  Run: `.\.venv\Scripts\python.exe -m pytest tests\unit\test_atomic_json.py tests\unit\test_stock_desk_windows.py tests\unit\test_stock_desk_launcher.py -q`
  Expected: all pass.

### Task 2: 데이터 갱신과 로컬 LLM 작업 분리 검증

**Files:**
- Modify: `scripts/ops/stock_analysis_worker.py`
- Modify: `trade/shared/utils/process_probe.py`
- Modify: `tests/unit/test_stock_analysis_worker_surface.py`
- Modify: `tests/unit/test_portfolio_admission_jobs.py`

**Interfaces:**
- Consumes: durable analysis job store, surface exporter, independent interpretation cache.
- Produces: UTF-8 child process protocol, idle job queue의 child spawn 0, 브리핑·수급·KR/US scan의 독립 daemon 경로.

- [x] **Step 1: 모든 captured child 호출이 공용 UTF-8 helper를 쓰는지 고정**

  `stock_analysis_worker.py`의 `subprocess.run(... capture_output=True, text=True)` 호출을 `run_without_console`로 통일하고 테스트가 helper 호출을 가로채게 한다.

- [x] **Step 2: idle queue와 각 daemon의 독립성 테스트**

  PENDING 분석 job 0건이면 새 Python interpreter를 띄우지 않고, interpretation·sector flow·KR scan·US scan 시작 함수가 서로 다른 daemon thread를 소유함을 단언한다.

- [x] **Step 3: 영향 테스트 통과**

  Run: `.\.venv\Scripts\python.exe -m pytest tests\unit\test_stock_analysis_worker_surface.py tests\unit\test_portfolio_admission_jobs.py -q`
  Expected: all pass and real process spawn 0.

### Task 3: 기존 전략만 고르는 읽기 전용 Desk Trader Advisor

**Files:**
- Create: `trade/application/desk_trader_advisor.py`
- Create: `tests/unit/test_desk_trader_advisor.py`
- Modify: `dashboard/app.py`
- Modify: `tests/unit/test_dashboard_routes.py`

**Interfaces:**
- Consumes: `surface_snapshot.v1` dict, `STRATEGY_CATALOG`, Ollama chat endpoint, optional injected `generate_fn`.
- Produces: `build_trader_fact_sheet(snapshot) -> TraderFactSheet`, `generate_trader_advice(snapshot, state_dir, model=None, force=False, generate_fn=None) -> tuple[dict, bool]`, `POST /api/desk/trader-advice`.

- [x] **Step 1: 사실 시트와 ID 폐쇄 테스트 작성**

  fixture는 시장 해석·섹터/수급·후보·분석·보유·지원 시나리오를 포함한다. 사실 시트가 각 건강도와 source snapshot ID를 보존하고, 허용 전략·시나리오 집합을 정확히 산출하는지 단언한다.

- [x] **Step 2: 출력 검증 테스트 작성**

  허용되지 않은 `strategy_id`, `playbook`, `scenario_id`가 하나라도 있으면 응답을 거부한다. 유효 출력은 `execution_authority="ADVISORY_ONLY"`, `order_calls=0`으로 고정하며, 지원 시나리오가 0건이면 LLM을 부르지 않고 `WAIT/NO_SUPPORTED_SCENARIO`를 반환한다.

- [x] **Step 3: 최소 구현**

  원시 700KB snapshot을 보내지 않고 top 후보·지원 시나리오·보유·시장 축·section health를 bounded JSON으로 투영한다. 모델은 `POSITION_ADVISOR_MODEL > INTERPRETATION_MODEL > _DEFAULT_MODEL` 순서를 재사용하고, snapshot/prompt/model 지문 캐시를 별도 파생 파일에 저장한다.

- [x] **Step 4: Dashboard API 배선**

  `create_app(..., trader_advice_fn=None)` 주입점을 추가하고 `surface.state()`를 한 번 읽어 generator에 전달한다. 실패는 빈 성공으로 바꾸지 않고 원인 포함 502, 계약 위반은 400으로 반환한다.

- [x] **Step 5: 모듈 경계 검사**

  Run: `rg -n "trade\.(execute|risk)|submit_order|scenario_queue" trade\application\desk_trader_advisor.py`
  Expected: no matches except explicit safety docstring assertions in tests.

### Task 4: AI 두뇌 화면의 명시적 트레이더 브리핑 버튼

**Files:**
- Modify: `dashboard/templates/desk.html`
- Modify: `tests/unit/test_dashboard_routes.py`

**Interfaces:**
- Consumes: `POST /api/desk/trader-advice`.
- Produces: AI 두뇌의 요청 버튼, WAIT/관찰/회피·지원 시나리오 ID·리스크·데이터 결손 표시.

- [x] **Step 1: UI 계약 테스트 작성**

  `/desk` HTML에 endpoint, 명시적 버튼, `ADVISORY_ONLY`, 새로고침과 분리된 handler가 존재하고 `reloadBtn` handler에는 trader endpoint가 없음을 단언한다.

- [x] **Step 2: 버튼과 결과 카드 구현**

  `requestTraderAdvice(force)`만 POST를 수행한다. 일반 `refreshSnap()`은 기존 snapshot GET만 유지한다. 결과는 model/cache/elapsed, 시장 판정, ranked scenario reference, 반대증거, 결손을 표시한다.

- [x] **Step 3: Dashboard 영향 테스트 통과**

  Run: `.\.venv\Scripts\python.exe -m pytest tests\unit\test_dashboard_routes.py -q`
  Expected: all pass.

### Task 5: 빌드와 실제 Windows 인수

**Files:**
- Rebuild: `desktop/dist/STOCK-DESK.exe`
- Verify: `data/observe/stock_desk_server.log`, `data/observe/stock_analysis_worker.log`, `data/observe/stock_desk_shell.log`

**Interfaces:**
- Consumes: completed source and existing local env.
- Produces: current source보다 최신인 signed-by-build artifact and runtime evidence.

- [x] **Step 1: 정적·영향 검증**

  Run: `.\.venv\Scripts\python.exe -m pytest tests\unit\test_atomic_json.py tests\unit\test_stock_desk_windows.py tests\unit\test_stock_desk_launcher.py tests\unit\test_stock_analysis_worker_surface.py tests\unit\test_portfolio_admission_jobs.py tests\unit\test_desk_trader_advisor.py tests\unit\test_dashboard_routes.py -q`

  Run: `.\.venv\Scripts\python.exe -m ruff check desktop\stock_desk_windows.py trade\shared\utils\atomic_json.py trade\shared\utils\process_probe.py scripts\ops\stock_analysis_worker.py trade\application\desk_trader_advisor.py dashboard\app.py tests\unit\test_atomic_json.py tests\unit\test_stock_desk_windows.py tests\unit\test_desk_trader_advisor.py`

- [x] **Step 2: EXE 재빌드**

  Run: `.\desktop\Build-StockDesk.ps1 -Clean`
  Expected: `desktop/dist/STOCK-DESK.exe` mtime is newer than bundled source files.

- [x] **Step 3: 실제 창·백엔드·안전 경계 검증**

  EXE를 한 번 실행해 main window rectangle이 `SystemParameters.WorkArea` 안에 있고 중앙 오차가 24px 이내인지 확인한다. `/desk`, `/api/ops`, `/api/surface`, `/api/control`은 200이고 `runner_alive=false`, `trade.infra.runner` 프로세스 0건이어야 한다.

- [x] **Step 4: 재발 감사**

  기동 이후 새 로그 구간에서 `UnicodeEncodeError`, `UnicodeDecodeError`, `AtomicWriteError`, traceback이 0건인지 확인한다. Run: `git diff --check`.
