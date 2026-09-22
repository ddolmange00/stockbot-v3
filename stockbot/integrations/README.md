# stockbot/integrations — 외부 브로커 조회 전용 어댑터

봇이 주문을 내지 않는 외부 계좌(토스증권)의 **보유·현금 스냅샷만** 읽어 오는 격리 어댑터다.
입력 = 토스 OAuth2 client-credentials 토큰 · 출력 = 가명화된 `ExternalBrokerSnapshot` 파일 → 표면·`stockbot/portfolio`.
주문 그래프(`stockbot/execution`·`stockbot/risk`)와 **상호 import 0** 인 별도 섬이다.

## 1. 모듈

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `toss/read_only_client.py` | `TossReadOnlyClient`(`accounts()`·`holdings()`·`buying_power()`·`list_orders()`) · `TossReadOnlyTransport` · `TossClientCredentialsTokenProvider` · `TossApiError`·`TossAuthError` | `toss/sync_positions.py`·`scripts/sync_toss_positions.py` |
| `toss/sync_positions.py` | `TossPositionSync`·`TossPositionReader`·`TossSyncResult`·`pseudonymous_account_id()` | `scripts/sync_toss_positions.py`(→ `scripts/ops/toss_position_poller.py` 가 호출) |

## 2. 계약·불변식

- **GET 전용**: `TossReadOnlyTransport.request` 는 `GET` 이외 메서드에 `ValueError` 를 던진다.
- **경로 allowlist**: 허용 경로는 `/api/v1/accounts` · `/api/v1/holdings` · `/api/v1/buying-power` · `/api/v1/orders` · `/api/v1/orders/{id}` 뿐이며, 그 밖은 `Toss path is not allowlisted` 로 거부된다. **주문 endpoint 0** — `GET /orders` 는 이력 조회다.
- **주문·리스크 무의존**: `stockbot/integrations/toss` 는 `stockbot.execution`·`stockbot.risk` 를 import 하지 않고, 주문·포지션 관리 그래프도 이 패키지를 import 하지 않는다(`tests/unit/test_process_boundary.py`).
- **자격증명 단일 소유**: 토스 자격증명은 `scripts/ops/toss_position_poller.py` 프로세스만 보유한다(토스 전용 read-only env — 위치는 `../../ARCHITECTURE.md` §2 표, 허용 키 = `TOSS_CLIENT_ID`·`TOSS_CLIENT_SECRET` 둘뿐). 운영 표면은 토스 클라이언트·자격증명 능력을 갖지 않는다.
- **키 보유 프로세스는 thin**: 그 폴러는 GET → 스냅샷·영수증 → 후속 마커 1건까지만 한다. 원장·자본·표면 재생성은 무키 소비자 `scripts/ops/toss_snapshot_consumer.py` 가 durable 마커(`toss_followup_requests_dir`)를 드레인해 수행하며, 소비자는 `stockbot.integrations.toss`·`scripts/sync_toss_positions.py` 를 전이적으로도 import 하지 않는다(`tests/unit/test_process_boundary.py` 의 thin/무키 가드 3종). `apply_position_events()` 가 여는 진입 리뷰 분석 job 의 `actor` 는 실제로 그 함수를 호출하는 프로세스명(`toss-snapshot-consumer`)이다 — 키 보유 폴러는 이 함수를 호출하지 않는다.
- **계좌번호 비가역 가명화**: `pseudonymous_account_id()` 는 로컬 salt(16바이트 이상, salt 파일 주입)로 HMAC-SHA256 해시한 `toss_acct_*` 만 남긴다. 원 계좌번호는 산출물에 쓰지 않는다.
- **호출 throttle 내장**: 경로별 최소 간격(`accounts` 1.0s · 나머지 0.2s)과 rate 헤더 반영이 transport 안에 있다.
- 동기화 스크립트는 러너·표면 import 없이 도는 별도 프로세스여야 한다(같은 경계 테스트가 강제).

## 3. 상태 파일 (`stockbot/shared/paths.py`)

| 대상 | 경로 함수 |
|---|---|
| 외부 브로커 스냅샷 | `external_broker_snapshot_path()` |
| 동기화 영수증 | `external_broker_sync_receipts_dir()` · `external_broker_sync_event_receipts_dir()` · `external_broker_sync_attempt_receipts_dir()` |
| 토스 원장(주문·리뷰·P&L 샘플) | `../portfolio/toss_account_ledger.py` → `toss_orders_dir()` · `toss_entry_reviews_dir()` · `toss_pnl_samples_dir()` |
| 폴러 → 무키 소비자 핸드오프 마커 | `toss_followup_requests_dir()` (payload = `sync_id`·`snapshot_id` 뿐 — 비밀 미포함) |

## 4. 테스트

`tests/unit/test_toss_read_only_client.py` · `tests/unit/test_toss_position_sync.py` · `tests/unit/test_sync_toss_positions_script.py` · `tests/unit/test_toss_account_ledger.py` · `tests/unit/test_toss_poller_cycle.py`(thin 핸드오프) · `tests/unit/test_toss_snapshot_consumer.py`(무키 후속), 격리 경계 = `tests/unit/test_process_boundary.py`.

## 5. 알려진 한계

- 토스 외의 통합은 없다(현재 `integrations/` 하위 패키지는 `toss/` 하나).
- 코드 주석에서 확인된 `미확인`·`미배선` 표기 없음.

관련 문서: `../../ARCHITECTURE.md` §2·§5 · `../../PLAN.md`.
