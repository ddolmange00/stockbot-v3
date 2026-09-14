"""Tests for daily-structure specialist adapters + their registration/routing (A-0).

The adapters' job is MAPPING (detector result -> SpecialistVote), not detection, so the
mapping branches are tested by injecting controlled real result dataclasses
(monkeypatching the module-level detector). The three honest states must stay distinct:
NOT_EVALUATED (no/short history) vs EVALUATED_FALSE (sufficient data, no pattern) vs
DETECTED. One real end-to-end VCP case (no mock) proves the whole detector->adapter chain.

Invariants enforced here:
* family_scores is ALWAYS empty (zero ranking influence until forward calibration, §6.7).
* key_levels / allowed_playbooks / activation_conditions use ONLY candidate-schema
  whitelist values (so the written candidate file validates).
* missing data never masquerades as "no pattern".
"""
from __future__ import annotations

import pytest

from stockbot.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS, PLAYBOOKS
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.route import engine_router
from stockbot.strategies.signals.route.specialist_runner import run_specialist
from stockbot.strategies.signals.specialists import adapters
from stockbot.strategies.signals.specialists.adapters import (
    breakout_volume as _bv_engines,
)
from stockbot.strategies.signals.specialists.adapters import (
    chart_patterns as _cp_engines,
)
from stockbot.strategies.signals.specialists.adapters import (
    reversion as _rev_engines,
)
from stockbot.strategies.signals.specialists.gapdown import GapdownResult
from stockbot.strategies.signals.specialists.momentum import PocketPivotResult
from stockbot.strategies.signals.specialists.oversold import OversoldResult
from stockbot.strategies.signals.specialists.pullback import PullbackResult
from stockbot.strategies.signals.specialists.squeeze import BBSqueezeResult, TTMSqueezeResult
from stockbot.strategies.signals.specialists.tail_reversion import TailReversionResult
from stockbot.strategies.signals.specialists.vcp import VcpResult
from stockbot.strategies.signals.specialists.volume_surge import VolumeSurgeResult

# --------------------------------------------------------------------------- #
# helpers
# --------------------------------------------------------------------------- #

