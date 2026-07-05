# Stage 00_shared — engine/shared (의존 base, ← common/)

> 매매흐름 단일 패키지 `engine/`의 **의존 base**. 01~13 stage가 단방향 import 하는 토대.
> 상세 관통 계약·불변식·로드맵 = `flow/system_flow_map.md`(SSOT). 이 문서 = stage 세부·구현현황.

## ① 역할·입출력 계약

- **역할**: market-agnostic 공유 커널(§1) — contracts·indicators·kis(read-only auth/transport)·market_data·
  quant·utils. 결정핵 순수함수·측정 코어의 기반 부품 보관.
- **입력**: 없음(base 레이어). **출력**: 상위 stage가 import 하는 타입·유틸·순수함수.
- **의존 방향 규칙(불변식)**: engine/shared는 상위 레이어(v3_discord·v3_trader·shared/)를 **절대 import 안 함**.
  third-party(httpx 등)는 허용 — read-only KIS 스택(config·auth·transport·client·order_records)이 httpx 의존해도 규칙 위반 아님.

## ② 현구현 파일 매핑

| 하위폴더 | 내용 |
|---|---|
| `engine/shared/contracts/` | candidate_schema(_FORBIDDEN_FIELDS:158)·candidate_brief·dashboard_state·entry_decision_schema 등 |
| `engine/shared/kis/` | auth·config·transport·client·order_records(read-only 스택, SCAN-4 승격) |
| `engine/shared/market_data/` | kis_minute_records·daily_bar·market_session |
| `engine/shared/indicators/` · `quant/` · `utils/` | 지표·triple_barrier 허브·env_loader·time_utils·atomic_json |

- 총 46 파일(코드 32 + `__init__` 7 + 기타). 내부 cross-dep: `utils/time_utils` → `market_data/market_session`
  (위상적 비독립 — 통째 이동의 근거).

## ③ 구현 현황

- **Stage 1 완료**: `common/`(46파일) → `engine/shared/` 통째 경로 리네임(`git mv`·history 보존, 기법 B).
  259 .py import 재배선(perl `\b` 정밀 패턴)·잔여 `common` 참조 0. 로직 변경 0(순수 rename).
- config 동반 갱신: `pyproject.toml`(src·known-first-party·coverage=engine)·`aibrain/PROFILE.yaml`(source_roots)·
  `Makefile`(ruff/mypy engine/). drift 감사 루트 `prompt_drift_audit.py _TOP_DIRS`에 `engine` 선등록.
- **검증**: pytest 4323 = baseline(회귀 0)·ruff clean·import smoke OK·manifest --verify 무결(9파일).
  적대검수(당시 Codex xhigh·이후 ⛔중단) clean + 부수 4건 → #1(Makefile common 잔여)·#3(test_shadow 스캔)·
  #4(test_aibrain 경로문자열) 채택·수정 / #2(validate_state regex) deferred(T1 owner·아래 ④).

## ④ 잔여 작업·owner 결정 대기

- **owner T1**(MIGRATION 승계): `validate_state.py` regex `common/kis|common/quant` → `engine/shared/kis|quant`
  + `aibrain/engine/MANIFEST.sha256` re-bless. manifest protected_path라 owner가 `manifest.py --generate` 1회
  실행 시점에 묶어서. standing 결정 = 순수 rename 한정 자동 re-bless 승인(2026-06-22). order-path 안전분류는
  **파일명 기반**(`kis_order_client·order_loop`)이라 경로접두 미갱신해도 분류 유지 → 현재 무영향.

## ⑤ 감사 findings 귀속 (2026-07-05)

- **F13 shim 상향 import 4건(S3·§4-A2 귀속)**: engine/ 코드가 `v3_trader.execution.*`(re-export **shim**)를
  상향 import — shim 은퇴 시 붕괴. 실측 6참조:
  - `engine/entry/execution/kis_order_client.py:36-38` → `v3_trader.execution.{kis_auth,kis_config,kis_transport}`
  - `engine/entry/execution/kis_paper_broker_view.py:55` · `engine/position/position_store.py:37` ·
    `engine/entry/execution/position_ownership.py:21` → `v3_trader.execution.kis_order_records.Holding`
  - 각 shim은 이미 `engine.shared.kis.*`(auth·config·transport·order_records)를 re-export만 함(SCAN-4 승격 완료).
  - **근본 해결**(§4-A2): 4 engine 파일을 `engine.shared.kis.*` 직접 import로 재타입 + `kis_order_client.py`를
    `engine/shared/kis/`로 co-locate → v3_trader shim 상향 import 청산. 브로커 어댑터 완성(R5)과 묶음.

## ⑥ 불변식·latent coupling

- **불변식**: base 단방향(상위 비의존)·내부 cross-dep 통째 보존·third-party 허용.
- **latent coupling(§3-J)**: 위 F13 — 지금은 shim이 살아있어 무해하나, shim 은퇴(§4-A2 R5)를 별도 슬라이스로
  미루면 붕괴. shim 은퇴 시점에 4 파일 직접-import 재배선을 **동시** 수행해야 함(반쪽 금지·§6 규칙).
