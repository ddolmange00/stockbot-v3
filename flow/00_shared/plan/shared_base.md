# 완료보고서 — engine/shared (의존 base, ← common/)

> Stage 1 완료. `common/` 46파일 → `engine/shared/`(구조 보존) 통째 이동 + 전 코드 import 재배선.
> 봇 off · 로직 변경 0(순수 경로 rename) · pytest 4323 회귀 0 · ruff clean.

## 1. 목적

매매흐름 단일 패키지 `engine/`의 **의존 base** 정착. `common/`(contracts·indicators·kis·market_data·
quant·utils)을 `engine/shared/`로 흡수 — 이후 01~12 stage가 `engine.shared.*`를 단방향 import하는 토대.

## 2. 구현 방식 (통째 경로 리네임, 기법 B)

1. **이동**: `mkdir engine` → `git mv common engine/shared`(history 보존, 46 파일) → `engine/__init__.py` 신설.
2. **import 재배선**(전 tracked `.py`, perl `\b` 정밀 패턴):
   - `from common import` → `from engine.shared import`
   - `common.` → `engine.shared.` (from-import·import-X·사용처·substrate 테스트의 모듈경로 문자열 모두 일괄)
   - 슬래시 경로문자열 `common/` → `engine/shared/`(docstring·테스트가 읽는 경로)
   - 결과: **259 .py 수정 + 46 이동**, 잔여 `common` 참조 **0**.
3. **config 동반 갱신**: `pyproject.toml`(src·known-first-party·coverage source = `engine`),
   `aibrain/PROFILE.yaml`(source_roots `engine/`·lint·import smoke `engine.shared`), `Makefile`(ruff/mypy `engine/`).
4. **drift 감사 루트 등록**: `scripts/aibrain/prompt_drift_audit.py _TOP_DIRS`에 `engine` 선등록
   (`engine/shared/X`의 `shared/` 오추출 차단). common은 유지(잔여 stale 잡이).

## 3. 검증

| 항목 | 결과 |
|---|---|
| pytest `tests/` | **exit 0 · collected 4323 = baseline** (회귀 0) |
| ruff `engine/ v3_* tests/ scripts/` | **All checks passed** |
| import smoke | `import engine.shared, v3_discord, v3_trader` → **OK** |
| prompt drift 감사 | **모든 참조 경로 실재** |
| aibrain manifest --verify | **무결성 OK (9파일 일치)** |
| Codex 적대검수(gpt-5.5 xhigh, read-only) | 순수성·누락·과매치·순환·shim·config = clean. 부수 4건 적발 → 아래 |

### Codex 적대검수 — 채택/기각 (맹신 금지 2단계)
- **#1 Makefile `common/` 잔여** → 사실 TRUE(blanket 미포함). **채택·수정**(`make lint/format/typecheck` 복구).
- **#3 `test_shadow_default._source_files` 가 `common` 스캔(사라짐)** → TRUE, 토글-부재 검증 누수. **채택·수정**(`engine`).
- **#4 `test_aibrain_state:122` 경로 문자열 `kis_config.py`(실제 `config.py`)** → HEAD부터 오기, 내가 경로만 이동.
  **채택·정정**(`engine/shared/kis/config.py`).
- **#2 `validate_state.py` regex가 `common/kis|common/quant` 유지** → TRUE이나 **deferred(원칙 기반)**: 이 파일은
  manifest 보호 → 경로 regex 갱신 = manifest re-bless 필요 = `aibrain/engine/` protected_path(T1 owner 게이트,
  훅이 자율 `--generate` 차단). order-path 안전분류는 **파일명 기반**(`kis_order_client·order_loop` 등)이라
  경로접두 미갱신해도 분류 유지 → 무영향. **owner T1 후속**으로 추적(MIGRATION §deferred).

## 4. 잔여·후속

- **owner T1 후속**(MIGRATION.md): `validate_state.py` regex `common/kis|quant` → `engine/shared/kis|quant`
  + `aibrain/engine/MANIFEST.sha256` re-bless. owner가 `python scripts/aibrain/manifest.py --generate` 1회 실행
  (또는 훅 우회) 시점에 묶어서. standing 결정 = 순수 경로 rename 한정 자동 re-bless 승인(2026-06-22).
- 다음 = Stage 2 `01_discovery`(흐름순, "1폴더/루프").