def _bar() -> BarData:
    return BarData(
        symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _classified(history: tuple[DailyBar, ...] | None) -> ClassifiedCandidate:
    scout = ScoutResult(symbol="X", bar=_bar(), scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_BREAKOUT"], completed_daily_history=history,
    )


def _short_history() -> tuple[DailyBar, ...]:
    """A valid-but-too-short series (< every detector's min_bars) → detector None."""
    return tuple(
        DailyBar(f"d{i}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(10)
    )


def _vcp_result(**over) -> VcpResult:
    base = {
        "is_vcp": True, "near_pivot": True, "state": "near_pivot",
        "pivot_price": 205.0, "pivot_distance_pct": 0.02, "base_high": 210.0,
        "base_low": 185.0, "base_length_bars": 40, "contraction_count": 2,
        "contraction_depths": [0.12, 0.08], "monotone_violations": 0,
        "final_depth_pct": 0.08, "dryup_ratio": 0.5, "volume_baseline": 1000.0,
        "final_pullback_volume": 400.0, "ma_fast": 200.0, "ma_slow": 180.0,
        "ma_slow_slope_pct": 0.05, "close_vs_52w_high_pct": -0.02,
        "close_vs_52w_low_pct": 1.0, "limit_like_bar_count": 0, "large_gap_count": 0,
        "reasons": [],
    }
    base.update(over)
    return VcpResult(**base)


def _oversold_result(**over) -> OversoldResult:
    base = {
        "is_oversold_reversal": True, "rsi": 25.0, "rsi_fast": 10.0,
        "reversal_candle": True, "in_uptrend": True, "near_support": True,
        "support_distance_pct": 0.03, "recent_low": 190.0, "capitulation_vrat": 3.0,
        "ma_long": 180.0, "reasons": [],
    }
    base.update(over)
    return OversoldResult(**base)


def _gapdown_result(**over) -> GapdownResult:
    base = {
        "is_gapdown_reclaim": True, "gap_pct": -0.04, "green": True,
        "range_recovery_frac": 0.7, "reclaimed_prior_close": True, "vrat": 2.5,
        "in_uptrend": True, "ma_long": 180.0, "reasons": [],
    }
    base.update(over)
    return GapdownResult(**base)


# --------------------------------------------------------------------------- #
# NOT_EVALUATED — missing / insufficient data is never "no pattern"
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize(
    "engine,prefix",
    [
        (adapters.vcp_engine, "VCP"),
        (adapters.oversold_reversal_engine, "OVERSOLD_REVERSAL"),
        (adapters.gapdown_reclaim_engine, "GAPDOWN_RECLAIM"),
        (adapters.bb_squeeze_engine, "BB_SQUEEZE"),
        (adapters.ttm_squeeze_engine, "TTM_SQUEEZE"),
        (adapters.volume_money_surge_engine, "VOLUME_SURGE"),
        (adapters.pullback_52w_engine, "PULLBACK_52W"),
        (adapters.tail_reversion_engine, "TAIL_REVERSION"),
    ],
)
def test_no_history_is_not_evaluated(engine, prefix):
    vote = engine(_classified(None))
    assert vote.votes == [f"{prefix}_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert vote.family_scores == {}
    assert vote.key_levels == {}
    assert vote.allowed_playbooks == []
    assert vote.activation_conditions == []


@pytest.mark.parametrize(
    "engine,prefix",
    [
        (adapters.vcp_engine, "VCP"),
        (adapters.oversold_reversal_engine, "OVERSOLD_REVERSAL"),
        (adapters.gapdown_reclaim_engine, "GAPDOWN_RECLAIM"),
        (adapters.bb_squeeze_engine, "BB_SQUEEZE"),
        (adapters.ttm_squeeze_engine, "TTM_SQUEEZE"),
        (adapters.volume_money_surge_engine, "VOLUME_SURGE"),
        (adapters.pullback_52w_engine, "PULLBACK_52W"),
        (adapters.tail_reversion_engine, "TAIL_REVERSION"),
    ],
)
def test_short_history_is_not_evaluated(engine, prefix):
    vote = engine(_classified(_short_history()))
    assert vote.votes == [f"{prefix}_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY"]
    assert vote.family_scores == {}
    assert vote.allowed_playbooks == []


# --------------------------------------------------------------------------- #
# EVALUATED_FALSE — sufficient data, no pattern (mapping via injected result)
# --------------------------------------------------------------------------- #

def test_vcp_evaluated_false(monkeypatch):
    monkeypatch.setattr(_cp_engines, "detect_vcp", lambda *a, **k: _vcp_result(is_vcp=False))
    vote = adapters.vcp_engine(_classified(_short_history()))
    assert vote.votes == ["VCP_EVALUATED_FALSE"]
    assert vote.allowed_playbooks == []
    assert vote.key_levels == {}
    assert vote.family_scores == {}


def test_oversold_evaluated_false(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_oversold_reversal",
        lambda *a, **k: _oversold_result(is_oversold_reversal=False),
    )
    vote = adapters.oversold_reversal_engine(_classified(_short_history()))
    assert vote.votes == ["OVERSOLD_REVERSAL_EVALUATED_FALSE"]
    assert vote.allowed_playbooks == []


def test_gapdown_evaluated_false(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_gapdown_reclaim",
        lambda *a, **k: _gapdown_result(is_gapdown_reclaim=False),
    )
    vote = adapters.gapdown_reclaim_engine(_classified(_short_history()))
    assert vote.votes == ["GAPDOWN_RECLAIM_EVALUATED_FALSE"]
    assert vote.allowed_playbooks == []


# --------------------------------------------------------------------------- #
# DETECTED — precise field mapping (via injected result)
# --------------------------------------------------------------------------- #

def test_vcp_detected_mapping(monkeypatch):
    monkeypatch.setattr(
        _cp_engines, "detect_vcp",
        lambda *a, **k: _vcp_result(is_vcp=True, near_pivot=True, state="near_pivot",
                                    pivot_price=205.0, base_low=185.0),
    )
    vote = adapters.vcp_engine(_classified(_short_history()))
    assert "VCP_DETECTED" in vote.votes
    assert "VCP_STATE_NEAR_PIVOT" in vote.votes
    assert "VCP_NEAR_PIVOT" in vote.votes
    assert vote.key_levels == {"resistance": 205.0, "support": 185.0}
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert set(vote.activation_conditions) == {"level_respect", "rvol_confirm"}
    assert vote.family_scores == {}  # zero ranking influence


def test_vcp_detected_forming_state_no_near_pivot(monkeypatch):
    monkeypatch.setattr(
        _cp_engines, "detect_vcp",
        lambda *a, **k: _vcp_result(is_vcp=True, near_pivot=False, state="forming"),
    )
    vote = adapters.vcp_engine(_classified(_short_history()))
    assert "VCP_STATE_FORMING" in vote.votes
    assert "VCP_NEAR_PIVOT" not in vote.votes


def test_vcp_detected_omits_nonpositive_levels(monkeypatch):
    monkeypatch.setattr(
        _cp_engines, "detect_vcp",
        lambda *a, **k: _vcp_result(is_vcp=True, pivot_price=0.0, base_low=0.0),
    )
    vote = adapters.vcp_engine(_classified(_short_history()))
    assert vote.key_levels == {}  # never write a non-positive level (schema rejects it)


def test_oversold_detected_mapping(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_oversold_reversal",
        lambda *a, **k: _oversold_result(is_oversold_reversal=True, recent_low=190.0),
    )
    vote = adapters.oversold_reversal_engine(_classified(_short_history()))
    assert vote.votes == ["OVERSOLD_REVERSAL_DETECTED"]
    assert vote.key_levels == {"support": 190.0}
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert vote.activation_conditions == ["level_respect"]
    assert vote.family_scores == {}


def test_oversold_connors_only_gets_cohort_stamp(monkeypatch):
    # a detection that qualified ONLY via the Connors alt path keeps the DETECTED tag (playbook
    # unchanged) and gains a QS-style provenance stamp for cohort separation.
    monkeypatch.setattr(
        _bv_engines, "detect_oversold_reversal",
        lambda *a, **k: _oversold_result(
            is_oversold_reversal=True, recent_low=190.0, via_classic=False, via_connors=True
        ),
    )
    vote = adapters.oversold_reversal_engine(_classified(_short_history()))
    assert vote.votes == ["OVERSOLD_REVERSAL_DETECTED", "OVERSOLD_CONNORS"]
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스


def test_oversold_classic_detection_has_no_stamp(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_oversold_reversal",
        lambda *a, **k: _oversold_result(
            is_oversold_reversal=True, via_classic=True, via_connors=False
        ),
    )
    vote = adapters.oversold_reversal_engine(_classified(_short_history()))
    assert vote.votes == ["OVERSOLD_REVERSAL_DETECTED"]


def test_gapdown_detected_mapping(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_gapdown_reclaim",
        lambda *a, **k: _gapdown_result(is_gapdown_reclaim=True),
    )
    vote = adapters.gapdown_reclaim_engine(_classified(_short_history()))
    assert vote.votes == ["GAPDOWN_RECLAIM_DETECTED"]
    assert vote.key_levels == {"support": pytest.approx(_short_history()[-1].low)}
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert vote.activation_conditions == ["rvol_confirm"]
    assert vote.family_scores == {}


def _bb_result(**over) -> BBSqueezeResult:
    base = {
        "is_bb_squeeze_breakout": True, "in_squeeze": True, "broke_out": True,
        "bb_width_yest": 0.02, "bb_width_pct10": 0.03, "bb_upper_yest": 205.0,
        "close": 210.0, "vrat": 3.0, "reasons": [],
    }
    base.update(over)
    return BBSqueezeResult(**base)


def _ttm_result(**over) -> TTMSqueezeResult:
    base = {
        "is_ttm_fire": True, "squeeze_on_yest": True, "fired_up": True,
        "momentum": 2.0, "momentum_pct": 1.0, "bb_mid": 198.0, "vrat": 3.0, "reasons": [],
    }
    base.update(over)
    return TTMSqueezeResult(**base)


def test_bb_squeeze_detected_mapping(monkeypatch):
    monkeypatch.setattr(_bv_engines, "detect_bb_squeeze", lambda *a, **k: _bb_result())
    vote = adapters.bb_squeeze_engine(_classified(_short_history()))
    assert vote.votes == ["BB_SQUEEZE_BREAKOUT_DETECTED"]
    assert vote.key_levels == {"resistance": 205.0}  # yesterday's upper band = breakout ref
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert vote.activation_conditions == ["level_respect", "rvol_confirm"]
    assert vote.family_scores == {}


def test_bb_squeeze_evaluated_false(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_bb_squeeze",
        lambda *a, **k: _bb_result(is_bb_squeeze_breakout=False, reasons=["no_breakout"]),
    )
    vote = adapters.bb_squeeze_engine(_classified(_short_history()))
    assert vote.votes == ["BB_SQUEEZE_EVALUATED_FALSE"]
    assert vote.key_levels == {}


def test_bb_squeeze_omits_nonpositive_resistance(monkeypatch):
    monkeypatch.setattr(_bv_engines, "detect_bb_squeeze", lambda *a, **k: _bb_result(bb_upper_yest=0.0))
    vote = adapters.bb_squeeze_engine(_classified(_short_history()))
    assert vote.key_levels == {}  # no fabricated level


def test_ttm_squeeze_detected_mapping(monkeypatch):
    monkeypatch.setattr(_bv_engines, "detect_ttm_squeeze", lambda *a, **k: _ttm_result())
    vote = adapters.ttm_squeeze_engine(_classified(_short_history()))
    assert vote.votes == ["TTM_SQUEEZE_FIRE_DETECTED"]
    assert vote.key_levels == {"support": 198.0}  # BB midline price sits above
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert vote.activation_conditions == ["rvol_confirm"]
    assert vote.family_scores == {}


def test_ttm_squeeze_evaluated_false(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_ttm_squeeze",
        lambda *a, **k: _ttm_result(is_ttm_fire=False, reasons=["weak_momentum"]),
    )
    vote = adapters.ttm_squeeze_engine(_classified(_short_history()))
    assert vote.votes == ["TTM_SQUEEZE_EVALUATED_FALSE"]


def _vsurge_result(**over) -> VolumeSurgeResult:
    base = {"is_money_surge": True, "green": True, "money_krw": 1.5e10,
            "vol_mult": 6.0, "surge_low": 49_500.0, "reasons": []}
    base.update(over)
    return VolumeSurgeResult(**base)


def _pullback_result(**over) -> PullbackResult:
    base = {"is_pullback_buy": True, "high_52w": 205.0, "ratio": 0.94, "rsi": 54.0,
            "ma_fast_value": 178.0, "ma_slow_value": 144.0, "in_stage2": True, "reasons": []}
    base.update(over)
    return PullbackResult(**base)


def _pocket_result(**over) -> PocketPivotResult:
    base = {"is_pocket_pivot": True, "close": 5_000.0, "cur_vol": 1_000_000.0,
            "max_down_vol": 400_000.0, "return_3m_pct": 12.0, "reasons": []}
    base.update(over)
    return PocketPivotResult(**base)


def _tailrev_result(**over) -> TailReversionResult:
    base = {"is_tail_reversion": True, "drop_pct": -6.0, "vrat": 4.0, "rsi": 12.0,
            "low_52w": 70.0, "above_floor": True, "reasons": []}
    base.update(over)
    return TailReversionResult(**base)


def test_pocket_pivot_detected_is_vote_only(monkeypatch):
    # pocket pivot은 clean한 진입 레벨이 없어 vote-only(playbook/activation/key_levels 없음).
    # support 없는 SWING_TREND_FOLLOW는 watcher에서 trigger=None → 영구 WATCH가 되는 dangling
    # 진입 계약이므로 gap_up_continuation 선례처럼 측정 태그만 emit(2026-06-11 음성경로 검증·Codex 교차).
    monkeypatch.setattr(_bv_engines, "detect_pocket_pivot", lambda *a, **k: _pocket_result())
    vote = adapters.pocket_pivot_engine(_classified(_short_history()))
    assert vote.votes == ["POCKET_PIVOT_DETECTED"]
    assert vote.allowed_playbooks == []
    assert vote.activation_conditions == []
    assert vote.key_levels == {}
    assert vote.family_scores == {}


def test_volume_surge_detected_mapping(monkeypatch):
    monkeypatch.setattr(_bv_engines, "detect_volume_money_surge", lambda *a, **k: _vsurge_result())
    vote = adapters.volume_money_surge_engine(_classified(_short_history()))
    assert vote.votes == ["VOLUME_MONEY_SURGE_DETECTED"]
    assert vote.key_levels == {"support": 49_500.0}  # surge-bar low (watcher trigger ref)
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert vote.activation_conditions == ["rvol_confirm"]
    assert vote.family_scores == {}


def test_volume_surge_omits_nonpositive_support(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_volume_money_surge", lambda *a, **k: _vsurge_result(surge_low=0.0)
    )
    vote = adapters.volume_money_surge_engine(_classified(_short_history()))
    assert vote.key_levels == {}


def test_volume_surge_evaluated_false(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_volume_money_surge",
        lambda *a, **k: _vsurge_result(is_money_surge=False, reasons=["no_green"]),
    )
    vote = adapters.volume_money_surge_engine(_classified(_short_history()))
    assert vote.votes == ["VOLUME_SURGE_EVALUATED_FALSE"]


def test_pullback_detected_mapping(monkeypatch):
    monkeypatch.setattr(_bv_engines, "detect_52w_high_pullback", lambda *a, **k: _pullback_result())
    vote = adapters.pullback_52w_engine(_classified(_short_history()))
    assert vote.votes == ["PULLBACK_52W_DETECTED"]
    assert vote.key_levels == {"resistance": 205.0, "support": 178.0}
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert vote.activation_conditions == ["level_respect"]  # mean-reversion: no rvol_confirm
    assert vote.family_scores == {}


def test_pullback_omits_nonpositive_levels(monkeypatch):
    monkeypatch.setattr(
        _bv_engines, "detect_52w_high_pullback",
        lambda *a, **k: _pullback_result(high_52w=0.0, ma_fast_value=0.0),
    )
    vote = adapters.pullback_52w_engine(_classified(_short_history()))
    assert vote.key_levels == {}


def test_tail_reversion_detected_mapping(monkeypatch):
    monkeypatch.setattr(_rev_engines, "detect_tail_risk_reversion", lambda *a, **k: _tailrev_result())
    vote = adapters.tail_reversion_engine(_classified(_short_history()))
    assert vote.votes == ["TAIL_REVERSION_DETECTED"]
    # tag-only: no playbook/level (52w-low is a risk floor, not an entry — would invert thesis)
    assert vote.key_levels == {}
    assert vote.allowed_playbooks == []
    assert vote.activation_conditions == []
    assert vote.family_scores == {}


def test_tail_reversion_evaluated_false(monkeypatch):
    monkeypatch.setattr(
        _rev_engines, "detect_tail_risk_reversion",
        lambda *a, **k: _tailrev_result(is_tail_reversion=False, reasons=["no_panic_drop"]),
    )
    vote = adapters.tail_reversion_engine(_classified(_short_history()))
    assert vote.votes == ["TAIL_REVERSION_EVALUATED_FALSE"]


# --------------------------------------------------------------------------- #
# schema-whitelist conformance — emitted playbooks / activations are all legal
# --------------------------------------------------------------------------- #

def test_emitted_playbooks_and_activations_are_whitelisted(monkeypatch):
    monkeypatch.setattr(_cp_engines, "detect_vcp", lambda *a, **k: _vcp_result(is_vcp=True))
    monkeypatch.setattr(_bv_engines, "detect_oversold_reversal",
                        lambda *a, **k: _oversold_result(is_oversold_reversal=True))
    monkeypatch.setattr(_bv_engines, "detect_gapdown_reclaim",
                        lambda *a, **k: _gapdown_result(is_gapdown_reclaim=True))
    monkeypatch.setattr(_bv_engines, "detect_bb_squeeze", lambda *a, **k: _bb_result())
    monkeypatch.setattr(_bv_engines, "detect_ttm_squeeze", lambda *a, **k: _ttm_result())
    monkeypatch.setattr(_bv_engines, "detect_volume_money_surge", lambda *a, **k: _vsurge_result())
    monkeypatch.setattr(_bv_engines, "detect_52w_high_pullback", lambda *a, **k: _pullback_result())
    monkeypatch.setattr(_rev_engines, "detect_tail_risk_reversion", lambda *a, **k: _tailrev_result())
    for engine in (adapters.vcp_engine, adapters.oversold_reversal_engine,
                   adapters.gapdown_reclaim_engine, adapters.bb_squeeze_engine,
                   adapters.ttm_squeeze_engine, adapters.volume_money_surge_engine,
                   adapters.pullback_52w_engine, adapters.tail_reversion_engine):
        vote = engine(_classified(_short_history()))
        assert set(vote.allowed_playbooks) <= PLAYBOOKS
        assert set(vote.activation_conditions) <= ACTIVATION_CONDITIONS


# --------------------------------------------------------------------------- #
# real end-to-end (no mock): a calibrated VCP base flows detector -> adapter
# --------------------------------------------------------------------------- #

def _seg(bars, c0, c1, n, vol, rng=0.005):
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(DailyBar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _clean_vcp() -> tuple[DailyBar, ...]:
    bars = [DailyBar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 210, 245, 1000)
    _seg(bars, 210, 185, 8, 1200)
    _seg(bars, 185, 205, 8, 1000)
    _seg(bars, 205, 189, 8, 800)
    _seg(bars, 189, 200, 8, 400)
    return tuple(bars)


def test_real_clean_vcp_detected_end_to_end():
    vote = adapters.vcp_engine(_classified(_clean_vcp()))
    assert "VCP_DETECTED" in vote.votes
    assert vote.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기 — 부여는 DETECTED 태그→랭커 매트릭스
    assert "resistance" in vote.key_levels and vote.key_levels["resistance"] > 0
    assert vote.family_scores == {}


# --------------------------------------------------------------------------- #
# registration + routing
# --------------------------------------------------------------------------- #

def test_engines_are_registered_not_stub():
    """run_specialist must dispatch to the real engine, never the silent _stub_engine."""
    for name, prefix in [
        ("vcp_engine", "VCP"),
        ("oversold_reversal_engine", "OVERSOLD_REVERSAL"),
        ("gapdown_reclaim_engine", "GAPDOWN_RECLAIM"),
    ]:
        vote = run_specialist(name, _classified(None))
        assert vote.engine_name == name
        assert vote.votes == [f"{prefix}_NOT_EVALUATED:NO_DAILY_HISTORY"]


def test_route_omits_daily_engines_without_history():
    engines = engine_router.route(_classified(None))
    for name in engine_router._DAILY_STRUCTURE_ENGINES:
        assert name not in engines


def test_route_includes_daily_engines_with_history():
    engines = engine_router.route(_classified(_short_history()))
    for name in engine_router._DAILY_STRUCTURE_ENGINES:
        assert name in engines


def test_route_includes_daily_engines_when_attempted_but_history_none():
    """provider 시도했으나 history 없음(attempted=True, history=None) → 엔진 routed →
    NO_DAILY_HISTORY 정직 기록(시도 ≠ 패턴없음)."""
    c = _classified(None)
    c.daily_history_attempted = True
    engines = engine_router.route(c)
    for name in engine_router._DAILY_STRUCTURE_ENGINES:
        assert name in engines


# --------------------------------------------------------------------------- #
# trend_state_engine (S1) — always-tag per-stock 추세 cohort 분류축
# --------------------------------------------------------------------------- #

def _trend_history(start: float, end: float, n: int = 260) -> tuple[DailyBar, ...]:
    step = (end - start) / (n - 1)
    return tuple(
        DailyBar(f"d{i}", start + step * i, (start + step * i) * 1.002,
                 (start + step * i) * 0.998, start + step * i, 1000.0)
        for i in range(n)
    )


def test_trend_state_no_history_not_evaluated():
    vote = adapters.trend_state_engine(_classified(None))
    assert vote.votes == ["STOCK_TREND_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert vote.family_scores == {}


def test_trend_state_short_history_not_evaluated():
    vote = adapters.trend_state_engine(_classified(_short_history()))
    assert vote.votes == ["STOCK_TREND_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY"]


def test_trend_state_uptrend_tag():
    vote = adapters.trend_state_engine(_classified(_trend_history(100.0, 300.0)))
    assert vote.votes == ["STOCK_TREND_UPTREND"]
    # cohort 분류축 뿐 — 랭킹/진입 무영향
    assert vote.family_scores == {} and vote.key_levels == {}
    assert vote.allowed_playbooks == [] and vote.activation_conditions == []


def test_trend_state_emits_ordinal_raw_for_swing_scoring():
    # S3b-4: 같은 compute로 trend_state_ord(등간격 ordinal) raw도 emit(§169 중복 금지). UPTREND→2·DOWNTREND→0.
    # trade-inert(votes/family/key_levels 불변) — measurement snapshot·ranker swing family만 소비.
    up = adapters.trend_state_engine(_classified(_trend_history(100.0, 300.0)))
    assert up.raw_factors == {"trend_state_ord": 2.0}   # UPTREND
    assert up.votes == ["STOCK_TREND_UPTREND"]           # cohort 태그 불변
    down = adapters.trend_state_engine(_classified(_trend_history(300.0, 100.0)))
    assert down.raw_factors == {"trend_state_ord": 0.0}  # DOWNTREND
    assert down.votes == ["STOCK_TREND_DOWNTREND"]


def test_trend_state_not_evaluated_emits_no_ordinal_raw():
    # 추세 미산출 → trend_state_ord 부재(trend_quality family 부재 → scout fallback·날조 없음).
    assert adapters.trend_state_engine(_classified(None)).raw_factors == {}
    assert adapters.trend_state_engine(_classified(_short_history())).raw_factors == {}


def test_trend_state_downtrend_tag():
    vote = adapters.trend_state_engine(_classified(_trend_history(300.0, 100.0)))
    assert vote.votes == ["STOCK_TREND_DOWNTREND"]


def test_trend_state_always_emits_a_state_tag():
    # 발화/미발화가 아니라 항상 상태 태그 — 모든 daily-history 후보가 cohort에 분류됨
    flat = tuple(
        DailyBar(f"d{i}", 200.0, 201.0, 199.0, 200.0 + (i % 2) * 0.5, 1000.0)
        for i in range(260)
    )
    vote = adapters.trend_state_engine(_classified(flat))
    assert vote.votes == ["STOCK_TREND_SIDEWAYS"]


# --------------------------------------------------------------------------- #
# trend_template_engine (S1+) — SEPA 7기준 추세 성숙도 cohort 분류축(always-tag)
# --------------------------------------------------------------------------- #

def test_trend_template_no_history_not_evaluated():
    vote = adapters.trend_template_engine(_classified(None))
    assert vote.votes == ["TREND_TEMPLATE_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert vote.family_scores == {}


def test_trend_template_short_history_not_evaluated():
    vote = adapters.trend_template_engine(_classified(_short_history()))
    assert vote.votes == ["TREND_TEMPLATE_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY"]


def test_trend_template_pass_tag_clean_uptrend():
    vote = adapters.trend_template_engine(_classified(_trend_history(100.0, 300.0)))
    assert vote.votes == ["TREND_TEMPLATE_PASS"]
    # cohort 분류축 뿐 — 랭킹/진입 무영향(family={}·key_levels={}·playbook 없음)
    assert vote.family_scores == {} and vote.key_levels == {}
    assert vote.allowed_playbooks == [] and vote.activation_conditions == []
    # 소비자 없는 raw 미주입(trend_state_ord 같은 것 없음 — dangling scaffolding 회피)
    assert vote.raw_factors == {}


def test_trend_template_fail_tag_downtrend():
    vote = adapters.trend_template_engine(_classified(_trend_history(300.0, 100.0)))
    assert vote.votes == ["TREND_TEMPLATE_FAIL"]


# --------------------------------------------------------------------------- #
# reversal_confirmation_engine (S4) — always-tag falling-knife cohort 분류축
# --------------------------------------------------------------------------- #

def _reversal_history(*, reversal: bool, capitulation: bool, n: int = 30) -> tuple[DailyBar, ...]:
    bars = [DailyBar(f"d{i}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(n - 1)]
    if reversal:
        last = DailyBar("d", 98.0, 102.5, 97.5, 102.0, 3000.0 if capitulation else 1000.0)
    else:
        last = DailyBar("d", 101.0, 101.5, 97.5, 98.0, 3000.0 if capitulation else 1000.0)
    return (*bars, last)


def test_reversal_engine_no_history_not_evaluated():
    vote = adapters.reversal_confirmation_engine(_classified(None))
    assert vote.votes == ["REVERSAL_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert vote.family_scores == {}


def test_reversal_engine_confirmed_tag():
    vote = adapters.reversal_confirmation_engine(
        _classified(_reversal_history(reversal=True, capitulation=False))
    )
    assert "REVERSAL_CANDLE_CONFIRMED" in vote.votes
    assert "CAPITULATION_VOLUME" not in vote.votes
    assert vote.family_scores == {} and vote.allowed_playbooks == []  # trade-inert


def test_reversal_engine_no_reversal_tag():
    vote = adapters.reversal_confirmation_engine(
        _classified(_reversal_history(reversal=False, capitulation=False))
    )
    assert "NO_REVERSAL_CANDLE" in vote.votes


def test_reversal_engine_capitulation_tag():
    vote = adapters.reversal_confirmation_engine(
        _classified(_reversal_history(reversal=True, capitulation=True))
    )
    assert "REVERSAL_CANDLE_CONFIRMED" in vote.votes
    assert "CAPITULATION_VOLUME" in vote.votes


def test_reversal_engine_no_reversal_with_capitulation():
    # deep-review S4: 가장 decision-relevant cohort — '패닉 falling knife'(반등 미확정 + 항복거래량).
    # 지지선이 항복 거래량과 함께 그냥 뚫리는 신호(S1xS3xS4 교차서 held-support와 분리할 대상).
    vote = adapters.reversal_confirmation_engine(
        _classified(_reversal_history(reversal=False, capitulation=True))
    )
    assert "NO_REVERSAL_CANDLE" in vote.votes
    assert "CAPITULATION_VOLUME" in vote.votes
    assert len(vote.votes) == 2  # binary x binary 쿼드런트 정확


# --------------------------------------------------------------------------- #
# overhead_supply_engine (매물대 VAP 천장 — CONTEXT 측정축, family={})
# --------------------------------------------------------------------------- #

def _overhead_supply_history() -> tuple[DailyBar, ...]:
    # 현재가(마지막 종가 99.5) 바로 위 [101,103] 두꺼운 매물 + 아래 [98,100] 소량.
    bars = [DailyBar(f"u{i}", 102.0, 103.0, 101.0, 102.0, 1000.0) for i in range(40)]
    bars += [DailyBar(f"d{i}", 99.0, 100.0, 98.0, 99.5, 100.0) for i in range(25)]
    return tuple(bars)


def test_overhead_supply_engine_no_history():
    vote = adapters.overhead_supply_engine(_classified(None))
    assert vote.votes == ["OVERHEAD_SUPPLY_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert vote.family_scores == {} and vote.key_levels == {}


def test_overhead_supply_engine_short_history_not_evaluated():
    vote = adapters.overhead_supply_engine(_classified(_short_history()))
    assert vote.votes[0].startswith("OVERHEAD_SUPPLY_NOT_EVALUATED")


def test_overhead_supply_engine_emits_zone_and_tag():
    from stockbot.structure.producers.overhead_supply import OVERHEAD_SUPPLY_TAGS

    vote = adapters.overhead_supply_engine(_classified(_overhead_supply_history()))
    assert len(vote.votes) == 1 and vote.votes[0] in OVERHEAD_SUPPLY_TAGS
    assert vote.family_scores == {}  # 무가중(family_scores 비움)
    if vote.votes[0] != "OVERHEAD_SUPPLY_CLEAR":  # 매물 존재면 key_levels 스탬프
        assert "supply_zone_lo" in vote.key_levels
        assert 0.0 < vote.key_levels["supply_zone_strength"] <= 1.0


# --------------------------------------------------------------------------- #
# limit_up_engine (상한가 거리 ±30% 하드 천장 — CONTEXT 측정축, family={})
# --------------------------------------------------------------------------- #

def _limit_up_history() -> tuple[DailyBar, ...]:
    # 평탄 100 다수 + prior 100 + 현재 125(25% 상승·표준) → 상한가 130, 거리 (130-125)/125=0.04 → NEAR
    bars = [DailyBar(f"d{i}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(20)]
    bars.append(DailyBar("p", 100.0, 101.0, 99.0, 100.0, 1000.0))
    bars.append(DailyBar("t", 124.0, 126.0, 123.0, 125.0, 2000.0))
    return tuple(bars)


def test_limit_up_engine_no_history():
    vote = adapters.limit_up_engine(_classified(None))
    assert vote.votes == ["LIMIT_UP_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert vote.family_scores == {} and vote.key_levels == {}


def test_limit_up_engine_emits_tag_and_levels():
    from stockbot.markets.kr.signals.limit_up import LIMIT_UP_TAGS

    vote = adapters.limit_up_engine(_classified(_limit_up_history()))
    assert len(vote.votes) == 1 and vote.votes[0] in LIMIT_UP_TAGS
    assert vote.family_scores == {}  # 무가중(family_scores 비움)
    # 거리는 KeyLevels에 안 둠(Codex MAJOR: 상한가 마감 dist==0 드롭), 단일 가격만(항상>0)
    assert "limit_up_price" in vote.key_levels and "limit_up_dist_pct" not in vote.key_levels
    assert vote.key_levels["limit_up_price"] > 0.0
