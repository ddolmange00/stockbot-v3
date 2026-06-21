# flow/07 Allocator 구현계획 — portfolio_allocator pure (substrate-first)

> 자료조사 SSOT = research/allocator_methodology.md. skeleton 결정 D/C0-6/CX-3. 이 문서 = 함수 명세·순서.

## ① portfolio_allocator pure (이번 — order_loop 무접촉 substrate)
- `common/quant/portfolio_allocator.py`: `AllocationCap`·`AllocationPlan` + `allocate_portfolio`.
- 초기 로직 = **총 R 예산 + drawdown throttle + ranked-priority passthrough**. SHADOW(`shadow_only=True`).
  - `throttle = drawdown_throttle(drawdown_pct).multiplier`(risk_metrics 재사용).
  - `budget_R = equity * portfolio_risk_budget_pct/100 * throttle`.
  - `remaining = max(0, budget_R - open_risk_krw)`.
  - ranked 순서대로 `cap_risk = min(base_risk, remaining)`; remaining 소진 → 하위 cap 축소/0(budget_constrained).
  - `cap_notional = base_notional * (cap_risk/base_risk)`(비례 축소).
- **primitive 입력**(equity·open_risk·candidate_risks[(symbol,base_risk,base_notional) ranked]·drawdown) —
  common 단방향. capital_accounting(gross)·sector/corr/liquidity/regime은 후속(measure 후·optional).

## ② capital_accounting 추출 (다음·order-path byte-identity·검수 최상·attended)
- `_compute_gross_exposure`(order_loop.py:1868) → 공유 순수모듈(Risk·Allocator·report 공유, CX-3 선결).

## ③~⑥ (게이트/후속)
③ entry would_allocate 기록(SHADOW·order-path 게이트) ④ sector/corr/liquidity/regime substrate
⑤ ord_psbl_cash buying-power ⑥ forward verdict 후 fractional Kelly·vol targeting.

## 불변식 (원칙 G)
- pure·primitive 입력. SHADOW(랭킹/주문 무영향·소비자 미배선). 초기 임계(budget·throttle) 측정 후 튜닝.
- ranked-priority: 상위 후보 우선 budget 소진(equal-R 아닌 ranking 존중). cap_risk = min(base, remaining).
- honest: 결손/non-finite 입력 fail-loud(house style). reason_codes로 cap 근거 투명화.
