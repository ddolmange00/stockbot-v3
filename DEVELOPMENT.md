# DEVELOPMENT — 실행 도구·환경 참고

공통 작업 방식은 `~/aibrain/main/instructions/PRINCIPLES.md`, 도메인 안전·권위는 `AGENTS.md` 한 곳이 소유한다. 이 파일은 필요한 명령과 플랫폼별 제약을 찾아보는 자료다.

## 1. 구현 자료
현재 작업은 `PLAN.md`와 `aibrain/state/STATUS.md`, 해당 계약은 `STRATEGY.md`·`ARCHITECTURE.md`·`plan/impl/`에서 확인한다. 명세 충돌을 임의로 해소하거나 미구현 계약을 완료로 만들지 않는다. 진행 상태는 STATUS를 직접 읽으며 CLAUDE에 미러하지 않는다.

## 2. 검증 명령 (Windows = `.venv/Scripts/python.exe` · macOS/Linux = `.venv/bin/python` · 시스템 Python 금지)

아래 명령은 실행 도구 참조이며 고정 검수 절차가 아니다. 변경에 필요한 계약·실행 환경만 선택한다. 공통 검수 금지사항은 `PRINCIPLES.md` §4, 제품 합격 기준은 프로젝트 명세가 소유한다.

```bash
.venv/Scripts/python.exe -m pytest tests/unit/test_x.py -q --basetemp=C:\Users\ddolm\AppData\Local\Temp\bt1   # 부분 실행은 짧은 basetemp 필수(MAX_PATH·%TEMP% 권한 오탐)
.venv/Scripts/python.exe -m pytest tests/ -q                                                                 # 전체 회귀가 실제로 필요한 경우의 명령
.venv/Scripts/python.exe -m ruff check stockbot/ tests/ scripts/
python scripts/aibrain/validate_state.py
python scripts/aibrain/sync_claude_cursor.py --check
git diff --check
cd rust && cargo build --workspace && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check   # Rust 계약 crate(S8 A)
cd rust/stock-py && VIRTUAL_ENV=<repo>/.venv maturin develop --release   # stockcore wheel 재설치 — 스냅샷 설치라 stock-domain 변경 뒤 필요(안 하면 conformance 가 옛 바이너리를 본다)
.venv/Scripts/python.exe -m pytest tests/unit/test_stockcore_conformance.py -q --basetemp=C:/Users/ddolm/AppData/Local/Temp/bt2   # schema ↔ stockcore conformance(미설치면 명시 skip)
.venv/Scripts/python.exe -m pytest tests/unit/test_contract_trace.py -q --basetemp=C:/Users/ddolm/AppData/Local/Temp/bt3   # 정본 문장 ↔ 심볼 ↔ golden 추적행렬(계약 완료 선언의 전제)
```

