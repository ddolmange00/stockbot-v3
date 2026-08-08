"""Residual & dynamic momentum — cross-sectional factor signals (V2 engine port)."""
from __future__ import annotations

import math

import pytest
from trade.strategy.signals.enrich import (
    TAG_DYNAMIC_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER,
    dynamic_momentum_vote,
    enrich_factor_momentum,
    residual_momentum_vote,
)
from trade.strategy.signals.factors.factor_momentum import (
    DynamicMomentumParams,
    DynamicMomentumSignal,
    ResidualMomentumParams,
    ResidualMomentumSignal,
    _annualized_std,
    _rolling_beta,
    compute_dynamic_momentum_map,
    compute_dynamic_momentum_value,
    compute_market_risk,
    compute_residual_momentum_map,
    compute_residual_momentum_value,
)

# ─────────────────────────────────────────────────────────────── builders


def _const_growth_closes(n: int, daily: float, start: float = 100.0) -> list[float]:
    """A series with a CONSTANT daily simple return `daily`."""
    out = [start]
    for _ in range(n - 1):
        out.append(out[-1] * (1.0 + daily))
    return out


def _varied_market(n: int, drift: float = 0.0006, amp: float = 0.012, start: float = 100.0):
    """A market series with NON-ZERO return variance (so OLS beta is estimable) + a drift.

    Returns (closes, daily_returns). The varied daily returns let the residual-momentum OLS
    actually fit a beta — a constant-return market has var(x)=0 and is degenerate by design.
    """
    rets = [drift + amp * math.sin(i * 0.37) + (0.003 if i % 11 == 0 else 0.0) for i in range(n - 1)]
    closes = [start]
    for r in rets:
        closes.append(closes[-1] * (1.0 + r))
    return closes, rets


def _enough(p: ResidualMomentumParams | None = None) -> int:
    p = p or ResidualMomentumParams()
    return p.lookback_days + p.skip_days + p.beta_window + 10


# ─────────────────────────────────────────────── rolling beta (known beta)


def test_rolling_beta_recovers_known_beta():
    # Construct y = 3.0 * x exactly (alpha=0, beta=3). x is a varied sequence.
    n = 200
    x = [math.sin(i * 0.3) * 0.01 + 0.0005 * (i % 7) for i in range(n)]
    beta_true = 3.0
    y = [beta_true * xi for xi in x]
    ab = _rolling_beta(y, x, window=126, min_obs=20)
    # the last estimable window should recover beta≈3 and alpha≈0.
    last = ab[-1]
    assert last is not None
    alpha, beta = last
    assert beta == pytest.approx(beta_true, abs=1e-6)
    assert alpha == pytest.approx(0.0, abs=1e-6)


def test_rolling_beta_is_causal_index_below_window_is_none():
    n = 200
    x = [0.001 * i for i in range(n)]
    y = [2.0 * xi for xi in x]
    ab = _rolling_beta(y, x, window=126, min_obs=20)
    assert all(v is None for v in ab[:126])     # < window → not estimable (causal)
    assert ab[126] is not None


def test_rolling_beta_degenerate_var_is_none():
    # constant x → var(x)=0 → no beta estimable.
    n = 200
    x = [0.001] * n
    y = [0.002 * i for i in range(n)]
    ab = _rolling_beta(y, x, window=126, min_obs=20)
    assert all(v is None for v in ab)


# ─────────────────────────────────────────────── residual momentum value


def test_residual_momentum_known_beta_zero_residual():
    # stock returns are EXACTLY beta*market (alpha 0) → residuals ≈ 0 → residual_mom ≈ 0,
    # while raw momentum is large. This is the whole point of residual momentum (hedge out beta).
    p = ResidualMomentumParams()
    n = _enough(p) + 5
    mkt, m_rets = _varied_market(n)   # NON-zero variance so OLS beta is estimable
    # Build stock so that its daily RETURN = 1.5 * market daily return each day.
    stock = [100.0]
    for r in m_rets:
        stock.append(stock[-1] * (1.0 + 1.5 * r))
    res = compute_residual_momentum_value(stock, mkt, p)
    assert res is not None
    residual_mom, avg_beta, n_days = res
    assert avg_beta == pytest.approx(1.5, abs=1e-3)        # OLS recovers the hedge beta
    assert residual_mom == pytest.approx(0.0, abs=1e-3)    # residual ≈ 0 (pure beta exposure)
    assert n_days >= p.min_residual_days


