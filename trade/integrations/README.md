# trade/integrations — 외부 서비스 어댑터(매매 도메인 밖)

**역할 한 줄**: 매매 도메인이 소유하지 않는 외부 브로커 API를 격리된 조회 전용 어댑터로 감싼다. 현재 들어 있는 것은 토스증권 하나다.

```
입력  토스 OpenAPI OAuth 토큰(주입) · 계좌번호
결정  allowlist에 없는 경로면 HTTP 이전에 거부 · 계좌번호는 HMAC 가명화
출력  external_broker_snapshot.v1 스냅샷 + 시도/사건 영수증
```

흐름 위치: 매매 파이프라인 밖의 **관측 입력**이다. 여기서 나온 포지션은 봇이 소유하지 않는 수동 포지션(`MANUAL_EXTERNAL` / `ADVISORY_ONLY`)으로만 표면에 올라가고 주문 경로에 닿지 않는다.

## 모듈

| 파일 | 역할 | 주요 진입 | 소비자 |
|---|---|---|---|
| `toss/read_only_client.py` | 토스 계좌·보유 GET 전용 클라이언트(경로 allowlist + 문서화된 호출 간격 준수) | `TossReadOnlyClient` · `TossReadOnlyTransport` · `TossClientCredentialsTokenProvider` | `toss/sync_positions.py` · `scripts/sync_toss_positions.py` |
| `toss/sync_positions.py` | 가명화·크래시 안전 diff로 스냅샷과 영수증을 쓰는 격리 producer | `TossPositionSync.run` · `TossPositionReader`(Protocol) · `pseudonymous_account_id` | `scripts/sync_toss_positions.py` |

`trade` 코어(observe·strategy·entry·execute·manage) 어느 모듈도 이 패키지를 import하지 않는다 — 실행 경로는 별도 프로세스인 `scripts/sync_toss_positions.py`(운영 루프는 `scripts/ops/toss_position_poller.py`)뿐이다.

## 계약·불변식

- **주문 능력 0**: 허용 경로는 `/api/v1/accounts` · `/holdings` · `/buying-power` · `/orders`(GET 이력 조회) 네 개와 `^/api/v1/orders/<id>$` 뿐이다. 생성·수정·취소 endpoint는 모듈에 존재하지 않으며, 금지 경로는 I/O 이전에 거부한다.
- **credential 무접촉**: 토큰 획득은 주입(injection)이다. 이 모듈은 프로세스 환경변수를 직접 읽지 않고, OAuth 실패는 설명·자격증명을 보존하지 않는 `TossAuthError`로 가린다.
- **계좌번호 비가역 가명화**: `pseudonymous_account_id`는 16바이트 이상 로컬 salt로 HMAC-SHA256을 돌려 `toss_acct_<24자>`를 만든다. 원계좌번호는 스냅샷에 남지 않는다.
- **receipt-first**: 영수증(`external_broker_sync_attempt.v1`)을 먼저 쓰고 스냅샷을 쓴다. 두 쓰기 모두 `write_json`(fsync → replace) 원자 쓰기다.
- **경계 테스트**: `tests/unit/test_process_boundary.py`가 ①운영 표면이 가명화 스냅샷만 읽는지 ②주문·포지션 관리 그래프가 이 어댑터를 import하지 않는지 ③어댑터에 order/risk 의존이 없는지 ④sync 스크립트가 runtime·surface를 import하지 않는 별도 프로세스인지를 정적으로 강제한다.

## 상태 파일·원장

경로는 호출 스크립트가 `trade/shared/paths.py`에서 해석해 주입한다(어댑터 자체는 경로를 모른다).

| 함수 | 용도 |
|---|---|
| `external_broker_snapshot_path` | 최신 외부 브로커 스냅샷 1개 |
| `external_broker_sync_event_receipts_dir` | 포지션 변화 사건 영수증 |
| `external_broker_sync_attempt_receipts_dir` | 시도 영수증(`STARTED → COMMITTING → terminal`) |

## 테스트

`tests/unit/test_toss_read_only_client.py` · `test_toss_position_sync.py` · `test_sync_toss_positions_script.py` · `test_process_boundary.py`. 계약 fixture는 `tests/fixtures/toss_openapi_1.2.5_accounts_holdings.json`(공식 OpenAPI 1.2.5 응답)이며 테스트는 네트워크를 타지 않는다.

## 알려진 한계

- 토스 스냅샷은 **조회 전용 관측**이다. 이 포지션에 대한 판단은 `trade/application/review_external_position.py`가 비집행 리뷰로만 생산한다.
- 이 패키지에는 토스 외 다른 브로커 어댑터가 없다. KIS는 `trade/shared/kis/`(공용 스택) + `trade/execute/`(주문)가 소유한다.

구조 전체 지도는 `../../ARCHITECTURE.md`.