- 실행하지 않은 검증을 통과했다고 쓰지 않는다. 실패는 환경 원인과 코드 원인을 분리해 보고한다.
- 테스트는 실 `data/` 트리를 쓰지 않는다 — `tests/conftest.py` 의 audit hook 가드가 실 트리(KR·US 4계층·knowledge·inbox)의 모든 변경을 `pytest.fail` 로 거부한다. 상태·관측·지식·인박스 경로는 `tmp_path`/settings 로 주입한다(CWD 상대 기본값·settings 미주입 호출이 실 저장소로 떨어진다).
- 문서 의도 · 정적 registry · 테스트 wiring · 실제 runtime composition 을 구분해 보고한다.
- **맥 회귀 러너(`macbookair`, ssh 별칭 `~/.ssh/config`)** — 전체 회귀(cargo workspace·pytest 전수)는 맥에서 돌리고 Windows 는 구현·Windows 전용 골든·서비스만 맡는다. 클론 `~/orca/stockbot-v3`(origin = `win:C:/Users/ddolm/orca/stockbot-v3`, Windows sshd 에서 직접 fetch — push 없음; Windows 기본 셸이 PowerShell 5.1 이라 원격 명령에 `&&` 금지) · 동기화 = Windows 커밋 뒤 맥에서 `git fetch origin && git reset --keep origin/s2a-stockbot` 대신 `git pull --ff-only` · 실행 = `~/orca/stockbot-v3-logs/run.sh <log> <cmd>`(nohup 분리, `PATH`·`PYO3_PYTHON=.venv/bin/python`(3.12.10, 시스템 python3 는 3.9 라 pyo3 abi3-py312 빌드 실패)·`PROTOC=~/.local/bin/protoc`(36.0, Windows winget 과 동일 메이저)·`VIRTUAL_ENV` 고정, 로그 `~/orca/stockbot-v3-logs/<log>.log` 에 `### start/exit`). `marketdata` 는 git 이 아닌 디렉터리라 `~/orca/marketdata` 를 Windows 에서 그대로 복사한다(1MB; `archive_bar_source._import_market_query` 가 `~/orca` 를 sys.path 에 넣는다). Python 환경 = `uv venv --python 3.12` + `uv pip install -e ".[dev]" maturin`(`uv.lock` 은 win32 전용 pin 이라 맥은 lock 미사용 — 릴리스 증거·pip-audit 는 Windows 만) + `maturin develop --release --uv`. **Windows 에만 남는 검증**: `cargo test -p stock-host` 프로세스 골든(named pipe·Task 저장소·프로세스 인벤토리 — 맥에서 컴파일은 되지만 실행은 Windows 전용이라 맥은 `--workspace --exclude stock-host`), Named Pipe·프로세스 골든, Python win32 5파일(`test_atomic_json`·`test_file_lock`·`test_kis_auth`·`test_run_mode`·`test_stock_desk_windows`), parity fixture(Windows CPython 실측 값 — 맥 libm `erf` 1ulp 차 가능), `verify_repo`·ReleaseBundle. 맥 실패는 코드 원인과 플랫폼 원인을 분리한 뒤에만 회귀로 본다.
- **계약 불변식은 코드가 SSOT** [목표, S7·S8 A — 2단: 목표 계약 = `strategies/schema/`(항목 상태 PROPOSED…DEPRECATED, `STRATEGY.md` §3-5 schema-first) · 구현된 계약 = 계약을 선언한 crate 들의 합집합(`rust/stock-domain` + `rust/stock-strategy` …; 각 crate 의 `abi::contract_items()`, `stockcore.contract_items_by_crate()` 가 합침, IMPLEMENTED 이상만 enum) · conformance report 가 둘을 대조 · Python 은 PyO3 type/generated protobuf 만 소비 · `stockbot/shared/contracts/semantic_abi` 는 미구현 예정 자리](Family 8+UNRESOLVED · Candidate 상태 · 데이터 권한 5/계기 2 · ABI 필드 · 자본 범위 = 계좌 · lot owner = 1 · scenario revision 불변 · execution 유일 · 보호 SELL 은 kill 밖)를 enum/dataclass 로 두고 import-time 가드로 검사하며 `STRATEGY.md`·`ARCHITECTURE.md` 의 계약 표는 schema 에서 생성한다. 산문 grep 린터는 보조. **문서↔코드 참조 테스트**: 루트 문서의 `[코드]` 태그가 가리키는 심볼·경로가 저장소에 실재하는지 `tests/unit/test_doc_code_refs.py` 가 검사(태그를 검증 가능한 주장으로).

- **도구 확정(IN-0011 · 대표님 승인 2026-09-20, `ARCHITECTURE.md` §2-b)**: Rust = cargo(`rust/rust-toolchain.toml` 1.97.1·`Cargo.lock` 커밋)·maturin 1.15, Python = uv 0.12 + `.venv`, UI = pnpm. Rust 검증 명령은 위 블록(S8 A 배선 완료). PyO3 parity fixture 는 S8 B 에서 추가.

## 3. 문서·전략 변경
열린 작업은 PLAN, 매매 의미는 STRATEGY, 구조는 ARCHITECTURE, 진행은 STATUS, 완료 이력은 CHANGELOG가 소유한다. 전략 변경은 의미 일치·홀드아웃·비용·사전등록 계약을 보존한다. 모델 계획 감사/코드 감사의 고정 횟수를 추가하지 않는다.
