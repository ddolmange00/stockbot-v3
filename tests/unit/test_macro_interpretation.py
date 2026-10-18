from __future__ import annotations

import hashlib
import json
from copy import deepcopy
from datetime import datetime, timedelta

import pytest

from stockbot.analysis.macro_interpretation import interpret_macro_release, usable_consensus
from stockbot.markets.us.sources.macro_reaction_collector import (
    REACTION_POLICY_VERSION,
    REACTION_WINDOWS_MIN,
    compute_reaction_points,
)
from stockbot.shared.contracts.macro_reaction import MACRO_REACTION_AXES


def _measured_release(event, *, closes=None):
    """A capture as the collector stored it while all four axes were collected — the store still holds such
    rows (the Yahoo axes were retired from collection 2026-10-18, not from reading), so the interpretation must
    read them. Built with the collector's own measurement kernel and the declared axis specs; no network."""
    released = datetime.fromisoformat(event["released_at_utc"].replace("Z", "+00:00"))
    epoch = int(released.timestamp())
    closes = closes or {"ZT=F": (101., 101.), "DX-Y.NYB": (99., 99.),
                       "NQ=F": (101., 101.), "BTCUSDT": (101., 101.)}
    headline = str(max(REACTION_WINDOWS_MIN))
    reactions, timeline, basis, provenance = {}, {}, {}, {}
    for spec in MACRO_REACTION_AXES:
        p5, p30 = closes[spec.instrument]
        computed = compute_reaction_points([(epoch - 300, 100.), (epoch, p5), (epoch + 1500, p30)], epoch)
        assert computed is not None
        points = {key: (round(-value, 4) if spec.sign_multiplier == -1 and value is not None else value)
                  for key, value in computed["points"].items()}
        timeline[spec.axis] = points
        basis[spec.axis] = spec.basis
        provenance[spec.axis] = {
            "baseline_close": computed["baseline_close"],
            "baseline_bar_end_epoch": computed["baseline_bar_end_epoch"],
            "point_bar_end_epochs": computed["point_bar_end_epochs"],
            "point_closes": computed["point_closes"],
            "measurement": spec.to_dict(),
            "raw_sha256": hashlib.sha256(spec.instrument.encode()).hexdigest(),
        }
        if points.get(headline) is not None:
            reactions[spec.axis] = points[headline]
    captured = (released + timedelta(minutes=40)).isoformat(timespec="seconds").replace("+00:00", "Z")
    return {**event, "reactions": reactions, "reaction_timeline": timeline, "reaction_basis": basis,
            "reaction_gaps": {}, "reaction_baselines": provenance, "reaction_quality": "T30M_OBSERVED",
            "reaction_windows_min": list(REACTION_WINDOWS_MIN), "reaction_captured_at_utc": captured,
            "reaction_policy_version": REACTION_POLICY_VERSION}


def test_cpi_cooler_than_consensus_requires_cross_asset_confirmation() -> None:
    event = _measured_release({
            "event_id": "US:BLS:CORE_CPI_MOM:2026-07",
            "kind": "CORE_CPI_MOM",
            "actual": 0.2,
            "survey_consensus": 0.3,
            "released_at_utc": "2026-08-12T12:30:00Z",
            "consensus_captured_at_utc": "2026-08-12T12:00:00Z",
            "previous_initial": 0.3,
            "previous_revised": 0.3,
            "unit": "% MoM",
        })
    out = interpret_macro_release(event, event["reactions"])

    assert out["surprise"] == -0.1
    assert out["confirmation"] == "CONFIRMED_RISK_ON"
    assert "근원" in out["summary"]
    assert out["policy_version"] == "macro-interpretation.v3.reaction_receipt"
    assert out["reaction_validation"]["status"] == "VERIFIED_RECEIPT"
    rate = next(axis for axis in out["reaction_validation"]["axes"] if axis["axis"] == "US2Y")
    assert rate["measurement"]["unit"] == "PERCENT"
    assert rate["measurement"]["measurement_kind"] == "SIGNED_PRICE_RETURN_PROXY"
    assert rate["measurement"]["instrument"] == "ZT=F"


