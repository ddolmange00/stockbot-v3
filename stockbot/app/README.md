# stockbot/app — 남은 Python 조립 모듈

트레이드 러너·루프·US 러너·KR 스캔 러너는 Rust 서비스(`stockctl` 아래 `stock-runtime`·`stock-execd`·`stock-surface`·`stock-stream`, `rust/stock-host`)로 대체돼 삭제됐다(STR-25 S1). 여기 남은 것은 표면 export·측정·US 표시 스캔이 읽는 모듈이고, 주문·진입 권한은 없다.

## 1. 진입점

| 파일 | 실행 | 역할 |
|---|---|---|
| `us_scan_runner.py` | `run_once()` — `scripts/ops/data_jobs/us_scan.py` 가 호출 | US 표시용 후보 export(legacy 후보 export 계약 — 매수 신호 아님) |

## 2. `runtime/`

| 파일 | 역할 |
|---|---|
| `shadow_lifecycle.py` | 구 KR shadow 장부 판독·측정 경로(표면 export 가 읽음). 쓰기·판정 함수는 `legacy_retirement` 울타리(FENCED) |
| `control_requests.py` · `runtime_manifest.py` · `heartbeat.py` · `availability.py` · `run_mode.py` | 표면 export 가 읽는 legacy 상태 판독(컷오버 뒤 정직 공백) |
| `idle_policy.py` · `event_window_stamp.py` · `external_context_stamp.py` | 세션 달력·관측 스탬프 헬퍼 |

## 3. `scan/`

`scan_orchestrator.py`(`run_scan()` 펀넬 — 측정 리플레이가 사용) · `provider_bundle.py`(provider 조립) · `scan_profile_resolver.py` · `candidate_writer.py`(candidate.v1). 구 KR 라이브 스캔의 provider 조립 `live_providers.py` 는 삭제됐다(STR-25 1-D2) — 데스크 수집 빌더는 `markets/kr/sources/desk_collectors.py`, 시세 클라이언트는 `kis_quote_feed.build_quote_client`.

## 4. 계약

- 삭제된 모듈 이름은 `stockbot/shared/legacy_retirement.py` `RETIRED_MODULES` 에 남아 컷오버 뒤 import 가 거부된다. 경계 = `tests/unit/test_process_boundary.py`·`test_legacy_retirement.py`.
- env 는 `load_env(명시 경로)` 만, 거래 이름은 데이터 잡 producer 설정에서 제거된다(`scripts/ops/data_jobs/_common.py`).

관련 문서: `../../ARCHITECTURE.md` §2 · `../../plan/STR.md` STR-25.
