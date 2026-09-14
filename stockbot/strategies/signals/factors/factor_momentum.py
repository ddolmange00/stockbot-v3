"""Re-export 셔틀 — 잔차/동적 모멘텀 순수 수학의 SSOT 는 커널로 승격했다.

**실체 = :mod:`trade.shared.quant.factor_momentum`** (DK-18 S11-f, 2026-09-05). 이 파일은 계산도
상수도 소유하지 않고 그 커널 모듈의 **같은 객체**를 그대로 내보낸다.

승격 사유(원칙 B — root cause): 이 수학은 stdlib 만 쓰는 순수 함수인데 KR **전략 계층**에 있었다.
``us_trade/`` 는 계층 경계(``tests/unit/test_us_layer_boundary.py`` — ``trade.strategy`` import 금지)
때문에 그것을 부를 수 없어, US 어댑터가 ①계산 함수를 생성자로 주입받고 ②태그 문자열을 리터럴로
복제하고 ③``date_align`` 사본을 두는 3중 이원화를 안고 있었다. 위치가 원인이었으므로 위치를 고쳤다
(``sector_rs`` 선례 = KR 엔진 기원이지만 커널에 있어 US 가 그대로 재사용).

이 셔틀을 남기는 이유는 **경로 호환 하나**다. 프로덕션 소비자(``krx_factor_provider`` ·
``enrich.momentum`` · ``build_company_analysis``)는 S11-f 에서 전부 커널 경로로 재배선했고, 현재
이 경로를 쓰는 것은 승격 전부터 이 자리에서 수학을 검증해 온 단위 테스트뿐이다
(``test_factor_momentum`` · ``test_krx_factor_provider`` · ``test_scan_orchestrator``) — 그 테스트가
그대로 통과하는 것이 승격의 무회귀 증거라 경로를 유지한다. 새 코드는 커널을 직접 import 한다.
동일성 락 = ``tests/unit/test_factor_momentum.py`` 의 ``test_legacy_path_reexports_the_kernel_objects``.
"""
from __future__ import annotations

# 커널의 공개 이름 전량(``__all__``) + 내부 헬퍼 7종. 헬퍼까지 태우는 이유는 승격 전부터 이 경로로
# OLS·연율 변동성·env prior 를 **직접** 검증하던 단위 테스트(``test_factor_momentum.py``)가 있어
# 그것도 경로 호환의 일부이기 때문이다. noqa F401 = 재수출 전용 import(헬퍼는 ``__all__`` 밖).
from stockbot.market_data.factor_momentum import (  # noqa: F401
    FACTOR_DOWN_DAYS_MIN_ENV,
    MARKET_RISK_MIN_OBS,
    MARKET_RISK_WINDOW_DAYS,
    TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
    TAG_DYNAMIC_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER,
    DynamicMomentumParams,
    DynamicMomentumSignal,
    MarketRiskSignal,
    ResidualMomentumParams,
    ResidualMomentumSignal,
    ResidualMomentumValue,
    _annualized_std,
    _env_min_down_days,
    _finite,
    _ols_alpha_beta,
    _pct_changes,
    _percentile_rank,
    _rolling_beta,
    compute_dynamic_momentum_map,
    compute_dynamic_momentum_value,
    compute_market_risk,
    compute_residual_momentum_map,
    compute_residual_momentum_value,
    date_align,
)

__all__ = [
    "FACTOR_DOWN_DAYS_MIN_ENV",
    "MARKET_RISK_MIN_OBS",
    "MARKET_RISK_WINDOW_DAYS",
    "TAG_COUNTER_TREND_LAGGARD",
    "TAG_COUNTER_TREND_LEADER",
    "TAG_DYNAMIC_MOMENTUM_LAGGARD",
    "TAG_DYNAMIC_MOMENTUM_LEADER",
    "TAG_RESIDUAL_MOMENTUM_LAGGARD",
    "TAG_RESIDUAL_MOMENTUM_LEADER",
    "DynamicMomentumParams",
    "DynamicMomentumSignal",
    "MarketRiskSignal",
    "ResidualMomentumParams",
    "ResidualMomentumSignal",
    "ResidualMomentumValue",
    "compute_dynamic_momentum_map",
    "compute_dynamic_momentum_value",
    "compute_market_risk",
    "compute_residual_momentum_map",
    "compute_residual_momentum_value",
    "date_align",
]