def test_missing_consensus_yields_no_surprise_claim() -> None:
    out = interpret_macro_release({"event_id": "e1", "kind": "CPI", "actual": 2.7}, {})

    assert out["surprise"] is None
    assert out["confirmation"] == "UNOBSERVED"
    assert "예상" not in out["summary"]


def test_unsupported_timeline_is_recorded_but_not_called_unobserved() -> None:
    event = {"kind": "CPI", "actual": 2.7, "reaction_timeline": {"US10Y": {"30": -0.1}}}
    out = interpret_macro_release(event, {})
    assert out["confirmation"] == "REACTION_UNVERIFIED"
    assert out["reaction_validation"]["unsupported_axes"] == ["US10Y"]
    assert out["transmission"] == {}


@pytest.mark.parametrize(("capture", "expected"), [
    (None, None), ("2026-09-10T12:30:00Z", None), ("2026-09-10T12:35:00Z", None),
    ("2026-09-10T12:29:59Z", .347),
])
def test_model_nowcast_has_its_own_pre_release_capture_and_never_supplies_survey_surprise(capture, expected):
    event = {"kind": "CPI", "actual": .3, "released_at_utc": "2026-09-10T12:30:00Z",
        "model_nowcast": .347, "model_nowcast_as_of": "2026-08-25 00:00",
        "model_nowcast_captured_at_utc": capture, "first_captured_at_utc": "2026-08-01T00:00:00Z"}
    out = interpret_macro_release(event, {})
    assert out["model_nowcast"] == expected
    assert out["model_nowcast_raw"] == .347
    assert out["surprise"] is None
    assert bool(out["model_nowcast_unavailable_reason"]) is (expected is None)


def test_a_future_model_capture_is_not_an_upcoming_expectation_at_the_requested_cutoff():
    event = {"kind": "CPI", "model_nowcast": .347, "scheduled_at_utc": "2026-09-10T12:30:00Z",
        "model_nowcast_captured_at_utc": "2026-09-10T12:29:00Z"}
    early = interpret_macro_release(event, {}, as_of="2026-09-10T12:28:00Z")
    assert early["model_nowcast"] is None and early["model_nowcast_raw"] == .347
    late = interpret_macro_release(event, {}, as_of="2026-09-10T12:29:00Z")
    assert late["model_nowcast"] == .347


def test_conflicting_reaction_is_not_called_confirmed() -> None:
    event = _measured_release({"event_id": "e1", "kind": "CORE_CPI_MOM", "actual": 0.2,
         "survey_consensus": 0.3, "released_at_utc": "2026-08-12T12:30:00Z",
         "consensus_captured_at_utc": "2026-08-12T12:00:00Z"},
         closes={"ZT=F": (99., 99.), "DX-Y.NYB": (99., 99.),
                 "NQ=F": (101., 101.), "BTCUSDT": (101., 101.)})
    out = interpret_macro_release(event, event["reactions"])

    assert out["confirmation"] == "MIXED_REACTION"
    assert out["counter_case"]


@pytest.mark.parametrize("captured", [None, "invalid", "2026-08-12T12:00:00",
                                     "2026-08-12T13:30:00+01:00", "2026-08-12T12:31:00Z"])
def test_unproven_or_post_release_consensus_does_not_create_a_surprise(captured):
    out = interpret_macro_release({"event_id": "cpi", "kind": "CPI", "actual": 2.7,
        "survey_consensus": 2.8, "released_at_utc": "2026-08-12T12:30:00Z",
        "consensus_captured_at_utc": captured}, {})
    assert out["surprise"] is None and out["what_changed"] == "ACTUAL_WITHOUT_CONSENSUS"
    assert out["consensus_unavailable_reason"]


