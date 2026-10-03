# stockbot/risk — 판정 입력 모델·포트폴리오 게이트 함수 (측정 소비자용 잔존)

진입 리스크 판정·kill·pause·trading arm 의 정본은 Rust(`stock-host` 러너·`stock-position`·`stock-execd`)다.
Python 리스크 엔진(`risk_engine.py`)·kill switch·trading arm·entry freeze·stale guard·포트폴리오 배분기·
회고 의제 원장은 구 러너·구 데스크 export 와 함께 STR-25 에서 삭제됐고, 그 이름은
`stockbot/shared/legacy_retirement.py` `RETIRED_MODULES` 에 남아 컷오버 뒤 import 가 거부된다.

## 1. 남은 모듈

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `models.py` | `HardBlockCode`·`SoftPenaltyCode`·`RiskContext`·`PortfolioState`·`SoftPenalty`·`RiskResult` | `entry`(구 진입 판정 경로 — 측정·분석 재현) |
| `portfolio_gates.py` | `daily_loss_breached()`·`cumulative_drawdown_breached()`·`gross_exposure_breached()`·`portfolio_heat_breached()`·`stop_width_breached()`·`rr_too_low()`·`risk_flag_blocked()`·`stale_danger_zone()`·`symbol_notional_cap_breached()`·`unrealized_mark_krw()` | `portfolio.equity_curve`(측정) |

## 2. 계약

- 이 패키지에는 발주·차단 권한이 없다. 매매 판단 계층(`strategies`·`entry`·`scenario`·`position`·`risk`)은 LLM 모듈을 import 하지 않는다(`tests/unit/test_llm_boundary.py`).
- 순수 함수다(I/O 0). 상태 파일은 없다.

## 3. 테스트

`tests/unit/test_s0d_phase2_min_rr.py`(`rr_too_low`) 외 `entry` 경로 테스트가 모델을 쓴다.

관련 문서: `../../ARCHITECTURE.md` §3·§5 · `../../STRATEGY.md` §8.
