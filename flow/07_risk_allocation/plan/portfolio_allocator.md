# 구현계획 — risk/portfolio_allocator (← engine.shared.quant/portfolio_allocator)

> Stage 07 capital 2/2 **마지막**. Allocator(cross-candidate 자본배분 cap-dict·measure-first·SHADOW) engine-내 이동.
> 완료 시 07 stage 종료. 자료조사: 기존 substrate research(flow/07 bc48b0a·a8ef013·cc0982c·18c5e61) 참조 + 코드분석.

## 대상
`portfolio_allocator.py`(248줄·engine.shared.quant): AllocationCap·AllocationPlan·allocate_portfolio·LiquidityCap·
compute_liquidity_cap. 내부 import: engine.shared.quant.{risk_metrics[drawdown_throttle]·slippage[square_root_impact_bps]}
(engine.shared.quant 잔류·forward dep). 순환 0(risk_metrics/slippage가 engine.risk 역참조 0). **미배선 measure-first
substrate**(SHADOW 배선=attended·이동만·제거 금지). 임계 동결(원칙 G).

## 소비처
- test_quant_portfolio_allocator:7만(production 미배선). ⚠️ test_measure_first_substrate_present에 **portfolio_allocator
  참조 없음**(확인)=inventory 경로 갱신 불요. order-path 아님(plain Codex).

## 방식
1. `git mv engine/shared/quant/portfolio_allocator.py engine/risk/portfolio_allocator.py`(engine-내·flat).
2. 재배선 `engine.shared.quant.portfolio_allocator` → `engine.risk.portfolio_allocator`(dot+슬래시). risk_metrics/slippage 잔류.
3. 로직 변경 0.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + Codex(이동 순수성·순환 0·allocate div0/None·cap 불변·measure-first inert).

## 완료 (Stage 07 마지막 · 커밋 예정)
- 이동: portfolio_allocator.py `git mv` engine/shared/quant → engine/risk(engine-내·R100 SHA-256 cmp_exit=0·248줄). 로직 변경 0.
  재배선 소비처 1(test). risk_metrics/slippage 잔류(engine.shared.quant·forward dep).
- 검증: import smoke OK · pytest 4331 회귀 0 · ruff clean. Codex 적대검수 **clean** — R100·잔여 0·순환 0·measure-first inert·
  계약 fail-loud(0예산→0cap·빈ranked→빈plan·중복심볼/ADV0/NaN→ValueError)·20 passed.
- ⇒ **07 risk_allocation stage 종료**(risk·sizing·capital_accounting·portfolio_allocator ✅).
