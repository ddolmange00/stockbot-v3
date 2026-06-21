# 구현계획 — risk/capital_accounting (← trader/runtime/capital_accounting)

> Stage 07 capital. gross 노출 SSOT(_compute_gross_exposure 추출본 cc3e64c) byte-identical 이동. ⚠️order-path→/codex-safety.
> 자료조사: 코드분석. 07/capital 2모듈 중 첫째(다음=portfolio_allocator).

## 대상
`capital_accounting.py`(112줄): GrossExposure·compute_gross_exposure. 내부 import: engine.shared.kis.order_records(Holding·이미
engine) + **과도기 backward ref**: v3_trader.feed.models(PriceSnapshot)·v3_trader.runtime.position_store(OpenBuyIntent)·순환 0 검증.
gross SSOT(Allocator 선결). 임계 동결.

## 직접 소비처 (order-path)
- **order_loop.py:145**(compute_gross_exposure)·test_gross_exposure:12.

## 방식
1. `git mv v3_trader/runtime/capital_accounting.py engine/risk/capital_accounting.py`(flat·engine/risk 기존).
2. 재배선 `v3_trader.runtime.capital_accounting` → `engine.risk.capital_accounting`(dot+슬래시). feed/position_store 과도기 유지.
3. 로직 변경 0.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh)**(order_loop import 변경·gross 계산[managed+held+open_buys·
last_price fallback]·RG-M2 cap invariant·동작 불변) + 순환 0.

## 완료 (Stage 07 capital 1/2 · 커밋 예정)
- 이동: capital_accounting.py `git mv` v3_trader/runtime → engine/risk(byte-identical cmp_exit=0·112줄). 로직 변경 0.
  재배선 소비처(order_loop:145·test). feed.models/position_store 과도기 backward ref 유지(순환 0).
- 검증: import smoke OK · pytest 4331 회귀 0 · ruff clean(2 import-order). Codex /codex-safety(xhigh) **clean** —
  order-path import-only·gross 계산 불변(managed/held/open_buys·last_price fallback·per-symbol MAX·빈 가드)·순환 0·14 passed.
## 다음
portfolio_allocator(substrate·이동만)→07 종료.