def test_missing_consensus_names_the_absent_survey_source() -> None:
    """설문 원천(ForexFactory)은 약관으로 2026-10-18 에 멈췄다 — 빈 예상치는 그 사유를 말한다.
    Rust ``desk_projection::macro_release::usable_consensus`` 와 같은 문장이다."""
    reason = ("설문 예상치 없음 — 수집하는 설문 원천이 없음"
              "(ForexFactory 는 약관이 복제·재배포를 금지해 2026-10-18 에 멈춤)")
    event = {"event_id": "cpi", "kind": "CPI", "actual": 2.7,
             "released_at_utc": "2026-08-12T12:30:00Z"}
    assert usable_consensus(event) == (None, reason)
    assert usable_consensus({**event, "survey_consensus": None}) == (None, reason)
    out = interpret_macro_release(event, {})
    assert out["consensus_unavailable_reason"] == reason
    assert out["surprise"] is None and out["what_changed"] == "ACTUAL_WITHOUT_CONSENSUS"
    # 다른 사유는 그대로다.
    assert usable_consensus({**event, "survey_consensus": 2.8}) == (
        None, "설문 예상치 수집 시각 없음 — 발표 전 값인지 확인 불가")


@pytest.mark.parametrize("case,reason", [
    ("baseline", "BASELINE_OUTSIDE_PRE_RELEASE_WINDOW"),
    ("window", "ENDPOINT_OUTSIDE_DECLARED_WINDOW"),
    ("unit", "MEASUREMENT_UNIT_OR_SOURCE_MISMATCH"),
    ("source", "SOURCE_RECEIPT_MISSING"),
    ("price", "MEASUREMENT_ARITHMETIC_MISMATCH"),
    ("headline", "HEADLINE_TIMELINE_MISMATCH"),
    ("boolean", "WINDOW_VALUE_UNAVAILABLE"),
    ("nan", "WINDOW_VALUE_UNAVAILABLE"),
])
def test_unverified_axis_is_excluded_with_its_original_value_and_reason(case, reason):
    event = deepcopy(_measured_release({"event_id": "cpi", "kind": "CPI", "actual": .2,
        "released_at_utc": "2026-08-12T12:30:00Z"}))
    receipt = event["reaction_baselines"]["US2Y"]
    if case == "baseline":
        receipt["baseline_bar_end_epoch"] += 300
    elif case == "window":
        receipt["point_bar_end_epochs"]["30"] -= 1800
    elif case == "unit":
        receipt["measurement"]["unit"] = "BASIS_POINTS"
    elif case == "source":
        receipt.pop("raw_sha256")
    elif case == "price":
        receipt["point_closes"]["30"] = 102
    elif case == "headline":
        event["reactions"]["US2Y"] = -7
    else:
        event["reaction_timeline"]["US2Y"]["30"] = True if case == "boolean" else float("nan")
    out = interpret_macro_release(event, event["reactions"])
    assert "US2Y" not in out["transmission"]
    assert out["raw_transmission"] == event["reactions"]
    assert out["reaction_validation"]["status"] == "PARTIAL"
    axis = next(axis for axis in out["reaction_validation"]["axes"] if axis["axis"] == "US2Y")
    assert axis["windows"][-1]["value"] is None
    assert axis["windows"][-1]["reason"] == reason
    json.dumps(out, allow_nan=False)


def test_bare_numbers_without_receipt_cannot_confirm_a_market_reaction():
    event = {"event_id": "cpi", "kind": "CPI", "actual": .2}
    reactions = {"US2Y": -7., "NQ": 1.}
    out = interpret_macro_release(event, reactions)
    assert out["confirmation"] == "REACTION_UNVERIFIED" and out["transmission"] == {}
    assert out["raw_transmission"] == reactions
    assert out["reaction_validation"]["status"] == "UNVERIFIED"


