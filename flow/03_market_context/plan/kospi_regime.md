# 구현계획 — market_context/kospi_regime (← v3_trader/activation/kospi_regime)

> Stage 4. KOSPI 지수 regime state machine(코호트 LABEL·NOT a gate) byte-identical 이동. 첫 v3_trader→engine 이동.
> 자료조사: 기존 substrate research `flow/03_market_context/research/market_regime_substate.md`(보존·참조) + 코드분석.

## 대상
`kospi_regime.py`(214줄·자기완결, 내부 import 0): KospiRegimeState(StrEnum)·KospiRegimeStateParams·KospiRegime·
compute_kospi_regime·_raw_state·classify_kospi_state·_most_recent_dwell_run. KOSPI 지수 일봉 → bull/bear/sideways
state + dwell. **코호트 LABEL 전용**(kospi_trend_ok 게이트 삭제 후 보존·NOT a trading gate). 임계 동결(원칙 G).

## 직접 소비처 (5)
- `v3_trader/execution/kospi_regime_feed.py:25`(다음 유닛·아직 v3_trader) — import 경로 재배선.
- tests: test_kospi_regime·test_kospi_regime_feed(2)·test_kospi_regime_state·test_order_loop_entry:255.
- ⚠️ **order_loop.py/observe_loop.py는 KospiRegimeFeed(feed)를 소비·이 모듈 직접 import 아님 → 이 이동서 무변경**.

## 방식
1. `git mv v3_trader/activation/kospi_regime.py engine/market_context/kospi_regime.py`.
2. 재배선 `v3_trader.activation.kospi_regime` → `engine.market_context.kospi_regime`(dot+패키지+슬래시).
3. 로직 변경 0. StrEnum 값 불변(footgun 신규 도입 없음).

## 검증
pytest 4329 회귀 0 + ruff + import smoke + **/codex-safety**(order-path 인접: feed→order_loop) + Codex(이동 순수성·div0/None·dwell run lookahead).

## 완료 (Stage 4 · 커밋 예정)
- 이동: kospi_regime.py `git mv` v3_trader/activation → engine/market_context(R100·첫 v3_trader→engine). 로직 변경 0.
- 재배선: 5 소비처(kospi_regime_feed:25 + 4 test). order_loop.py/observe_loop.py **무변경 확인**(feed 소비·이 모듈 직접 import 아님).
- 검증: import smoke OK(order_loop intact) · pytest 4329 회귀 0 · ruff clean(1 import-order).
- **Codex /codex-safety(xhigh) clean** — order-path 무변경(regime=order_loop:1913/2890·observe:617 report LABEL only,
  activation signal/gate 아님)·feed import-only·R100·StrEnum 값 byte-identical("bull"/"sideways"/"bear")·순환 없음·
  lookahead 없음(classify closes[:end]·dwell past-only)·div0/None 가드(window<1 fail-loud·부족봉 None).
