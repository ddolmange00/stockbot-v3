# DEVELOPMENT — 실행 도구·환경 참고

공통 작업 방식은 `~/aibrain/main/instructions/PRINCIPLES.md`, 도메인 안전·권위는 `AGENTS.md` 한 곳이 소유한다. 이 파일은 필요한 명령과 플랫폼별 제약을 찾아보는 자료다.

## 1. 구현 자료
현재 작업은 `PLAN.md`와 `aibrain/state/STATUS.md`, 해당 계약은 `STRATEGY.md`·`ARCHITECTURE.md`·`plan/impl/`에서 확인한다. 명세 충돌을 임의로 해소하거나 미구현 계약을 완료로 만들지 않는다. 진행 상태는 STATUS를 직접 읽으며 CLAUDE에 미러하지 않는다.

## 2. 검증 명령 (Windows = 저장소 밖 `C:/stock/venv-dev/Scripts/python.exe` — 정민님 2026-10-11, AGENTS §5: 저장소 안 인터프리터는 러너 컷오버 가드가 구 데몬으로 셈 · 시스템 Python 금지)

아래 명령은 실행 도구 참조이며 고정 검수 절차가 아니다. 변경에 필요한 계약·실행 환경만 선택한다. 공통 검수 금지사항은 `PRINCIPLES.md` §4, 제품 합격 기준은 프로젝트 명세가 소유한다.

```bash
C:/stock/venv-dev/Scripts/python.exe -m pytest tests/unit/test_x.py -q --basetemp=C:\Users\ddolm\AppData\Local\Temp\bt1   # 부분 실행은 짧은 basetemp 필수(MAX_PATH·%TEMP% 권한 오탐)
C:/stock/venv-dev/Scripts/python.exe -m pytest tests/ -q                                                                 # 전체 회귀가 실제로 필요한 경우의 명령
C:/stock/venv-dev/Scripts/python.exe -m ruff check stockbot/ tests/ scripts/
python scripts/aibrain/validate_state.py
python scripts/aibrain/sync_claude_cursor.py --check
git diff --check
cd rust && cargo build --workspace && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all --check   # Rust 계약 crate(S8 A)
cd rust/stock-py && VIRTUAL_ENV=C:/stock/venv-dev maturin develop --release   # stockcore wheel 재설치 — 스냅샷 설치라 stock-domain 변경 뒤 필요(안 하면 conformance 가 옛 바이너리를 본다)
C:/stock/venv-dev/Scripts/python.exe -m pytest tests/unit/test_stockcore_conformance.py -q --basetemp=C:/Users/ddolm/AppData/Local/Temp/bt2   # schema ↔ stockcore conformance(미설치면 명시 skip)
C:/stock/venv-dev/Scripts/python.exe -m pytest tests/unit/test_contract_trace.py -q --basetemp=C:/Users/ddolm/AppData/Local/Temp/bt3   # 정본 문장 ↔ 심볼 ↔ golden 추적행렬(계약 완료 선언의 전제)
```

- 실행하지 않은 검증을 통과했다고 쓰지 않는다. 실패는 환경 원인과 코드 원인을 분리해 보고한다.
- 테스트는 실 `data/` 트리를 쓰지 않는다 — `tests/conftest.py` 의 audit hook 가드가 실 트리(KR·US 4계층·knowledge·inbox)의 모든 변경을 `pytest.fail` 로 거부한다. 상태·관측·지식·인박스 경로는 `tmp_path`/settings 로 주입한다(CWD 상대 기본값·settings 미주입 호출이 실 저장소로 떨어진다).
- 문서 의도 · 정적 registry · 테스트 wiring · 실제 runtime composition 을 구분해 보고한다.
- **계약 불변식은 코드가 SSOT** [목표, S7·S8 A — 2단: 목표 계약 = `strategies/schema/`(항목 상태 PROPOSED…DEPRECATED, `STRATEGY.md` §3-5 schema-first) · 구현된 계약 = 계약을 선언한 crate 들의 합집합(`rust/stock-domain` + `rust/stock-strategy` …; 각 crate 의 `abi::contract_items()`, `stockcore.contract_items_by_crate()` 가 합침, IMPLEMENTED 이상만 enum) · conformance report 가 둘을 대조 · Python 은 PyO3 type/generated protobuf 만 소비 · `stockbot/shared/contracts/semantic_abi` 는 미구현 예정 자리](Family 8+UNRESOLVED · Candidate 상태 · 데이터 권한 5/계기 2 · ABI 필드 · 자본 범위 = 계좌 · lot owner = 1 · scenario revision 불변 · execution 유일 · 보호 SELL 은 kill 밖)를 enum/dataclass 로 두고 import-time 가드로 검사하며 `STRATEGY.md`·`ARCHITECTURE.md` 의 계약 표는 schema 에서 생성한다. 산문 grep 린터는 보조. **문서↔코드 참조 테스트**: 루트 문서의 `[코드]` 태그가 가리키는 심볼·경로가 저장소에 실재하는지 `tests/unit/test_doc_code_refs.py` 가 검사(태그를 검증 가능한 주장으로).

- **도구 확정(IN-0011 · 대표님 승인 2026-09-20, `ARCHITECTURE.md` §2-b)**: Rust = cargo(`rust/rust-toolchain.toml` 1.97.1·`Cargo.lock` 커밋)·maturin 1.15, Python = uv 0.12 + 저장소 밖 venv(`C:/stock/venv-dev`, 2026-10-11 저장소 `.venv` 에서 이전), UI = pnpm. Rust 검증 명령은 위 블록(S8 A 배선 완료). PyO3 parity fixture 는 S8 B 에서 추가.

## 3. 문서·전략 변경
열린 작업은 PLAN, 매매 의미는 STRATEGY, 구조는 ARCHITECTURE, 진행은 STATUS, 완료 이력은 CHANGELOG가 소유한다. 전략 변경은 의미 일치·홀드아웃·비용·사전등록 계약을 보존한다. 모델 계획 감사/코드 감사의 고정 횟수를 추가하지 않는다.
