"""M1 thesis-cohort measurement core — pure, trade-inert, look-ahead-gated, net-of-cost.

Covers compute_thesis_velocity (monotone-improve fraction), thesis_forward_outcome (post-anchor strict
gate + net-of-cost hit), and compute_maturation_lift (bucket hit-rate vs overall lift + FDR + caveats).
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.models import VerdictParams
from stockbot.learning.measurement.thesis_cohort import (
    ForwardSession,
    ThesisForwardOutcome,
    bucket_by_state,
    bucket_by_velocity,
    compute_maturation_lift,
    compute_thesis_velocity,
    thesis_forward_outcome,
)
from stockbot.scenario.thesis_store import ThesisRecord, ThesisScorePoint, ThesisState

_UTC = "2026-06-01T23:30:00+00:00"


def _pt(d: str, rank: int, hhmm: str = "23:30:00") -> ThesisScorePoint:
    return ThesisScorePoint(
        trading_date=d, observed_at_utc=f"{d}T{hhmm}+00:00", scan_mode="CLOSE",
        rank=rank, context_score=80.0, intraday_potential_score=70.0,
    )


def _rec(symbol="005930", *, first_seen="2026-06-01", last_seen="2026-06-03",
         dates=("2026-06-01", "2026-06-02", "2026-06-03"), state=ThesisState.WATCHING,
         points: tuple[ThesisScorePoint, ...] | None = None) -> ThesisRecord:
    return ThesisRecord(
        symbol=symbol, first_seen=first_seen, first_seen_at_utc=_UTC, last_seen=last_seen,
        seen_trading_dates=tuple(dates), state=state, thesis_text="t",
        score_history=points if points is not None else (), last_updated_utc=_UTC,
    )


# --------------------------- velocity ---------------------------


def test_velocity_rising_is_one():
    rec = _rec(points=(_pt("2026-06-01", 5), _pt("2026-06-02", 3), _pt("2026-06-03", 1)))
    assert compute_thesis_velocity(rec) == 1.0          # climbed every step (rank 5→3→1)


def test_velocity_falling_is_zero():
    rec = _rec(points=(_pt("2026-06-01", 1), _pt("2026-06-02", 3), _pt("2026-06-03", 5)))
    assert compute_thesis_velocity(rec) == 0.0


def test_velocity_defensive_against_unsorted_history():
    # a foreign/hand-edited record may load score_history out of observed_at_utc order (from_dict does
    # NOT re-sort); velocity must still take each day's LATEST observation by observed_at_utc.
    rec = _rec(points=(
        _pt("2026-06-01", 1, "06:30:00"),   # 06-01 LATEST obs (06:30) = rank 1 ...
        _pt("2026-06-01", 5, "00:10:00"),   # ... but the earlier-time obs appears LATER in the tuple
        _pt("2026-06-02", 3),
    ))
    # correct: 06-01 final = rank 1 (latest obs), 06-02 = 3 → ranks [1, 3] → FELL → 0.0
    # (trusting iteration order would wrongly keep rank 5 for 06-01 → [5,3] → 1.0)
    assert compute_thesis_velocity(rec) == 0.0


def test_velocity_needs_two_days():
    assert compute_thesis_velocity(_rec(points=(_pt("2026-06-01", 3),))) is None
    assert compute_thesis_velocity(_rec(points=())) is None


def test_velocity_reduces_multiple_points_per_day_to_last():
    # day1 has PREMARKET(rank5) then CLOSE(rank3) → day1 final rank=3; day2 rank=1 → ranks [3,1] → 1.0
    rec = _rec(points=(
        _pt("2026-06-01", 5, "00:10:00"), _pt("2026-06-01", 3, "06:30:00"), _pt("2026-06-02", 1),
    ))
    assert compute_thesis_velocity(rec) == 1.0


def test_velocity_drops_post_anchor_score_point():
    # A malformed/backfilled record carries a point dated AFTER last_seen (2026-06-03). Velocity must
    # IGNORE it — that point is inside the forward window (a look-ahead leak otherwise). With it dropped,
    # only 06-01(rank5)→06-02(rank3) remain → climbed → 1.0. If the post-anchor rank-1 point were read,
    # the trajectory [5,3,1] would still be 1.0, so make the post-anchor point a FALL that would change
    # the answer: 06-01(rank1)→06-02(rank3) = fell → 0.0; a post-anchor rank-1 would make [1,3,1] = 0.5.
    rec = _rec(
        last_seen="2026-06-02",
        points=(_pt("2026-06-01", 1), _pt("2026-06-02", 3), _pt("2026-06-05", 1)),
    )
    assert compute_thesis_velocity(rec) == 0.0  # post-anchor 06-05 point dropped → only [1,3] → fell


# --------------------------- forward outcome ---------------------------

_P = VerdictParams()   # missed_upside_pct=5.0, round_trip_cost_pct=0.0 (flat, turnover None)


def test_forward_outcome_max_upside_and_hit():
    rec = _rec()
    sessions = [ForwardSession("2026-06-04", 10600.0, 9900.0), ForwardSession("2026-06-05", 10800.0, 10000.0)]
    out = thesis_forward_outcome(rec, reference_close=10000.0,
                                 forward_sessions=sessions, params=_P, turnover_krw=None)
    assert out is not None
    assert out.gross_upside_pct == 8.0                  # max((10600-10000)/100, (10800-10000)/100)
    assert out.sessions_measured == 2
    # A6a: turnover 미상도 0(공짜)이 아니라 보수 fallback floor로 측정(낙관 제거).
    assert out.cost_pct == pytest.approx(_P.round_trip_for(None))
    assert out.cost_pct > 0.0
    assert out.hit is True                              # 8.0 - floor(~0.78) >= 5.0


def test_forward_outcome_look_ahead_drops_pre_anchor_session():
    rec = _rec()
    # a huge-high session ON/BEFORE the anchor must NOT count (strict-after gate)
    sessions = [
        ForwardSession("2026-06-03", 99999.0, 9000.0),   # == measure_from → dropped
        ForwardSession("2026-06-04", 10300.0, 9900.0),   # +3% only
    ]
    out = thesis_forward_outcome(rec, reference_close=10000.0,
                                 forward_sessions=sessions, params=_P, turnover_krw=None)
    assert out.sessions_measured == 1
    assert out.gross_upside_pct == 3.0                  # pre-anchor 99999 ignored
    assert out.hit is False                             # 3.0 < 5.0


def test_forward_outcome_net_of_cost_flips_hit():
    rec = _rec()
    sessions = [ForwardSession("2026-06-04", 10600.0, 9900.0)]   # gross +6%
    p_costly = VerdictParams(round_trip_cost_pct=2.0)            # flat 2% round-trip
    out = thesis_forward_outcome(rec, reference_close=10000.0,
                                 forward_sessions=sessions, params=p_costly, turnover_krw=None)
    assert out.gross_upside_pct == 6.0
    assert out.cost_pct == 2.0
    assert out.hit is False                             # net 6-2=4 < 5 (cost flips the hit)


def test_forward_outcome_none_when_no_post_anchor_session():
    rec = _rec()
    sessions = [ForwardSession("2026-06-02", 12000.0, 9000.0)]   # before anchor
    assert thesis_forward_outcome(rec, reference_close=10000.0,
                                  forward_sessions=sessions, params=_P, turnover_krw=None) is None


def test_forward_outcome_skips_broken_ohlc():
    rec = _rec()
    sessions = [ForwardSession("2026-06-04", -1.0, -1.0), ForwardSession("2026-06-05", 10700.0, 10000.0)]
    out = thesis_forward_outcome(rec, reference_close=10000.0,
                                 forward_sessions=sessions, params=_P, turnover_krw=None)
    assert out.sessions_measured == 1                   # broken session skipped (compute_eod None)
    assert out.gross_upside_pct == pytest.approx(7.0)


def test_forward_anchor_is_last_seen_not_first_seen():
    # MAJOR-6 fix: the window must start after last_seen (the snapshot), NOT first_seen — else the
    # velocity/state features (finalized at last_seen) would be read from inside the window.
    rec = _rec(first_seen="2026-06-01", last_seen="2026-06-03",
               points=(_pt("2026-06-01", 5), _pt("2026-06-02", 3), _pt("2026-06-03", 1)))
    sessions = [
        ForwardSession("2026-06-02", 99999.0, 9000.0),  # inside tracking period → dropped
        ForwardSession("2026-06-03", 99999.0, 9000.0),  # == last_seen → dropped
        ForwardSession("2026-06-04", 10500.0, 9900.0),  # strictly after last_seen → counted
    ]
    out = thesis_forward_outcome(rec, reference_close=10000.0, forward_sessions=sessions,
                                 params=_P, turnover_krw=None)
    assert out.measure_from == "2026-06-03"             # anchor = last_seen (not first_seen)
    assert out.sessions_measured == 1                   # only 06-04; the two at/inside-tracking dropped
    assert out.gross_upside_pct == 5.0
    assert out.velocity == 1.0                          # from tracking trajectory (<= last_seen), clean


def test_forward_outcome_reports_max_drawdown():
    rec = _rec()
    sessions = [ForwardSession("2026-06-04", 10600.0, 9500.0), ForwardSession("2026-06-05", 10200.0, 9700.0)]
    out = thesis_forward_outcome(rec, reference_close=10000.0, forward_sessions=sessions,
                                 params=_P, turnover_krw=None)
    assert out.max_drawdown_pct == pytest.approx(-5.0)  # min((9500-10000)%, (9700-10000)%) = -5.0


def test_forward_outcome_size_aware_cost_when_turnover_set():
    # net-of-cost single-source: a real turnover routes through round_trip_for size-aware cost (not flat 0)
    rec = _rec()
    sessions = [ForwardSession("2026-06-04", 10800.0, 9900.0)]
    out = thesis_forward_outcome(rec, reference_close=10000.0, forward_sessions=sessions,
                                 params=_P, turnover_krw=50_000_000.0)
    assert out.cost_pct > 0.0                           # size-aware path exercised, not flat fallback


# --------------------------- maturation lift ---------------------------


def _out(state: ThesisState, hit: bool, velocity: float | None = None) -> ThesisForwardOutcome:
    return ThesisForwardOutcome(
        symbol="X", first_seen="2026-06-01", measure_from="2026-06-03", state=state,
        days_tracked=3, velocity=velocity, sessions_measured=2, gross_upside_pct=6.0,
        max_drawdown_pct=-1.0, cost_pct=0.0, hit=hit,
    )


def test_maturation_lift_by_state():
    outcomes = (
        [_out(ThesisState.READY, True)] * 3 + [_out(ThesisState.READY, False)] * 1
        + [_out(ThesisState.WATCHING, True)] * 1 + [_out(ThesisState.WATCHING, False)] * 3
    )
    rep = compute_maturation_lift(outcomes, bucket=bucket_by_state, label="state")
    assert rep.overall_n == 8 and rep.overall_hits == 4 and rep.overall_rate == 0.5
    rows = {r.bucket: r for r in rep.rows}
    assert rows["READY"].hit_rate == 0.75 and rows["READY"].lift == 1.5
    assert rows["WATCHING"].hit_rate == 0.25 and rows["WATCHING"].lift == 0.5
    assert [r.bucket for r in rep.rows] == sorted(rows)         # deterministic order
    assert len(rep.caveats) == 3 and all(0.0 <= r.q_value <= 1.0 for r in rep.rows)


def test_maturation_lift_excludes_empty_bucket():
    # velocity n/a → bucket_by_velocity returns "" → excluded from the cohort entirely
    outcomes = [_out(ThesisState.READY, True, velocity=0.8), _out(ThesisState.READY, False, velocity=None)]
    rep = compute_maturation_lift(outcomes, bucket=bucket_by_velocity, label="velocity")
    assert rep.overall_n == 1                           # only the bucketed outcome
    assert rep.input_n == 2 and rep.excluded_n == 1     # the velocity=None outcome surfaced, not silent
    assert [r.bucket for r in rep.rows] == ["rising"]


def test_bucket_helpers():
    assert bucket_by_state(_out(ThesisState.RETIRED, False)) == "RETIRED"
    assert bucket_by_velocity(_out(ThesisState.READY, True, velocity=0.8)) == "rising"
    assert bucket_by_velocity(_out(ThesisState.READY, True, velocity=0.5)) == "flat_or_down"
    assert bucket_by_velocity(_out(ThesisState.READY, True, velocity=None)) == ""
