# 자료조사 — signals/indicator_feed (← v3_trader/execution/kis_indicator_feed)

> Stage 3. KIS 일봉 rvol/atr 지표 피드 1모듈을 engine/signals/indicator_feed로 이동. **첫 v3_trader 이동·order-path 인접**.

## 1. 대상
`kis_indicator_feed.py`(319줄): KisIndicatorFeed — read-only IndicatorFeed(rvol/atr over KIS daily bars).
의존: engine.shared.{indicators[avg_volume·wilder_atr]·market_data.market_session·utils.time_utils}(이동완료) +
v3_trader.execution.kis_client(KisApiError·KisReadOnlyClient — read-only·과도기, →shared/kis 미이동).

## 2. ⚠️ order-path 인접
- **소비처에 `v3_trader/runtime/order_loop.py`(order-path)** + 테스트(kis_indicator_feed·order_loop·order_loop_entry).
- 단 이 모듈 자체는 **read-only 지표 계산**(주문/리스크/포지션 로직 아님). order_loop은 진입 판단에 rvol/atr 소비.
- 이동 = byte-identical relocation → 지표 계산·order_loop 동작 불변(import 경로만). **검수 강도 최상**(/codex-safety):
  KisIndicatorFeed API 보존·order_loop import 정합·read-only 불변·shadow 무관 확인.

## 3. 분석 (relocation·동결)
- rvol/atr = Wilder ATR·avg_volume(engine.shared.indicators). 룩백/완료봉 계약 = 동결(원칙 G·lookahead 민감하나 byte-identical).
- 과도기: v3_trader.execution.kis_client(read-only) → shared/kis 이동 시 해소·순환 금지.

## 4. 이동 충격
- 소비처 ~4(order_loop + 테스트 3). 재배선: `v3_trader.execution.kis_indicator_feed` → `engine.signals.indicator_feed.kis_indicator_feed`(dot+패키지-import 점검).

## 5. 검수
- **/codex-safety 최상**(order-path 인접): 이동 순수성 R100·order_loop import 정합·API 보존·lookahead/div0·read-only 불변.
