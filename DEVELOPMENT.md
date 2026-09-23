# DEVELOPMENT — 작업 규칙 · 검증 · 문서 규칙

> 공통 원칙은 `~/aibrain/main/instructions/PRINCIPLES.md`(전역) → `AGENTS.md`(프로젝트) → `.claude/rules/*.md` 순으로 상속한다.
> 이 파일은 그 위에 **이 저장소에서 손으로 실행하는 것**만 적는다.

## 1. 시작

```bash
git status --short && git log --oneline -3
```
1. `aibrain/state/STATUS.md` 커서와 `PLAN.md` 열린 항목을 읽는다.
2. 건드릴 패키지의 `README.md` 와 실제 코드를 대조한다. 문서≠코드면 코드가 사실이고 문서를 고친다.
3. 작업 트리의 기존 미커밋 변경은 다른 작업자 소유로 보고 보존한다.
4. 현재 사다리 단계의 plan/impl/IMP-*.md를 읽고 입력·출력·owner·invariant·acceptance·금지 6개를 작업 시작 전에 적는다.
5. plan/impl/의 예시와 다른 구조로 구현해야 하면 코드부터 바꾸지 말고 SPEC_CONFLICT를 보고한다. 성능 최적화도 의미를 바꾸면 동일하다.
6. accepted [100] 경로에 TODO/placeholder/default-on-error를 남기지 않는다. 미구현이면 NOT_RUN/NOT_IMPLEMENTED로 남기고 완료 처리 금지.

## 2. 검증 명령 (Windows = `.venv/Scripts/python.exe` · macOS/Linux = `.venv/bin/python` · 시스템 Python 금지)

| 변경 분류 | 필수 |
|---|---|
| 문서만 | 링크·삭제 참조 0 검색(`rg -n "<지운 경로>"`)·`git diff --check` · **read-after-write**(편집 직후 디스크를 다시 읽어 신형 문구 실재 확인) · **폐기 문구 grep**(`1:1:1`·`symbol+thesis`·`HARD 6종`·`7:3`·`합산 NAV`·`단일 장부` 등 구형 계약이 `ARCHITECTURE`·`STRATEGY`·`PLAN` 세 곳 어디에도 0건) · 같은 개념의 **교차 문서 대조** 뒤에만 "반영 완료". 반영 완료 선언에는 grep 출력 첨부 · 미커밋 상태면 "작업 트리 반영, HEAD 미반영" 이라고 쓴다 |
| 일반 로직 | 영향 pytest + ruff + import 검사 |
| 신호·측정·학습 | 위 + look-ahead·NaN·비용·표본·provenance 점검 + `quant-reviewer` |
| 주문·리스크·kill·복구 | 위 + `safety-auditor` + 적대 검수 |
| 전략 규칙·임계·사이징 | `STRATEGY.md` 개정 = 전략 연구 5단 절차(§4) |
| Live 점화 | 게이트 전부 + 대표님 승인 + rollback 증거 |
| post-100 변경(IN-0050) | 분류 = STRATEGY / TIER-B EXTENSION / HOTFIX / PLATFORM REVISION + change gate(change_reason·affected checks·migration·rollback·evidence invalidation). hotfix 도 targeted test + live-dry 없이 promote 금지 |

```bash
.venv/Scripts/python.exe -m pytest tests/unit/test_x.py -q --basetemp=C:\Users\ddolm\AppData\Local\Temp\bt1   # 부분 실행은 짧은 basetemp 필수(MAX_PATH·%TEMP% 권한 오탐)
.venv/Scripts/python.exe -m pytest tests/ -q                                                                 # 전수(작업 끝에 1회)
.venv/Scripts/python.exe -m ruff check stockbot/ tests/ scripts/
python scripts/aibrain/validate_state.py
python scripts/aibrain/sync_claude_cursor.py --check
git diff --check
cd rust && cargo build --workspace && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check   # Rust 계약 crate(S8 A)
cd rust/stock-py && VIRTUAL_ENV=<repo>/.venv maturin develop --release   # stockcore wheel 재설치 — 스냅샷 설치라 stock-domain 변경 뒤 반드시(안 하면 conformance 가 옛 바이너리를 본다)
.venv/Scripts/python.exe -m pytest tests/unit/test_stockcore_conformance.py -q --basetemp=C:/Users/ddolm/AppData/Local/Temp/bt2   # schema ↔ stockcore conformance(미설치면 명시 skip)
.venv/Scripts/python.exe -m pytest tests/unit/test_contract_trace.py -q --basetemp=C:/Users/ddolm/AppData/Local/Temp/bt3   # 정본 문장 ↔ 심볼 ↔ golden 추적행렬(계약 완료 선언의 전제)
```

