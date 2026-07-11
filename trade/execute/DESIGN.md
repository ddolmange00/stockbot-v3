# trade/execute — 브로커 발주 유일 지점 (흐름 6)

> S0 골격. 상세 설계는 S4에서 채운다. **안전코어 — byte-identical 이주만. 발주 능력이 존재하는 유일 폴더.**

## 역할
KIS 단일 브로커 스택으로 실제 주문을 제출하는 **유일 발주 지점**. 인증·전송·주문 클라이언트·체결 reconcile·
보호주문 관리. shadow 모드는 가짜 체결, live 모드는 KIS 실주문(이중 게이트 통과 시에만).

## 입력 → 출력
- 입력: risk가 승인한 주문(사이즈 포함).
- 출력: 체결 결과 → manage/(포지션 반영)·learn/(trade_log). shadow = 시뮬 체결, live = KIS 응답.
- 인접 계약: execute는 risk 통과분만 받는다(자체 진입 판정 없음 — 발주 실행만).

## 이주 소스 (engine/ 현 위치)
- `engine/shared/kis/` (~8) — auth·transport·client·config·rate_limiter·order_records·holiday_calendar
  (read-only 스택 + 주문 클라이언트 base).
- `engine/entry/execution/` KIS 브로커 스택 — kis_order_client·kis_order_view·kis_paper_broker_view·
  broker_order_client·order_reconciler·order_sidecar·protective_order_manager·position_ownership·paper_broker.
- `v3_trader/execution/` shim(kis_auth.py re-export shim 등) **청산**(껍데기 제거).
- 대략 ~8+파일. **byte-identical 이주**(발주경로 로직 무변경).

## 불변식 / red line
- **발주 유일 지점**: 브로커 submit은 execute/ 1곳. 다른 폴더의 직접 발주 금지.
- **ENABLE_TRADING=true + CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND 이중 게이트**: 둘 다 없으면 주문 코드 진입
  불가. `KisOrderClient` 생성자 구조 게이트(OrderGateError) byte-identical 이주. env!=live·enable_trading
  재검사 초크포인트 무력화 금지.
- kill_switch·risk evaluate 선행(risk 통과분만 발주).
- **거래 모드 = shadow | live 2개만**(paper 명명 금지 — feedback-two-trading-modes). KIS 모의 제출 폐기.
- 비밀값(앱키·시크릿·계좌) 로깅·출력 금지. env 0600.

## 귀속 스테이지
S4(진입·집행 직결·KIS shim 청산·러너 단일화). order-path 최상검수 + Grok 교차 의무 + 라이브 재점화 검수.

## 미해결 설계 질문
- shadow 브로커 뷰(paper_broker·kis_paper_broker_view)와 live 클라이언트의 인터페이스 통일 경계 — 현
  shadow가 KIS 모의 제출 잔재를 갖는지 확인 후 shadow|live 2모드로 정리 → S4에서 실코드 확인.
