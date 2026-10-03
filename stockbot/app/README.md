# stockbot/app — 남은 Python 조립 모듈

트레이드 러너·루프·US 러너·KR 스캔 러너는 Rust 서비스(`stockctl` 아래 `stock-runtime`·`stock-execd`·`stock-surface`·`stock-stream`, `rust/stock-host`)로 대체돼 삭제됐다(STR-25 S1). 구 데스크 export 가 읽던 shadow 수명주기·제어 요청·하트비트·관측 스탬프 모듈도 그 export 와 함께 삭제됐고(S3), US 표시 스캔 러너(`us_scan_runner.py`)는 미장 후보가 러너 발굴로 바뀌며 삭제됐다(S4). 여기 남은 것은 측정이 읽는 모듈이고, 주문·진입 권한은 없다.

## 1. `runtime/`

| 파일 | 역할 |
|---|---|
| `idle_policy.py` | 세션 인지 시계(`kr_session_open`·`us_session_open`) — 데스크 수집기가 축 TTL 판단에 쓴다 |
| `run_mode.py` | 모드 파티션 방화벽(`RunMode`·`resolve_partition`) — `scripts/run_retention.py` 가 구 원장 파티션을 찾는 데 쓴다 |

## 2. `scan/`

빈 패키지(`__init__.py` — `RETIRED_MODULES` 의 `stockbot.app.scan.*` 이름이 가리키는 곳). 구 스캔 펀넬 `scan_orchestrator.py`·후보 export `candidate_writer.py` 는 마지막 소비자(측정 리플레이 `historical_replay` ← `tag_edge` 작업)가 Rust `stock-analysis tag-edge` 로 바뀌어 삭제됐다(STR-25 2026-10-04). 구 KR 라이브 스캔의 provider 조립 `live_providers.py` 는 삭제됐다(STR-25 1-D2) — 데스크 수집 빌더는 `markets/kr/sources/desk_collectors.py`, 시세 클라이언트는 `kis_quote_feed.build_quote_client`.

## 3. 계약

- 삭제된 모듈 이름은 `stockbot/shared/legacy_retirement.py` `RETIRED_MODULES` 에 남아 컷오버 뒤 import 가 거부된다. 경계 = `tests/unit/test_process_boundary.py`·`test_legacy_retirement.py`.
- env 는 `load_env(명시 경로)` 만, 거래 이름은 데이터 잡 producer 설정에서 제거된다(`scripts/ops/data_jobs/_common.py`).

관련 문서: `../../ARCHITECTURE.md` §2 · `../../plan/STR.md` STR-25.