def test_constant_alpha_is_absorbed_by_intercept_zero_residual():
    # A CONSTANT daily excess return is captured by the OLS INTERCEPT (alpha_t), leaving ≈0
    # residual — this is the correct residual-momentum behavior (it measures the UN-explained
    # part, and a constant offset IS explained by the fitted intercept).
    p = ResidualMomentumParams()
    n = _enough(p) + 5
    mkt, m_rets = _varied_market(n)
    stock = [100.0]
    for r in m_rets:
        stock.append(stock[-1] * (1.0 + 1.0 * r + 0.001))   # constant +0.1%/day excess
    res = compute_residual_momentum_value(stock, mkt, p)
    assert res is not None
    assert res[0] == pytest.approx(0.0, abs=1e-3)   # absorbed by the intercept


def test_accelerating_outperformance_positive_residual():
    # An ACCELERATING (ramping) idiosyncratic excess return is NOT fully predicted by the lagged
    # trailing-window intercept → positive cumulative residual. Bigger ramp → bigger residual.
    p = ResidualMomentumParams()
    n = _enough(p) + 5
    mkt, m_rets = _varied_market(n)

    def residual_for(accel: float) -> float:
        stock = [100.0]
        for i, r in enumerate(m_rets):
            stock.append(stock[-1] * (1.0 + 1.0 * r + accel * i))
        out = compute_residual_momentum_value(stock, mkt, p)
        assert out is not None
        return out[0]

    flat = residual_for(0.0)
    ramp = residual_for(0.000005)
    assert flat == pytest.approx(0.0, abs=1e-3)
    assert ramp > 0.0
    assert ramp > flat


def test_residual_momentum_insufficient_data_is_none():
    p = ResidualMomentumParams()
    short = _const_growth_closes(p.lookback_days, 0.001)  # too short for lookback+skip+beta
    mkt, _ = _varied_market(p.lookback_days)
    assert compute_residual_momentum_value(short, mkt, p) is None


def test_residual_momentum_degenerate_market_is_none():
    # a constant-return market has var(returns)=0 → OLS beta never estimable → None (honest).
    p = ResidualMomentumParams()
    n = _enough(p) + 5
    flat_mkt = _const_growth_closes(n, 0.0008)
    stock = _const_growth_closes(n, 0.0010)
    assert compute_residual_momentum_value(stock, flat_mkt, p) is None


def test_residual_momentum_skip_month_excludes_recent_window():
    # If the most-recent skip_days have a huge anomalous move, residual momentum (which skips
    # them) must NOT reflect it — this is the 12-1 skip. We compare a series identical except
    # for a spike inside the skip window; residual_mom must be (nearly) unchanged.
    p = ResidualMomentumParams()
    n = _enough(p) + 5
    mkt, m_rets = _varied_market(n)
    base = [100.0]
    for r in m_rets:
        base.append(base[-1] * (1.0 + 1.0 * r + 0.0005))
    spiked = list(base)
    # blow up only the last few closes (inside skip_days) — must be excluded.
    for i in range(len(spiked) - 3, len(spiked)):
        spiked[i] *= 1.5
    r_base = compute_residual_momentum_value(base, mkt, p)
    r_spk = compute_residual_momentum_value(spiked, mkt, p)
    assert r_base is not None and r_spk is not None
    assert r_base[0] == pytest.approx(r_spk[0], abs=1e-9)   # skip window did not leak


# ─────────────────────────────────────────────── dynamic momentum value


