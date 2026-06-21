"""Tests for the RVOL multi-band classifier."""
from __future__ import annotations

from pathlib import Path

from engine.activation.activation.rvol_band import (
    RvolBand,
    RvolBandClassifier,
    RvolBandParams,
)


def _clf(tmp_path: Path, params: RvolBandParams | None = None) -> RvolBandClassifier:
    return RvolBandClassifier(tmp_path / "rvol_band_log.jsonl", params)


def _fill(clf: RvolBandClassifier, rvols: list[float], ctype: str = "INTRADAY_MOMENTUM") -> None:
    for r in rvols:
        clf.record(r, ctype, "005930", "2026-05-29")


# --------------------------------------------------------------------------- #
# cold start uses fallbacks (floors)
# --------------------------------------------------------------------------- #

def test_cold_start_confirmed_above_high_fallback(tmp_path: Path):
    clf = _clf(tmp_path)
    # no history -> high fallback 1.5, low fallback 1.2
    res = clf.classify(2.0, "INTRADAY_MOMENTUM")
    assert res.band is RvolBand.CONFIRMED
    assert res.high_threshold == 1.5


def test_cold_start_soft_zone(tmp_path: Path):
    clf = _clf(tmp_path)
    res = clf.classify(1.3, "INTRADAY_MOMENTUM")  # 1.2 <= 1.3 < 1.5
    assert res.band is RvolBand.SOFT_ZONE
    assert res.requires_extra_condition is True


def test_cold_start_weak(tmp_path: Path):
    clf = _clf(tmp_path)
    res = clf.classify(1.0, "INTRADAY_MOMENTUM")  # < 1.2
    assert res.band is RvolBand.WEAK
    assert res.requires_extra_condition is False


# --------------------------------------------------------------------------- #
# dynamic thresholds from a populated window
# --------------------------------------------------------------------------- #

def test_dynamic_bands_from_window(tmp_path: Path):
    clf = _clf(tmp_path)
    # 100 normalized values 1.00..1.99 (coeff 1.0 for INTRADAY_MOMENTUM by default)
    _fill(clf, [1.0 + 0.01 * x for x in range(100)])
    # p65 idx=int(0.65*100)=65 -> 1.65 ; p45 idx=45 -> 1.45
    res_conf = clf.classify(1.8, "INTRADAY_MOMENTUM")
    res_soft = clf.classify(1.5, "INTRADAY_MOMENTUM")
    res_weak = clf.classify(1.1, "INTRADAY_MOMENTUM")
    assert res_conf.high_threshold == 1.65
    assert res_conf.low_threshold == 1.45
    assert res_conf.band is RvolBand.CONFIRMED
    assert res_soft.band is RvolBand.SOFT_ZONE
    assert res_weak.band is RvolBand.WEAK


def test_boundary_at_high_is_confirmed(tmp_path: Path):
    clf = _clf(tmp_path)
    _fill(clf, [1.0 + 0.01 * x for x in range(100)])  # p65 = 1.65
    res = clf.classify(1.65, "INTRADAY_MOMENTUM")
    assert res.band is RvolBand.CONFIRMED  # >= is inclusive


def test_boundary_at_low_is_soft(tmp_path: Path):
    clf = _clf(tmp_path)
    _fill(clf, [1.0 + 0.01 * x for x in range(100)])  # p45 = 1.45
    res = clf.classify(1.45, "INTRADAY_MOMENTUM")
    assert res.band is RvolBand.SOFT_ZONE  # >= low inclusive


# --------------------------------------------------------------------------- #
# regime shift moves the bar
# --------------------------------------------------------------------------- #

def test_high_volume_regime_raises_bar(tmp_path: Path):
    calm = RvolBandClassifier(tmp_path / "calm.jsonl")
    choppy = RvolBandClassifier(tmp_path / "choppy.jsonl")
    for r in [1.0 + 0.01 * x for x in range(100)]:      # calm: 1.0..1.99
        calm.record(r, "INTRADAY_MOMENTUM", "005930", "2026-05-29")
    for r in [3.0 + 0.02 * x for x in range(100)]:      # choppy: 3.0..4.98
        choppy.record(r, "INTRADAY_MOMENTUM", "005930", "2026-05-29")
    # an RVOL of 2.0 is CONFIRMED in calm but WEAK in a high-volume regime
    assert calm.classify(2.0, "INTRADAY_MOMENTUM").band is RvolBand.CONFIRMED
    assert choppy.classify(2.0, "INTRADAY_MOMENTUM").band is RvolBand.WEAK


# --------------------------------------------------------------------------- #
# candidate_type normalization (Q1)
# --------------------------------------------------------------------------- #

def test_coefficient_normalizes_raw_rvol(tmp_path: Path):
    params = RvolBandParams(type_coefficients={"EVENT_DRIVEN": 2.0})
    clf = _clf(tmp_path, params)
    res = clf.classify(3.0, "EVENT_DRIVEN")  # norm = 3.0 / 2.0 = 1.5
    assert res.coefficient == 2.0
    assert res.normalized_rvol == 1.5
    # vs cold-start high 1.5 -> CONFIRMED (>= inclusive)
    assert res.band is RvolBand.CONFIRMED


def test_unknown_type_uses_identity_coefficient(tmp_path: Path):
    clf = _clf(tmp_path)
    res = clf.classify(2.0, "INTRADAY_VWAP")  # no coeff configured -> 1.0
    assert res.coefficient == 1.0
    assert res.normalized_rvol == 2.0


def test_zero_coefficient_falls_back_to_identity(tmp_path: Path):
    params = RvolBandParams(type_coefficients={"GAP_FOLLOW": 0.0})
    clf = _clf(tmp_path, params)
    res = clf.classify(2.0, "GAP_FOLLOW")  # invalid 0.0 -> 1.0
    assert res.coefficient == 1.0
    assert res.normalized_rvol == 2.0


def test_record_stores_normalized_value(tmp_path: Path):
    params = RvolBandParams(
        type_coefficients={"EVENT_DRIVEN": 2.0}, min_samples=10
    )
    clf = _clf(tmp_path, params)
    # record raw 3.0 with coeff 2.0 -> stored normalized 1.5, 20 times
    for _ in range(20):
        clf.record(3.0, "EVENT_DRIVEN", "005930", "2026-05-29")
    # all normalized samples are 1.5 -> any percentile == 1.5
    res = clf.classify(1.5, "INTRADAY_VWAP")  # identity coeff; compare 1.5 to thresholds
    assert res.high_threshold == 1.5
    assert res.band is RvolBand.CONFIRMED
