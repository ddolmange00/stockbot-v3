# 구현계획 — risk/risk_sizer (← trader/position/risk_sizer) ★D14

> Stage 07 sizing. 포지션 사이저(SL폭↔수량 역비례·1R 리스크) byte-identical 이동. ⚠️order-path→/codex-safety.
> ★D14: 물리 폴더는 position이나 역할=sizing→07 risk. 자료조사: 코드분석.

## 대상
`risk_sizer.py`(297줄·단일파일·자기완결, engine.shared.utils.logging만): RiskSizer·SizingParams·SizingResult·
classify_market_cap_tier. 순환 0. SL폭↔수량 역비례·1R 동결(원칙 G).

## 직접 소비처 (order-path)
- **order_loop.py:144**(RiskSizer·SizingParams·classify_market_cap_tier)·entry_decider:47·orchestrator:83·observe_loop:95·
  **position/__init__.py:14**(re-export RiskSizer·SizingParams·SizingResult→engine.risk.risk_sizer로 repoint)·test 4.

## 방식
1. `git mv v3_trader/position/risk_sizer.py engine/risk/risk_sizer.py`(flat·engine/risk 기존).
2. 재배선 `v3_trader.position.risk_sizer` → `engine.risk.risk_sizer`(dot+슬래시). position/__init__ re-export도 repoint(cross-package).
3. 로직 변경 0.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh)**(order_loop import 변경·RiskSizer 계약·SL↔수량 역비례·1R 동결·동작 불변) + 순환 0.

## 완료 (Stage 07 · 커밋 예정)
- 이동: risk_sizer.py `git mv` v3_trader/position → engine/risk(R100 SHA256 동일·297줄). 로직 변경 0. 재배선 소비처(order_loop:144·
  entry_decider·orchestrator·observe_loop·position/__init__ re-export repoint·test 4).
- 검증: import smoke OK(order_loop+position re-export intact) · pytest 4331 회귀 0 · ruff clean(8 import-order).
- **Codex /codex-safety(xhigh) clean** — R100 SHA256·order-path import-only·SL↔수량 역비례+1R 고정(qty×per_share_risk 불변)·
  tier 경계 불변·div0/None/음수 가드·position re-export 정확(`from v3_trader.position import RiskSizer` 동일 객체).
## 다음
07/capital(capital_accounting·portfolio_allocator).
