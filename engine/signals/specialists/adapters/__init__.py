"""Adapters: daily-bar archetype detectors → SpecialistVote (specialist 엔진 어댑터 레이어).

원래 단일 adapters.py(936줄·37함수)를 2026-06-14 도메인 서브모듈 패키지로 분할(대표님 god-file 정리).
공개 API(33개 *_engine 함수)는 이 __init__이 재노출 — specialist_runner 등 소비처 import 경로 불변.
서브모듈: cohort·chart_patterns·breakout_volume·reversion + _helpers(package-private 공유). 동작 불변
(NOT_EVALUATED/EVALUATED_FALSE 정직상태·family={}).
"""
from engine.signals.specialists.adapters.breakout_volume import (
    bb_squeeze_engine,
    gap_up_continuation_engine,
    gapdown_reclaim_engine,
    momentum_breakout_engine,
    oversold_reversal_engine,
    pocket_pivot_engine,
    pullback_52w_engine,
    ttm_squeeze_engine,
    volume_dryup_engine,
    volume_money_surge_engine,
)
from engine.signals.specialists.adapters.chart_patterns import (
    ascending_triangle_engine,
    bull_flag_engine,
    bull_pennant_engine,
    cup_handle_engine,
    descending_triangle_engine,
    double_bottom_engine,
    double_top_engine,
    falling_wedge_engine,
    head_shoulders_top_engine,
    inverse_head_shoulders_engine,
    island_bottom_engine,
    price_channel_engine,
    rectangle_breakout_engine,
    rounding_bottom_engine,
    symmetrical_triangle_engine,
    triple_bottom_engine,
    vcp_engine,
)
from engine.signals.specialists.adapters.cohort import (
    fibonacci_levels_engine,
    limit_up_engine,
    ma_levels_engine,
    overhead_supply_engine,
    reversal_confirmation_engine,
    trend_state_engine,
    weekly_levels_engine,
)
from engine.signals.specialists.adapters.reversion import (
    anchored_vwap_engine,
    connors_rsi_engine,
    mtf_confluence_engine,
    tail_reversion_engine,
)

__all__ = [
    "anchored_vwap_engine",
    "ascending_triangle_engine",
    "bb_squeeze_engine",
    "bull_flag_engine",
    "bull_pennant_engine",
    "connors_rsi_engine",
    "cup_handle_engine",
    "descending_triangle_engine",
    "double_bottom_engine",
    "double_top_engine",
    "falling_wedge_engine",
    "fibonacci_levels_engine",
    "gap_up_continuation_engine",
    "gapdown_reclaim_engine",
    "head_shoulders_top_engine",
    "inverse_head_shoulders_engine",
    "island_bottom_engine",
    "limit_up_engine",
    "ma_levels_engine",
    "momentum_breakout_engine",
    "mtf_confluence_engine",
    "overhead_supply_engine",
    "oversold_reversal_engine",
    "pocket_pivot_engine",
    "price_channel_engine",
    "pullback_52w_engine",
    "rectangle_breakout_engine",
    "reversal_confirmation_engine",
    "rounding_bottom_engine",
    "symmetrical_triangle_engine",
    "tail_reversion_engine",
    "trend_state_engine",
    "triple_bottom_engine",
    "ttm_squeeze_engine",
    "vcp_engine",
    "volume_dryup_engine",
    "volume_money_surge_engine",
    "weekly_levels_engine",
]