def test_dynamic_momentum_vol_scaling_monotonic():
    # Same raw momentum, lower realized vol → larger vol_scale → larger dynamic_mom.
    # Build two series with the SAME 12-1 cumulative return but different recent vol.
    p = DynamicMomentumParams()
    n = p.skip_days + p.vol_window + p.lookback_days + 10

    def build(vol_amp: float) -> list[float]:
        closes = [100.0]
        for i in range(n):
            # smooth drift over the momentum window; oscillation only in the recent vol window.
            if i >= n - p.vol_window:
                r = 0.0005 + vol_amp * math.sin(i * 0.7)
            else:
                r = 0.0005
            closes.append(closes[-1] * (1.0 + r))
        return closes

    low_vol = compute_dynamic_momentum_value(build(0.002), p)
    high_vol = compute_dynamic_momentum_value(build(0.03), p)
    assert low_vol is not None and high_vol is not None
    assert low_vol[1] < high_vol[1]                 # realized_vol lower for low-vol series
    assert low_vol[2] > high_vol[2]                 # vol_scale larger when vol is lower
    # dynamic_mom = raw * scale; raw≈equal here, so the lower-vol one scales up more.
    assert low_vol[3] > high_vol[3]


def _low_vol_series(n: int, drift: float = 0.0005, amp: float = 0.0005, start: float = 100.0):
    """A series with a SMALL but non-zero return variance (so realized_vol > 0, vol_scale large)."""
    closes = [start]
    for i in range(n - 1):
        r = drift + amp * math.sin(i * 0.5)
        closes.append(closes[-1] * (1.0 + r))
    return closes


def test_dynamic_momentum_vol_scale_is_clamped():
    p = DynamicMomentumParams(vol_scale_min=0.25, vol_scale_max=4.0)
    n = p.skip_days + p.vol_window + p.lookback_days + 10
    # very low (but non-zero) vol → unclamped scale would explode; must clamp at max.
    closes = _low_vol_series(n, drift=0.0005, amp=0.00005)
    res = compute_dynamic_momentum_value(closes, p)
    assert res is not None
    _, _, vol_scale, _ = res
    assert p.vol_scale_min <= vol_scale <= p.vol_scale_max
    assert vol_scale == pytest.approx(p.vol_scale_max)   # tiny vol → clamps at max


def test_dynamic_momentum_insufficient_is_none():
    p = DynamicMomentumParams()
    short = _low_vol_series(p.skip_days + p.vol_window)
    assert compute_dynamic_momentum_value(short, p) is None


def test_dynamic_momentum_zero_vol_is_none():
    # a constant-return series has realized_vol=0 → can't scale → None (honest, no div-by-zero).
    p = DynamicMomentumParams()
    n = p.skip_days + p.vol_window + p.lookback_days + 10
    assert compute_dynamic_momentum_value(_const_growth_closes(n, 0.0005), p) is None


def test_dynamic_momentum_skip_excludes_recent():
    p = DynamicMomentumParams()
    n = p.skip_days + p.vol_window + p.lookback_days + 10
    base = _low_vol_series(n, drift=0.0005, amp=0.0005)
    spiked = list(base)
    # blow up a close OUTSIDE the recent vol window but INSIDE the skip window so raw_mom's
    # 12-1 window (which skips skip_days) is unaffected. The most-recent skip_days are excluded
    # from raw_mom; spike there must not change raw_mom.
    idx = len(spiked) - 2   # within the last skip_days
    spiked[idx] *= 1.5
    rb = compute_dynamic_momentum_value(base, p)
    rs = compute_dynamic_momentum_value(spiked, p)
    assert rb is not None and rs is not None
    assert rb[0] == pytest.approx(rs[0], abs=1e-9)   # raw_mom unaffected by skip-window spike


# ─────────────────────────────────────────────── annualized std helper


def test_annualized_std_known_value():
    # constant returns → zero std.
    assert _annualized_std([0.01] * 60, 20) == pytest.approx(0.0)
    # too few → None.
    assert _annualized_std([0.01] * 10, 20) is None


# ─────────────────────────────────────────────── cross-sectional maps


def _residual_universe(n_symbols: int) -> tuple[dict[str, list[float]], list[float]]:
    p = ResidualMomentumParams()
    n = _enough(p) + 5
    mkt, m_rets = _varied_market(n)   # non-zero variance → OLS beta estimable
    uni: dict[str, list[float]] = {}
    for k in range(n_symbols):
        # ACCELERATING idiosyncratic excess (ramp) — the lagged intercept can't fully absorb it,
        # so a bigger ramp → bigger cumulative residual → higher cross-sectional rank.
        accel = 0.0000003 * (k + 1)
        closes = [100.0]
        for i, r in enumerate(m_rets):
            closes.append(closes[-1] * (1.0 + 1.0 * r + accel * i))
        uni[f"S{k:02d}"] = closes
    return uni, mkt