- 실행하지 않은 검증을 통과했다고 쓰지 않는다. 실패는 환경 원인과 코드 원인을 분리해 보고한다.
- 테스트는 실 `data/` 트리를 쓰지 않는다 — `tests/conftest.py` 의 audit hook 가드가 실 트리(KR·US 4계층·knowledge·inbox)의 모든 변경을 `pytest.fail` 로 거부한다. 상태·관측·지식·인박스 경로는 `tmp_path`/settings 로 주입한다(CWD 상대 기본값·settings 미주입 호출이 실 저장소로 떨어진다).
- 문서 의도 · 정적 registry · 테스트 wiring · 실제 runtime composition 을 구분해 보고한다.
- **맥 회귀 러너(`macbookair`, ssh 별칭 `~/.ssh/config`)** — 전체 회귀(cargo workspace·pytest 전수)는 맥에서 돌리고 Windows 는 구현·Windows 전용 골든·서비스만 맡는다. 클론 `~/orca/stockbot-v3`(origin = `win:C:/Users/ddolm/orca/stockbot-v3`, Windows sshd 에서 직접 fetch — push 없음; Windows 기본 셸이 PowerShell 5.1 이라 원격 명령에 `&&` 금지) · 동기화 = Windows 커밋 뒤 맥에서 `git fetch origin && git reset --keep origin/s2a-stockbot` 대신 `git pull --ff-only` · 실행 = `~/orca/stockbot-v3-logs/run.sh <log> <cmd>`(nohup 분리, `PATH`·`PYO3_PYTHON=.venv/bin/python`(3.12.10, 시스템 python3 는 3.9 라 pyo3 abi3-py312 빌드 실패)·`PROTOC=~/.local/bin/protoc`(36.0, Windows winget 과 동일 메이저)·`VIRTUAL_ENV` 고정, 로그 `~/orca/stockbot-v3-logs/<log>.log` 에 `### start/exit`). `marketdata` 는 git 이 아닌 디렉터리라 `~/orca/marketdata` 를 Windows 에서 그대로 복사한다(1MB; `archive_bar_source._import_market_query` 가 `~/orca` 를 sys.path 에 넣는다). Python 환경 = `uv venv --python 3.12` + `uv pip install -e ".[dev]" maturin`(`uv.lock` 은 win32 전용 pin 이라 맥은 lock 미사용 — 릴리스 증거·pip-audit 는 Windows 만) + `maturin develop --release --uv`. **Windows 에만 남는 검증**: `cargo test -p stock-host` 프로세스 골든(named pipe·Task 저장소·프로세스 인벤토리 — 맥에서 컴파일은 되지만 실행은 Windows 전용이라 맥은 `--workspace --exclude stock-host`), Named Pipe·프로세스 골든, Python win32 5파일(`test_atomic_json`·`test_file_lock`·`test_kis_auth`·`test_run_mode`·`test_stock_desk_windows`), parity fixture(Windows CPython 실측 값 — 맥 libm `erf` 1ulp 차 가능), `verify_repo`·ReleaseBundle. 맥 실패는 코드 원인과 플랫폼 원인을 분리한 뒤에만 회귀로 본다.
- **계약 불변식은 코드가 SSOT** [목표, S7·S8 A — 2단: 목표 계약 = `strategies/schema/`(항목 상태 PROPOSED…DEPRECATED, `STRATEGY.md` §3-5 schema-first) · 구현된 계약 = 계약을 선언한 crate 들의 합집합(`rust/stock-domain` + `rust/stock-strategy` …; 각 crate 의 `abi::contract_items()`, `stockcore.contract_items_by_crate()` 가 합침, IMPLEMENTED 이상만 enum) · conformance report 가 둘을 대조 · Python 은 PyO3 type/generated protobuf 만 소비 · `stockbot/shared/contracts/semantic_abi` 는 미구현 예정 자리](Family 8+UNRESOLVED · Candidate 상태 · 데이터 권한 5/계기 2 · ABI 필드 · 자본 범위 = 계좌 · lot owner = 1 · scenario revision 불변 · execution 유일 · 보호 SELL 은 kill 밖)를 enum/dataclass 로 두고 import-time 가드로 검사하며 `STRATEGY.md`·`ARCHITECTURE.md` 의 계약 표는 schema 에서 생성한다. 산문 grep 린터는 보조. **문서↔코드 참조 테스트**: 루트 문서의 `[코드]` 태그가 가리키는 심볼·경로가 저장소에 실재하는지 `tests/unit/test_doc_code_refs.py` 가 검사(태그를 검증 가능한 주장으로).

- **도구 확정(IN-0011 · 대표님 승인 2026-09-20, `ARCHITECTURE.md` §2-b)**: Rust = cargo(`rust/rust-toolchain.toml` 1.97.1·`Cargo.lock` 커밋)·maturin 1.15, Python = uv 0.12 + `.venv`, UI = pnpm. Rust 검증 명령은 위 블록(S8 A 배선 완료). PyO3 parity fixture 는 S8 B 에서 추가.

## 3. 문서 규칙 (2026-09-14 재편)

