# 자료조사 — engine/shared (의존 base, ← common/)

> Stage 1 자료조사. 목표: `common/`(프로젝트 의존 base)를 `engine/shared/`로 흡수하는 안전 기법 결정.

## 1. 현황 (1차 측정)

- `common/` = 46 tracked 파일(코드 32 + `__init__` 7 + 기타), 6 하위폴더: `contracts·indicators·kis·market_data·quant·utils`.
- **소비 충격**: `common` import 파일 = **516**(코드베이스 전체), `common.utils` = **268**.
- **내부 cross-dep 확인**: `common/utils/time_utils.py` → `common/market_data/market_session` import
  (utils가 market_data에 의존). 즉 하위폴더가 위상적으로 독립이 아님.
- 이동 충격 핫스팟: `models`(80)·`specialists`(77, 소비측)·`datasources`(46)·`quant/triple_barrier`(허브).

## 2. 기법 후보 비교

| 기법 | 장점 | 단점 | 판정 |
|---|---|---|---|
| (A) 하위폴더별 분리 이동 + shim | "1폴더/루프" 규율 준수 | time_utils↔market_session cross-dep로 **깨진 과도기**·268 소비처 shim 부채·base 레이어 shim 취약 | ✗ |
| (B) **통째 경로 리네임**(`common/`→`engine/shared/`, 구조 보존) | 내부 cross-dep **자동 보존**(전부 동시 이동)·shim 0·1 atomic 작업·byte-identical 로직 | 큰 diff(516 소비처 import 라인) | **✅ 채택** |

→ shared는 "의존 base + 내부 cross-dep + 동일 구조 보존"이라 **(B) 통째 이동이 유일하게 안전**.
01~12 stage는 독립 이동 가능하므로 "1폴더/루프" 적용. shared만 예외(1 유닛=통째).

## 3. 안전 사전점검 (이동 전)

- 바 `import common`(점 없는 module 직접) = **0** → `from common`/`common.` 패턴만 처리하면 충분.
- 문자열 리터럴 `common.` = 21(전부 substrate 존재검증 테스트의 **모듈경로 문자열** = 의도된 리라이트 대상).
- `patch("common…")`·동적 import = **0** → mock 문자열 리라이트 불요.
- `engine/` 이름 = 미존재(신설 가능). `aibrain/engine/`(거버넌스)와는 다른 경로(무충돌).

## 4. 리스크·완화

- **packaging/config 동반 갱신**: `pyproject.toml`(src·known-first-party·coverage), `aibrain/PROFILE.yaml`
  (source_roots·lint·import smoke), `Makefile`(ruff/mypy 타깃). 누락 시 자동화/lint 깨짐.
- **drift 감사 충돌**: `engine/shared/X`의 `shared/` 부분이 기존 top-dir `shared/`(=shared/candidates)로
  오추출 → `prompt_drift_audit.py _TOP_DIRS`에 `engine` 선등록 필요.
- **aibrain manifest**: `scripts/aibrain/validate_state.py`(안전분류기)가 manifest 보호 → 경로 regex 갱신 시
  re-bless 필요(protected_path·T1 owner 게이트). order-path 분류는 **파일명 기반**이라 경로접두 미갱신해도
  분류 유지 → 갱신은 owner T1로 deferred 가능.
- 회귀 가드: 이동 전 baseline 고정(4323·exit0) → 이동 후 동일 + ruff + import smoke.
