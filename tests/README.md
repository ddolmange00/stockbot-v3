# tests — 테스트 스위트

오프라인·무네트워크·무주문 테스트만 있다. 실 KIS/Discord/Telegram 호출은 전부 금지이며, 실 `data/` 원장을 건드리면 테스트가 **크게 실패**하도록 autouse 가드가 걸려 있다.

## 구조

| 경로 | 내용 |
|---|---|
| `tests/conftest.py` | 전역 fixture + 실 상태 오염 방지 autouse 가드 |
| `tests/unit/` | 단위 테스트 610개(`test_*.py`) — 패키지 전 계층 |
| `tests/integration/` | 통합 1개 — `test_stock_desk_workflow.py` |
| `tests/fixtures/` | 외부 응답 원본 고정 샘플(HTML/JSON/CSV/XML) |
| `tests/fixtures/kis/` | KIS 응답 고정 샘플(잔고·체결·정정취소 등) |

패키지별 커버리지(해당 패키지를 import 하는 테스트 파일 수): `stockbot.shared` 361 · `stockbot.markets` 190 · `stockbot.strategies` 164 · `stockbot.app` 131 · `stockbot.learning` 103 · `stockbot.analysis` 95 · `stockbot.surface` 82 · `stockbot.scenario` 74 · `stockbot.entry` 69 · `stockbot.position` 62 · `stockbot.market_data` 39 · `stockbot.execution` 36 · `stockbot.risk` 33 · `stockbot.portfolio` 23 · `stockbot.structure` 18 · `stockbot.integrations` 4 · `scripts` 14.

## 실행

설정은 `pyproject.toml` `[tool.pytest.ini_options]` — `testpaths=["tests"]`, `asyncio_mode="auto"`, `addopts="--tb=short -q"`.

```powershell
# 부분 실행 — 짧은 basetemp 필수
.venv\Scripts\python.exe -m pytest tests/unit/test_scenario_queue.py -q --basetemp=C:\Users\ddolm\AppData\Local\Temp\bt1

# 전수(작업 끝에 1회)
.venv\Scripts\python.exe -m pytest tests/ -q

# lint
.venv\Scripts\python.exe -m ruff check stockbot/ tests/ scripts/
```

**basetemp 주의(Windows)**: `--basetemp`를 짧은 경로로 주지 않으면 기본 `%TEMP%` 아래 긴 경로가 MAX_PATH를 넘겨 **권한 오류처럼 보이는 오탐**이 난다. 부분 실행에는 항상 짧은 basetemp를 붙인다.

**시스템 Python 금지**: 반드시 저장소 `.venv`(Windows `.venv\Scripts\python.exe`, macOS/Linux `.venv/bin/python`)를 쓴다.

## conftest 가드·fixture

| 이름 | 종류 | 역할 |
|---|---|---|
| `_guard_real_state_token_cache` | autouse | 실 KIS 토큰 캐시(`data/state/kis_token.*.json`)를 새로 만든 테스트를 이름과 함께 실패시킨다 |
| `_guard_real_surface_snapshot` | autouse | 실 표면 스냅샷 변조 감지(세대 지문 = 크기·mtime_ns·파일 ID) |
| `_guard_repo_root_pollution` | autouse(session) | 저장소 루트에 산출물을 흘리는 테스트 차단 |
| `_guard_real_data_file_locks` | autouse(session) | 실 `data/` 파일 잠금 감지 |
| `_guard_real_us_ledger_and_state_writes` | autouse(session) | 실 `data/us/` 원장·state 쓰기 차단 |
| `_hermetic_kr_trading_calendar` | autouse | KR 거래일 캘린더를 밀폐 고정(시각 의존 제거) |
| `_isolate_kr_daily_source_config` | autouse | KR 일봉 소스 설정 격리 |
| `_isolate_shared_kis_limiters` | autouse | 프로세스 공유 KIS rate limiter 격리 |
| `valid_candidate_doc` / `candidate_json_file` | fixture | candidate.v1 유효 문서 · tmp_path 파일 |
| `discord_env_file` / `trader_paper_env_file` | fixture | tmp_path에 쓰는 테스트 전용 env(실 env 미로딩) |
| `isolated_shared_dir` | fixture | 격리된 공유 디렉터리 |

## 규율

- 모든 파일 I/O는 `tmp_path`를 쓴다. 실 `data/` 경로를 직접 쓰지 않는다.
- 실 env 파일을 로딩하지 않는다. env는 메모리 또는 `tmp_path`에 구성한다.
- 실 KIS API·Discord·Telegram 연결 0.
- 경계 불변식(코어↛discord, 표면↛order-path, dashboard↛order-path, telegram sink↛order-path, 러너 기동은 공식 런처로만)은 `tests/unit/test_process_boundary.py`가 정적 AST로 강제한다 — import 부작용 없이 검사한다.
- 부팅 가드 계약은 `tests/unit/test_env_loader.py`(`TestSurfaceEnvGuard` 포함).

## 알려진 한계

- 통합 테스트는 1개뿐이다(데스크 워크플로). 나머지 끝→끝 검증은 단위 조합과 오프라인 리플레이 하네스(`stockbot/learning/measurement/*_replay.py`)가 담당한다.
- 새벽 KRX/pykrx 응답 가용성처럼 **오프라인 리플레이로 확인 불가한 계열**은 테스트로 닫히지 않는다 — 실가동 관측으로만 확인된다.
