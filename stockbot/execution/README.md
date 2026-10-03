# stockbot/execution — 남은 shadow 체결 시뮬레이터

주문 수명주기(상태기계·브로커 제출·대조·소유권)와 US 주문·shadow 장부는 Rust 로 대체돼 삭제됐다(STR-25 S1): `rust/stock-execution`(order FSM·reconcile·idempotency·fill·lot·shadow) 과 브로커 자격증명 단독 소유 프로세스 `stock-execd`. 이 패키지에는 브로커 상태를 바꾸는 코드가 없다.

| 파일 | 진입점 | 역할 |
|---|---|---|
| `brokers/shadow_broker.py` | `PaperBroker`·`PaperBrokerParams`·`PaperFill` | 결정론 체결 시뮬레이터 — `app/runtime/shadow_lifecycle.py` 가 사용. `RETIRED_MODULES` 등재(컷오버 뒤 import 거부) |

- 삭제된 모듈 이름(`kis_order_client`·`order_state_machine`·`us_shadow_book` 등)은 `stockbot/shared/legacy_retirement.py` `RETIRED_MODULES` 에 남아 되살아나면 컷오버 뒤 import 가 거부된다.
- 대조 parity fixture `rust/stock-execution/tests/fixtures/reconcile_parity.json` 은 원본 삭제로 동결됐다(`scripts/parity/README.md`).

관련 문서: `../../ARCHITECTURE.md` §2·§5.
