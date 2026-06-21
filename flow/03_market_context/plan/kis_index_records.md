# 구현계획 — market_context/kis_index_records (← v3_trader/execution/kis_index_records)

> Stage 4 **마지막**. KIS 지수 일봉 OHLCV payload 파서 byte-identical 이동. 완료 시 03 market_context stage 종료.
> 자료조사: 코드분석(이동 mechanical).

## 대상
`kis_index_records.py`(85줄): IndexBar(class)·_finite_positive·parse_index_daily_bars. KIS 지수 응답 dict →
IndexBar OHLCV list(KospiRegimeFeed가 소비). 내부 import: **v3_trader.execution.kis_order_records._to_float**
(이동 후 engine→v3_trader 과도기 backward ref·순환 0 검증됨·후속 KIS stack 승격서 해소).

## 직접 소비처 (2)
- **engine/market_context/kospi_regime_feed.py:32**(이미 engine) → 이동 시 그 과도기 ref **engine→engine 해소**.
- tests/unit/test_kospi_regime.py:15.
- order-path 직접 소비 없음(kospi_regime_feed가 parse만 호출).

## 방식
1. `git mv v3_trader/execution/kis_index_records.py engine/market_context/kis_index_records.py`.
2. 재배선 `v3_trader.execution.kis_index_records` → `engine.market_context.kis_index_records`(dot+패키지+슬래시).
   ⚠️ 자기 import(kis_order_records._to_float)는 재배선 안 함(v3_trader.execution 유지=과도기).
3. 로직 변경 0.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·parse div0/None·_finite_positive·OHLCV 음수/0·순환 0).

## 완료 (Stage 4 마지막 · 커밋 예정)
- 이동: kis_index_records.py `git mv` v3_trader/execution → engine/market_context(R100 SHA-256 동일). 로직 변경 0.
- 재배선: 소비처 2(kospi_regime_feed:32·test). **kospi_regime_feed 과도기 ref engine→engine 해소**. 자기 import
  kis_order_records._to_float 과도기 유지(순환 0).
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(2 import-order). Codex 적대검수 **clean** — R100 SHA-256·
  잔여 0·순환 0·계약 가드(빈/누락 output2→[]·OHLC 양수·volume non-neg·날짜 오름차순·feed lookahead b.date<td).
- ⇒ **03 market_context stage 종료(8/8)**. 다음 = 04 ranking 진입.
