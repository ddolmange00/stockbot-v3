"""IBD RS Rating 1-99 — per-stock cross-sectional momentum (T4/AB-0002)."""
from __future__ import annotations

import math

import pytest

from engine.signals.enrich import (
    TAG_RS_LAGGARD,
    TAG_RS_LEADER,
    enrich_rs_rating,
    rs_rating_vote,
)
from engine.signals.factors.rs_rating import (
    RsRatingParams,
    RsRatingSignal,
    _percentile_rank,
    compute_rs_ratings,
    compute_weighted_return,
)


def _rising(n=252, start=100.0, step=0.2):
    return [start + i * step for i in range(n)]


def _flat(n=252, v=100.0):
    return [v] * n


# ------------------------------------------------ weighted return


def test_insufficient_history_is_none():
    assert compute_weighted_return(_rising(n=251)) is None  # < q4_lb=252


def test_rising_series_positive_score():
    sc = compute_weighted_return(_rising())
    assert sc is not None and sc > 0


def test_flat_series_zero_score():
    assert compute_weighted_return(_flat()) == pytest.approx(0.0)


def test_weighted_formula_matches_v2():
    closes = _rising(n=252, start=100.0, step=1.0)  # last=351, deterministic
    p = RsRatingParams()
    last = closes[-1]
    expect = (
        2.0 * (last / closes[-63] - 1)
        + (last / closes[-126] - 1)
        + (last / closes[-189] - 1)
        + (last / closes[-252] - 1)
    )
    assert compute_weighted_return(closes, p) == pytest.approx(expect)


def test_nonfinite_last_is_none():
    closes = _rising()
    closes[-1] = math.nan
    assert compute_weighted_return(closes) is None


def test_nonpositive_base_contributes_zero_quarter():
    # base at q4_lb is 0 → that quarter contributes 0, not a crash/inf.
    closes = _rising()
    closes[-252] = 0.0
    sc = compute_weighted_return(closes)
    assert sc is not None and math.isfinite(sc)


# ------------------------------------------------ percentile rank


def test_percentile_rank_bounds():
    dist = [float(i) for i in range(100)]
    assert _percentile_rank(-999, dist) == 1     # below all → clamped to 1
    assert _percentile_rank(999, dist) == 99     # above all → 99
    assert 1 <= _percentile_rank(50.0, dist) <= 99


def test_percentile_rank_empty_is_neutral():
    assert _percentile_rank(5.0, []) == 50


def test_percentile_self_inclusive():
    # value equal to the max → below count includes itself → top rating.
    dist = [1.0, 2.0, 3.0]
    assert _percentile_rank(3.0, dist) == 99


# ------------------------------------------------ cross-sectional ratings


def _universe(n_symbols=30):
    # n symbols with monotonically increasing momentum (sym00 weakest ... symNN strongest).
    out = {}
    for i in range(n_symbols):
        out[f"S{i:02d}"] = _rising(n=252, start=100.0, step=0.05 * (i + 1))
    return out


def test_ratings_rank_cross_sectionally():
    ratings = compute_rs_ratings(_universe(30))
    assert len(ratings) == 30
    weakest = ratings["S00"].rating
    strongest = ratings["S29"].rating
    assert strongest > weakest
    assert strongest >= 80 and ratings["S29"].is_leader
    assert weakest <= 20 and ratings["S00"].is_laggard


def test_insufficient_universe_sample_is_empty():
    # fewer than min_symbols valid scores → no ranking (honest, no fabricated percentile).
    small = {f"S{i}": _rising() for i in range(5)}  # 5 < min_symbols=20
    assert compute_rs_ratings(small) == {}


def test_short_history_symbols_excluded_from_distribution():
    uni = _universe(25)
    uni["SHORT"] = _rising(n=100)  # insufficient → excluded, not None-injected
    ratings = compute_rs_ratings(uni)
    assert "SHORT" not in ratings
    assert len(ratings) == 25


def test_zero_dispersion_universe_is_empty():
    # All symbols identical (flat) → zero relative-strength dispersion → no fabricated leadership.
    flat_uni = {f"S{i:02d}": _flat() for i in range(30)}
    assert compute_rs_ratings(flat_uni) == {}


def test_params_validation():
    with pytest.raises(ValueError):
        RsRatingParams(q1_lb=200, q2_lb=100)            # must be increasing
    with pytest.raises(ValueError):
        RsRatingParams(leader_pct=20, laggard_pct=80)   # laggard < leader
    with pytest.raises(ValueError):
        RsRatingParams(q1_weight=0.0)


# ── enrichment vote (measure-then-weight soft tag) ───────────────────────────


def _sig(rating: int) -> RsRatingSignal:
    p = RsRatingParams()
    return RsRatingSignal(
        symbol="005930",
        rating=rating,
        weighted_score=0.5,
        is_leader=rating >= p.leader_pct,
        is_laggard=rating <= p.laggard_pct,
    )


def test_rs_rating_vote_leader():
    v = rs_rating_vote(_sig(95))
    assert v is not None
    assert v.votes == [TAG_RS_LEADER]
    assert v.family_scores == {}            # measure-then-weight: 랭킹 무영향
    assert v.allowed_playbooks == []        # soft tag — no playbook/level/activation
    assert v.engine_name == "rs_rating"


def test_rs_rating_vote_laggard():
    v = rs_rating_vote(_sig(5))
    assert v.votes == [TAG_RS_LAGGARD]


def test_rs_rating_vote_neutral_emits_raw_no_tag():
    # S3b-7: mid-pack은 leader/laggard 태그가 없지만 momentum 스코어링용 rating raw는 emit(votes=[]).
    # selection-bias 차단(rated 전부 unconditional). signal None만 omit.
    v = rs_rating_vote(_sig(50))
    assert v is not None
    assert v.votes == []                          # 중립 = 태그 없음(랭킹/cohort 무영향)
    assert v.raw_factors == {"rs_rating": 50.0}   # rating raw는 unconditional
    assert rs_rating_vote(None) is None           # no rating → omit


def test_rs_rating_vote_leader_laggard_carry_raw():
    # S3b-7: leader/laggard도 같은 raw rating을 함께 emit(momentum affine 입력).
    assert rs_rating_vote(_sig(95)).raw_factors == {"rs_rating": 95.0}
    assert rs_rating_vote(_sig(5)).raw_factors == {"rs_rating": 5.0}


class _FakeRsProvider:
    def __init__(self, by_symbol):
        self._m = by_symbol

    def get_rs_rating(self, symbol):
        return self._m.get(symbol)


def test_enrich_rs_rating_omits_without_provider():
    assert enrich_rs_rating("005930") == []


def test_enrich_rs_rating_with_provider():
    prov = _FakeRsProvider({"005930": _sig(95)})
    votes = enrich_rs_rating("005930", rs_rating_provider=prov)
    assert len(votes) == 1 and votes[0].votes == [TAG_RS_LEADER]


def test_enrich_rs_rating_provider_returns_none_is_empty():
    prov = _FakeRsProvider({})  # symbol not in liquid pool → None
    assert enrich_rs_rating("005930", rs_rating_provider=prov) == []