def test_residual_map_ranks_cross_sectionally():
    uni, mkt = _residual_universe(30)
    out = compute_residual_momentum_map(uni, mkt)
    assert len(out) == 30
    assert out["S29"].rating > out["S00"].rating
    assert out["S29"].is_leader and out["S29"].rating >= 80
    assert out["S00"].is_laggard and out["S00"].rating <= 20


def test_residual_map_insufficient_sample_is_empty():
    uni, mkt = _residual_universe(5)   # < min_symbols=20
    assert compute_residual_momentum_map(uni, mkt) == {}


def test_residual_map_short_symbols_excluded():
    uni, mkt = _residual_universe(25)
    uni["SHORT"] = _const_growth_closes(100, 0.001)  # too short → excluded
    out = compute_residual_momentum_map(uni, mkt)
    assert "SHORT" not in out
    assert len(out) == 25


def test_dynamic_map_ranks_cross_sectionally():
    p = DynamicMomentumParams()
    n = p.skip_days + p.vol_window + p.lookback_days + 10
    # increasing drift (same vol amplitude) → increasing raw momentum → increasing dynamic_mom.
    uni = {
        f"S{k:02d}": _low_vol_series(n, drift=0.0002 * (k + 1), amp=0.0005) for k in range(30)
    }
    out = compute_dynamic_momentum_map(uni)
    assert len(out) == 30
    assert out["S29"].rating > out["S00"].rating
    assert out["S29"].is_leader and out["S00"].is_laggard


def test_dynamic_map_zero_dispersion_is_empty():
    p = DynamicMomentumParams()
    n = p.skip_days + p.vol_window + p.lookback_days + 10
    flat = {f"S{k:02d}": _low_vol_series(n, drift=0.0005, amp=0.0005) for k in range(30)}  # identical
    assert compute_dynamic_momentum_map(flat) == {}


def test_params_validation():
    with pytest.raises(ValueError):
        ResidualMomentumParams(beta_window=10, min_beta_obs=20)   # window < min_obs
    with pytest.raises(ValueError):
        ResidualMomentumParams(leader_pct=20, laggard_pct=80)
    with pytest.raises(ValueError):
        DynamicMomentumParams(vol_target=0.0)
    with pytest.raises(ValueError):
        DynamicMomentumParams(vol_scale_min=4.0, vol_scale_max=1.0)


# ─────────────────────────────────────────────── enrichment votes


def _res_sig(rating: int) -> ResidualMomentumSignal:
    p = ResidualMomentumParams()
    return ResidualMomentumSignal(
        symbol="005930", residual_mom=0.1, avg_beta=1.0, n_days=200, rating=rating,
        is_leader=rating >= p.leader_pct, is_laggard=rating <= p.laggard_pct,
    )


def _dyn_sig(rating: int) -> DynamicMomentumSignal:
    p = DynamicMomentumParams()
    return DynamicMomentumSignal(
        symbol="005930", raw_mom=0.2, realized_vol=0.3, vol_scale=0.4, dynamic_mom=0.08,
        rating=rating, is_leader=rating >= p.leader_pct, is_laggard=rating <= p.laggard_pct,
    )


def test_residual_vote_leader_and_laggard():
    v = residual_momentum_vote(_res_sig(95))
    assert v is not None and v.votes == [TAG_RESIDUAL_MOMENTUM_LEADER]
    assert v.family_scores == {} and v.allowed_playbooks == []
    assert v.engine_name == "residual_momentum"
    assert v.raw_factors == {"residual_mom_rating": 95.0}  # 랭킹 주입(momentum family 소비)
    assert residual_momentum_vote(_res_sig(5)).votes == [TAG_RESIDUAL_MOMENTUM_LAGGARD]


def test_dynamic_vote_leader_and_laggard():
    v = dynamic_momentum_vote(_dyn_sig(95))
    assert v is not None and v.votes == [TAG_DYNAMIC_MOMENTUM_LEADER]
    assert v.family_scores == {}
    assert v.engine_name == "dynamic_momentum"
    assert v.raw_factors == {"dynamic_mom_rating": 95.0}
    assert dynamic_momentum_vote(_dyn_sig(5)).votes == [TAG_DYNAMIC_MOMENTUM_LAGGARD]


