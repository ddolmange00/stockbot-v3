# 토스증권 Open API — 공식 스펙 사본 (2026-10-14 리드 6e)

토스 실계좌 주문 venue(`stock-broker-toss`, 정민님 2026-10-14 14:5x 지시)의 1차 근거. 공개 문서 그대로 받은 것이며 손대지 않았다.

| 파일 | 출처 | 받은 시각 |
|---|---|---|
| `openapi.json` | https://openapi.tossinvest.com/openapi-docs/latest/openapi.json (OpenAPI 3.1.0, info.version **1.2.24**) | 2026-10-14 15:0x KST |
| `asyncapi.json` | https://openapi.tossinvest.com/openapi-docs/latest/asyncapi.json (AsyncAPI 3.0.0, 1.2.2 — 채널 connection·realtime-trade·realtime-orderbook·realtime-order) | 같음 |
| `README.md`, `Apis_*.md`, `Models_*.md` | https://openapi.tossinvest.com/openapi-docs/latest/api-reference/… (moli fetch markdown) | 같음 |

정식 출시 2026-08-13(언론 보도: 연합뉴스 AKR20260813053600008 등). 정본은 `openapi.json` — 마크다운은 읽기 편의용.

## 어댑터가 지켜야 할 사실 (스펙 원문)
- 주문: `POST /api/v1/orders`(생성) · `POST /api/v1/orders/{orderId}/modify`(정정) · `POST /api/v1/orders/{orderId}/cancel`(취소) — Rate Limits Group `ORDER`. 응답 400·401·**409 중복 요청**·422 비즈니스 규칙 위반·429·500.
- 계좌: 헤더 `X-Tossinvest-Account` = `GET /api/v1/accounts` 의 `accountSeq`.
- 멱등: `clientOrderId` 최대 36자(영숫자·`-`·`_`), **10분간 유효** — 그 뒤 같은 값은 새 주문. 생성 응답이 `clientOrderId` 를 돌려주고, 주문 이력 모델(`Order`)에는 없다.
- 정정·취소는 **새 orderId** 를 발급(원주문 id 와 다름) — FSM 이 사슬로 이어야 함.
- 수량: 양의 정수(소수는 US 시장가 매도만), 금액 주문 `orderAmount` 는 US MARKET 전용. `orderType` LIMIT/MARKET, `timeInForce` DAY(기본)/CLS(US LIMIT = LOC)/OPG(KR 시가단일가). 호가 단위 위반 = 400 + `data` 에 올바른 단위. 1억원 이상 = `confirmHighValueOrder`.
- 조건주문: `POST /api/v1/conditional-orders` SINGLE/OCO/OTO, `triggerPrice`·`orderPrice`, 만료일 최대 1년(브로커 쪽 손절 후보).
- 요율: 그룹별 토큰 버킷 — 429 응답 헤더 `X-RateLimit-Limit`(초당 허용, 예 10)·`X-RateLimit-Remaining`·`X-RateLimit-Reset`·`Retry-After`. 그룹 = AUTH·ORDER·ORDER_HISTORY·CONDITIONAL_ORDER·MARKET_DATA·MARKET_DATA_CHART 등. 숫자 상한은 문서에 고정값이 없고 헤더로 온다.
- 실시간 본인 주문 이벤트: 웹소켓 `wss://openapi-ws.tossinvest.com/ws/v1` 채널 `realtime-order`(체결 통보 수단).