- 루트 문서 6개(`README` · `ARCHITECTURE` · `STRATEGY` · `DEVELOPMENT` · `PLAN` · `CHANGELOG`) + 패키지별 `README.md` 1개. **이 밖에 계획·설계·체크리스트 파일을 만들지 않는다.**
- **권위 2층**(2026-09-20): 루트 6문서 = **Canonical Operational Spec** · `research/lab/GPT_FEEDBACK/GPT_GOAL/` 등 연구 문서 = **Research Design Workspace**. 파일명이 MASTER 여도 권위가 생기지 않는다. 연구 문서는 frontmatter 에 `authority_level · promoted_to · promoted_at · superseded_by` 를 두고, 루트로 승격된 항목은 그 메타로만 추적한다.
- 문서에는 **현재 사실만** 남긴다. 완료·폐기·사고 경위는 `CHANGELOG.md` 한 줄 + git 이력이 담당한다. "구 경로", "예전에는" 서술을 남기지 않는다.
- `PLAN.md` 는 열린 항목만 담는다. 닫힌 항목은 줄을 지우고 `CHANGELOG.md` 로 옮긴다. 상한 16KB. 넘기면 먼저 닫거나 폐기한다.
- 새 작업·발견·잔여는 `PLAN.md` 의 해당 절에 ID 를 붙여 추가한다. 세부 설계는 소유 패키지 `README.md` 가 아니라 `STRATEGY.md`(전략) 또는 `ARCHITECTURE.md`(구조)에 절로 넣는다.
- 코드를 고쳤으면 그 코드를 설명하던 옛 서술을 같은 커밋에서 지우거나 고친다. `미확인`·`불명`·`미배선`·`TODO`·불필요한 `# noqa` 는 수정 범위에서 grep 해 정리한다.
- 문서 재편은 열린 항목의 **항목별 승계 대조 없이 완료 선언 금지**.
- 진행 커서는 `aibrain/state/STATUS.md` 한 곳만 갱신하고 `sync_claude_cursor.py` 로 `CLAUDE.md` 에 미러한다. 커서에는 지금·다음만 둔다(완료 기록은 `CHANGELOG.md`).
- 계획 페이지 = 대시보드 `/plan`(템플릿 `stockbot/surface/dashboard/templates/stockbotplan.html`) + `/api/plan`(`plan.v1`, 판독기 `stockbot/surface/dashboard/plan_reader.py`). 세 SSOT(`PLAN.md`·`aibrain/state/STATUS.md`·`CHANGELOG.md`)를 직독하므로 계획 내용을 페이지·코드에 복제하지 않는다.
- 진행상황 표면 = 커맨더센터가 `PLAN.md` §1 슬라이스 표와 STATUS 커서(`## 커서` 절)를 직게시한다(등록 = `control/registry/projects.json` 의 stockbot-v3 `panels`·`docs`). `sync_claude_cursor.py --check` 가 PLAN §1 최신 완료 슬라이스와 STATUS `현재:` 줄의 드리프트를 막는다.

## 4. 전략 연구 5단 절차 (`STRATEGY.md` 를 바꾸는 유일한 경로)

1. **계획** — 규칙·임계·사이징·리밸런스 주기·데이터 소스를 `STRATEGY.md` 해당 절에 문서로 확정.
2. **계획 감사** — 구현 전에 모델 독립 채널(`codex` CLI, 대안 `grok`)로 반증. 둘 다 불가하면 `self-reviewed, no cross-model` 을 명시하고 `strategy-reviewer` 2회로 대체.
3. **구현** — 감사의 차단 이슈를 먼저 수정.
4. **코드 감사** — "코드가 계획한 전략을 구현했는가"(의미 일치: 리밸런스 주기·룩어헤드·체결 가정·비용).
5. **백테스트/리플레이** — 위 4단 완료 후에만. 산출물 = 감사 기록 2건이 첨부된 프로토타입. 승격은 `strategy-reviewer` 홀드아웃 판정 후. 검증 3층(`STRATEGY.md` §11): L1 Micro(구조·근거 edge) → L2 Weapon(플레이북 전체 수명) → L3 Portfolio(공유자본 동시 실행) 순으로 생존자만 다음 층.

감사 기록(사용 CLI·명령·핵심 지적·채택/기각 1줄)이 없는 전략은 결과와 무관하게 미검증이다.

## 5. 보호 작업 (대표님 명시 승인 없이는 하지 않는다)

`env/`·비밀·계좌 설정 변경 · prod/실주문·kill 해제·launchd 활성화 · commit·push·PR · 사용자 데이터·상태 원장 삭제 · `aibrain/engine/*` 변경 · 지침 파일(`CLAUDE.md`·`AGENTS.md`·`.claude/rules`) 변경.

## 6. 완료 보고 형식

`[원인] [수정 내용] [영향 범위] [검증 결과: 실행 명령 + 출력 요약] [남은 위험]` — "완료·통과" 는 실행 출력이 있을 때만.
