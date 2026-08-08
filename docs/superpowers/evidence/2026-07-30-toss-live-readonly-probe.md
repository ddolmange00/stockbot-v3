# Toss live read-only probe — 2026-07-30

## 판정

**PASS — 조회 전용 실계좌 연결과 로컬 Desk 재투영이 성공했다. 운영 스케줄과 자동매매 소비는 미승인 상태다.**

## 실행 계약

- 대표님이 실제 Toss 조회와 등록 허용 IP 사용을 승인했다.
- credential source는 현재 사용자 소유 `0600` regular file인 `env/toss-readonly.env`다.
- 계좌 가명화 salt는 현재 사용자 소유 `0600` regular file인 `env/toss-account.salt`다.
- 확인된 계좌 sequence는 `1`, 계좌 유형은 `BROKERAGE`다.
- 주문·조건주문 endpoint와 runner·launchd·봇 상태는 건드리지 않았다.

## 실호출 결과

- attempt: `toss-sync-bc9fce5b3b7a453f969b5849561066e7`
- status: `SUCCEEDED`
- request methods: `POST`, `GET`, `GET`
- request paths: `/oauth2/token`, `/api/v1/accounts`, `/api/v1/holdings`
- `order_endpoint_calls`: `0`
- snapshot: `external_snapshot_01619e4702533b41593c27e3`
- snapshot status/schema: `LIVE` / `external_broker_snapshot.v1`
- 당시 Toss 반환 포지션: `0`

## 영속·표면 검증

- attempt receipt: `data/ledger/external_broker_sync_receipts/attempts/toss-sync-bc9fce5b3b7a453f969b5849561066e7.json`
- snapshot: `data/state/external_broker_snapshot.json`
- Desk projection: `data/observe/surface_snapshot.json`
- account ID는 `toss_acct_<24 hex>` HMAC 가명 형식이다.
- 위 산출물에서 `accountNo/account_no/access_token/client_id/client_secret/authorization` 키를 찾지 못했다.
- 실제 client ID와 secret 값도 산출물에 존재하지 않았다.
- Desk surface에는 `MANUAL_EXTERNAL` 계약이 포함되고, 현재 포지션 0개를 그대로 반영한다.

## 재현 검증

```bash
.venv/bin/python -m pytest -q \
  tests/unit/test_toss_read_only_client.py \
  tests/unit/test_toss_position_sync.py \
  tests/unit/test_sync_toss_positions_script.py \
  tests/unit/test_refresh_stock_desk_script.py
git diff --check
```

결과: 관련 테스트 36개 통과, `git diff --check` 통과.

## 남은 경계

- 자동 주기 동기화 또는 launchd 설치는 아직 승인·구현하지 않았다.
- 자동매매 consumer는 이 snapshot을 참고하도록 설계하되 현재는 `ADVISORY_ONLY`이며 주문 권한이 없다.
- 이후 holdings가 생긴 시점에 `MANUAL_EXTERNAL` 포지션 행과 상세 화면을 다시 실검증한다.
