# 구현계획 — market_context/kospi_regime_feed (← v3_trader/execution/kospi_regime_feed)

> Stage 4. KOSPI regime 거래일-인지 라이브 feed(KIS 지수 일봉 → KospiRegime stale 판정) byte-identical 이동.
> 자료조사: 코드분석(이동 mechanical) + 기존 market_regime_substate.md 참조.

## 대상
`kospi_regime_feed.py`(246줄): KospiRegimeFeed(class). 내부 import:
- engine.market_context.kospi_regime(이미 이동·engine.*)·engine.shared.utils.time_utils(engine.*) — 무변경.
- **v3_trader.execution.kis_client**(KisReadOnlyClient·KisApiError)·**v3_trader.execution.kis_index_records**
  (parse_index_daily_bars) — 이동 후 engine→v3_trader **과도기 backward ref**(순환 0 검증됨). kis_index_records=다음
  유닛서 해소·kis_client=후속 KIS read-only stack 승격(architecture.md)서 해소.

## 직접 소비처 (3)
- **order_loop.py:108·observe_loop.py:81**(KospiRegimeFeed import) → **order-path 실변경** → /codex-safety 필수.
- test_kospi_regime_feed.py:13.

## 방식
1. `git mv v3_trader/execution/kospi_regime_feed.py engine/market_context/kospi_regime_feed.py`.
2. 재배선 `v3_trader.execution.kospi_regime_feed` → `engine.market_context.kospi_regime_feed`(dot+패키지+슬래시).
   ⚠️ 모듈 자기 import(kis_client·kis_index_records)는 **재배선 안 함**(v3_trader.execution 유지=과도기).
3. 로직 변경 0. order_loop/observe_loop은 import 경로만 변경·KospiRegimeFeed 계약·사용 동일.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + **/codex-safety(xhigh)**(order_loop/observe_loop import 변경=order-path) + 순환 0.

## 완료 (Stage 4 · 커밋 예정)
- 이동: kospi_regime_feed.py `git mv` v3_trader/execution → engine/market_context(R100 SHA-256 동일). 로직 변경 0.
- 재배선: 소비처 3(order_loop:108·observe_loop:81·test). 자기 import(kis_client·kis_index_records)는 과도기 v3_trader.execution 유지.
- order-path: order_loop/observe_loop diff = **import 경로 1줄뿐**(ruff engine.* 재정렬)·KospiRegimeFeed 계약·동작 동일.
- 검증: import smoke OK(order/observe_loop intact) · pytest 4329 회귀 0 · ruff clean(3 import-order).
- **Codex /codex-safety(xhigh) clean** — R100 SHA-256·order-path import-only·순환 0(과도기 ref만·kis_*가 market_context 역참조 0)·
  div0/None 가드(빈 응답/parse 실패→None·KisApiError catch→None·stale calendar-우선 None+alert).