def test_future_capture_is_unavailable_and_v1_is_recorded_not_independent_arithmetic():
    event = _measured_release({"event_id": "cpi", "kind": "CPI", "actual": .2,
                              "released_at_utc": "2026-08-12T12:30:00Z"})
    future = interpret_macro_release(event, event["reactions"], as_of="2026-08-12T12:40:00Z")
    assert future["transmission"] == {} and future["confirmation"] == "REACTION_UNVERIFIED"
    legacy = deepcopy(event)
    legacy["reaction_policy_version"] = "macro-reaction.v1"
    for receipt in legacy["reaction_baselines"].values():
        for key in ("point_closes", "measurement", "raw_sha256"):
            receipt.pop(key)
    before = deepcopy(legacy)
    out = interpret_macro_release(legacy, legacy["reactions"])
    assert legacy == before
    assert out["reaction_validation"]["status"] == "RECORDED_LEGACY"
    assert out["reaction_validation"]["scope"] == "RECORDED_RECEIPT"
    assert out["confirmation"] == "CONFIRMED_RISK_ON"


@pytest.mark.parametrize("closes,expected", [
    ({"ZT=F": (100., 100.), "DX-Y.NYB": (100., 100.), "NQ=F": (100., 100.), "BTCUSDT": (100., 100.)}, "FLAT_REACTION"),
    ({"ZT=F": (101., 101.), "DX-Y.NYB": (99., 99.), "NQ=F": (100., 100.), "BTCUSDT": (100., 100.)}, "PARTIAL_REACTION"),
    ({"ZT=F": (100., 100.), "DX-Y.NYB": (100., 100.), "NQ=F": (101., 101.), "BTCUSDT": (101., 101.)}, "PARTIAL_REACTION"),
])
def test_zero_changes_and_one_group_are_not_conflicting_or_full_cross_asset_confirmation(closes, expected):
    event = _measured_release({"event_id": "cpi", "kind": "CPI", "actual": .2,
                              "released_at_utc": "2026-08-12T12:30:00Z"}, closes=closes)
    out = interpret_macro_release(event, event["reactions"])
    assert out["confirmation"] == expected
    assert out["reaction_validation"]["status"] == "VERIFIED_RECEIPT"
    assert len(out["transmission"]) == 4


def test_only_five_minute_window_stays_observed_partial_without_borrowing_its_value():
    event = deepcopy(_measured_release({"event_id": "cpi", "kind": "CPI", "actual": .2,
                                       "released_at_utc": "2026-08-12T12:30:00Z"}))
    event.pop("reaction_quality")
    event["reactions"] = {}
    for axis in event["reaction_timeline"]:
        event["reaction_timeline"][axis]["30"] = None
        event["reaction_baselines"][axis]["point_bar_end_epochs"]["30"] = None
        event["reaction_baselines"][axis]["point_closes"]["30"] = None
    out = interpret_macro_release(event, {})
    assert out["confirmation"] == "PARTIAL_REACTION" and out["reaction_quality"] == "PARTIAL"
    assert out["transmission"] == {}
    assert out["reaction_validation"]["status"] == "PARTIAL"
    assert all(axis["windows"][0]["value"] is not None and axis["windows"][1]["value"] is None
               for axis in out["reaction_validation"]["axes"])


@pytest.mark.parametrize("multiplier", [True, 1.0])
def test_numeric_equality_does_not_admit_boolean_or_float_measurement_metadata(multiplier):
    event = _measured_release({"event_id": "cpi", "kind": "CPI", "actual": .2,
                              "released_at_utc": "2026-08-12T12:30:00Z"})
    event["reaction_baselines"]["NQ"]["measurement"]["sign_multiplier"] = multiplier
    out = interpret_macro_release(event, event["reactions"])
    assert "NQ" not in out["transmission"]
    nq = next(axis for axis in out["reaction_validation"]["axes"] if axis["axis"] == "NQ")
    assert nq["windows"][-1]["reason"] == "MEASUREMENT_UNIT_OR_SOURCE_MISMATCH"
