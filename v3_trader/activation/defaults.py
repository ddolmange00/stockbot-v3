"""Default activation configuration grounded in V2/V2_1 trade logic.

DEFAULT_CORROBORATION_MAP: for each candidate_type, the single activation condition that best
confirms an RVOL-borderline (SOFT_ZONE) setup is real.  Each pairing is grounded in that setup's
trade thesis and the V2 directional logic that backs it (Quant Researcher review, 2026-05-29):

    INTRADAY_MOMENTUM -> vwap_control   momentum chase is real only above VWAP (V2 blocks
                                        thin chase: drift + RVOL<1.0).
    INTRADAY_ORB      -> orb_hold       the break holding the opening range is the thesis
                                        (orb_scanner rvol>2.0 + OR-hold).
    INTRADAY_VWAP     -> vwap_control   a VWAP-reclaim lives or dies on holding VWAP.
    SWING_BREAKOUT    -> level_respect  validity = clean break/hold of resistance, not volume.
    SWING_PULLBACK    -> level_respect  thesis = price respecting support on the retest.
    SWING_TREND       -> kospi_trend_ok  multi-day trend depends on the broad KOSPI regime
                                        (index above 20-day MA + positive 20-day return).
    EVENT_DRIVEN      -> catalyst_confirm  the setup IS the catalyst.
    GAP_FOLLOW        -> pre_range_hold  gap continuation needs the premarket range to hold.

spread_ok and sector_alignment are deliberately NOT used as corroborators: spread_ok is a
liquidity-hygiene gate (already a risk-engine hard block) and sector_alignment is too coarse
to confirm a same-day borderline entry.
"""
from __future__ import annotations

DEFAULT_CORROBORATION_MAP: dict[str, str] = {
    "INTRADAY_MOMENTUM": "vwap_control",
    "INTRADAY_ORB": "orb_hold",
    "INTRADAY_VWAP": "vwap_control",
    "SWING_BREAKOUT": "level_respect",
    "SWING_PULLBACK": "level_respect",
    "SWING_TREND": "kospi_trend_ok",
    "EVENT_DRIVEN": "catalyst_confirm",
    "GAP_FOLLOW": "pre_range_hold",
}
