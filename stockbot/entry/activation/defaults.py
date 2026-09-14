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
    SWING_TREND       -> level_respect  trend-follow entry is a pullback to support (the watcher
                                        reads SWING_TREND_FOLLOW as support-based); a borderline-
                                        volume entry confirms on price respecting its support, NOT
                                        the broad market regime. (2026-06-13 대표님 지침: 시장
                                        레짐은 소프트 가중치이지 게이트가 아니다 — 이전 corroborator
                                        였던 kospi_trend_ok는 숨은 잔여 regime 게이트였다.)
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
    "SWING_TREND": "level_respect",  # 2026-06-13: regime은 게이트 아님(소프트 가중치) — setup 레벨로 corroborate
    # ⚠️ 도달 불가(2026-07-06 검수 MINOR-5·F13-c 파생): rvol>=5.0(EVENT_DRIVEN) ⇒ rvol>=1.5
    # (INTRADAY_ORB) 라 EVENT_DRIVEN 이 존재하면 항상 ORB 가 공존하고 CANDIDATE_TYPE_ORDER 상
    # 앞서 primary([0])가 된다 → 이 행은 현 분류기 임계에선 발화하지 않는다(임계 변경 시 부활 —
    # 삭제 아닌 주석 lock·§3-J 침묵 금지). 구 코드순 시절엔 역으로 이 행이 항상 이겨 catalyst_confirm
    # 이 영구-NA dead corroborator 였다(S08 이전).
    "EVENT_DRIVEN": "catalyst_confirm",
    "GAP_FOLLOW": "pre_range_hold",
}