def test_votes_neutral_emit_raw_unconditionally():
    """중립(rated)도 votes=[]+rating raw emit — rs_rating_vote 동형(mid-pack 이 momentum family 서
    빠지는 selection-conditioned 편향 방지·owner 2026-07-12 전부 주입). None(미랭크)만 omit."""
    v = residual_momentum_vote(_res_sig(50))
    assert v is not None and v.votes == [] and v.raw_factors == {"residual_mom_rating": 50.0}
    d = dynamic_momentum_vote(_dyn_sig(50))
    assert d is not None and d.votes == [] and d.raw_factors == {"dynamic_mom_rating": 50.0}
    assert residual_momentum_vote(None) is None
    assert dynamic_momentum_vote(None) is None


class _FakeFactorProvider:
    def __init__(self, residual=None, dynamic=None):
        self._r = residual
        self._d = dynamic

    def get_residual_momentum(self, symbol):
        return self._r.get(symbol) if self._r else None

    def get_dynamic_momentum(self, symbol):
        return self._d.get(symbol) if self._d else None


def test_enrich_factor_momentum_omits_without_providers():
    assert enrich_factor_momentum("005930") == []


def test_enrich_factor_momentum_both_tags():
    prov = _FakeFactorProvider(
        residual={"005930": _res_sig(95)}, dynamic={"005930": _dyn_sig(5)}
    )
    votes = enrich_factor_momentum(
        "005930", residual_momentum_provider=prov, dynamic_momentum_provider=prov
    )
    tags = {t for v in votes for t in v.votes}
    assert tags == {TAG_RESIDUAL_MOMENTUM_LEADER, TAG_DYNAMIC_MOMENTUM_LAGGARD}


def test_enrich_factor_momentum_provider_none_is_empty():
    prov = _FakeFactorProvider(residual={}, dynamic={})  # symbol not in pool → None
    assert (
        enrich_factor_momentum(
            "005930", residual_momentum_provider=prov, dynamic_momentum_provider=prov
        )
        == []
    )


# ---------------------------------------------------------------------------
# market risk (per-symbol 베타·변동성 — 리포트 투영용)
# ---------------------------------------------------------------------------


def _series_from_returns(returns: list[float], start: float = 100.0) -> list[float]:
    closes = [start]
    for r in returns:
        closes.append(closes[-1] * (1.0 + r))
    return closes


def test_market_risk_recovers_an_exact_beta():
    # 종목 수익률 = 2 x 지수 수익률 → 베타 2.0, 잔차 변동성 0.
    index_returns = [0.01 if i % 2 else -0.008 for i in range(80)]
    market = _series_from_returns(index_returns)
    stock = _series_from_returns([2.0 * r for r in index_returns])

    signal = compute_market_risk(stock, market)

    assert signal is not None
    assert signal.beta == pytest.approx(2.0, rel=1e-6)
    assert signal.window_days == 60
    assert signal.sample == 60
    assert signal.residual_vol_annual == pytest.approx(0.0, abs=1e-9)
    assert signal.realized_vol_annual > 0.0


def test_market_risk_needs_enough_observations():
    index_returns = [0.01, -0.01] * 10          # 20 수익률 < min_obs(30)
    market = _series_from_returns(index_returns)
    stock = _series_from_returns([1.5 * r for r in index_returns])

    assert compute_market_risk(stock, market) is None


def test_market_risk_refuses_a_flat_benchmark():
    # var(x) = 0 → 베타는 정의되지 않는다. 0 이나 1 로 강등하지 않는다(원칙 D).
    market = [2500.0] * 100
    stock = _series_from_returns([0.01 if i % 2 else -0.01 for i in range(99)])

    assert compute_market_risk(stock, market) is None


def test_market_risk_skips_non_finite_return_pairs():
    index_returns = [0.01 if i % 2 else -0.008 for i in range(80)]
    market = _series_from_returns(index_returns)
    stock = _series_from_returns([2.0 * r for r in index_returns])
    stock[-40] = 0.0    # 0 종가 → 인접 수익률 2개가 NaN/비유한

    signal = compute_market_risk(stock, market)

    assert signal is not None
    assert signal.sample < signal.window_days      # 오염 표본만 빠지고 나머지는 산다
