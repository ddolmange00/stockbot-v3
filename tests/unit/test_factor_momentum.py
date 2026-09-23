"""Residual & dynamic momentum — cross-sectional factor signals (V2 engine port)."""
from __future__ import annotations

import ast
import math
from pathlib import Path

import pytest

from stockbot.strategies.signals.enrich import (
    TAG_DYNAMIC_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER,
    dynamic_momentum_vote,
    enrich_factor_momentum,
    residual_momentum_vote,
)
from stockbot.strategies.signals.enrich.momentum import (
    TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
)
from stockbot.strategies.signals.factors.factor_momentum import (
    FACTOR_DOWN_DAYS_MIN_ENV,
    DynamicMomentumParams,
    DynamicMomentumSignal,
    ResidualMomentumParams,
    ResidualMomentumSignal,
    _annualized_std,
    _env_min_down_days,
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
    assert res.avg_beta == pytest.approx(1.5, abs=1e-3)        # OLS recovers the hedge beta
    assert res.residual_mom == pytest.approx(0.0, abs=1e-3)    # residual ≈ 0 (pure beta exposure)
    assert res.n_days >= p.min_residual_days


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
    assert res.residual_mom == pytest.approx(0.0, abs=1e-3)   # absorbed by the intercept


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
        return out.residual_mom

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
    # skip window did not leak — 전체 창 값도 하락일 파티션도 동일해야 한다.
    assert r_base.residual_mom == pytest.approx(r_spk.residual_mom, abs=1e-9)
    assert r_base.down_residual_mom == pytest.approx(r_spk.down_residual_mom, abs=1e-9)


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


# ───────────────────────────────── 하락일 파티션(역행 강도 · DK-18 S7(b))


def _det_series(n: int = 460) -> tuple[list[float], list[float]]:
    """RNG 없는 결정론 (종목, 시장) 종가쌍 — 회귀 락의 고정 입력."""
    mkt = [1000.0]
    stk = [100.0]
    for i in range(n - 1):
        rm = 0.013 * math.sin(i * 0.37) + 0.004 * math.cos(i * 1.13)
        rs = 0.9 * rm + 0.011 * math.sin(i * 0.71 + 0.4) + 0.0006
        mkt.append(mkt[-1] * (1.0 + rm))
        stk.append(stk[-1] * (1.0 + rs))
    return stk, mkt


def test_residual_momentum_value_regression_lock():
    """하락일 파티션 도입 전(HEAD) 산출과 동일해야 한다 — 허용 오차는 플랫폼 libm 의 마지막 ulp 뿐.

    아래 세 상수는 파티션 분기를 넣기 전 코드로 같은 결정론 입력을 돌려 얻은 값이다
    (2026-09-03 실측 대조: 60 시드 x 460봉 + 40종목 횡단면에서 exact mismatch 0).
    파티션은 같은 잔차를 한 번 더 세는 것뿐이라 전체 창 값은 절대 움직이면 안 된다.
    비교는 상대오차 1e-12 다: Windows x86-64 실측값과 맥 arm64 는 마지막 ulp(≈1e-17)만 다르고
    (2026-09-23 맥 러너 실측 2.7816012770432650e-2 vs 2.7816012770432438e-2), 알고리즘 회귀는
    그보다 수십 자릿수 크게 움직인다.
    """
    stock, mkt = _det_series()
    res = compute_residual_momentum_value(stock, mkt)
    assert res is not None
    assert math.isclose(res.residual_mom, 0.027816012770432438, rel_tol=1e-12, abs_tol=0.0)
    assert math.isclose(res.avg_beta, 0.9004601467449732, rel_tol=1e-12, abs_tol=0.0)
    assert res.n_days == 252


def test_down_partition_counts_only_market_down_days():
    """하락일 파티션 = 시장 수익률 < 0 세션의 잔차만. 표본 수·부분합 관계를 실제로 검증."""
    stock, mkt = _det_series()
    p = ResidualMomentumParams()
    res = compute_residual_momentum_value(stock, mkt, p)
    assert res is not None
    # 시장 하락일 수를 독립 재계산(12-1 창 안, β 추정 가능 구간) → 파티션 표본과 같은 자릿수여야 한다.
    m_rets = [mkt[i] / mkt[i - 1] - 1.0 for i in range(1, len(mkt))]
    window = m_rets[len(m_rets) - p.skip_days - p.lookback_days:len(m_rets) - p.skip_days]
    assert res.down_days_n == sum(1 for r in window if r < 0.0)
    assert 0 < res.down_days_n < res.n_days
    assert res.down_residual_mom is not None


def test_down_partition_below_floor_is_none_not_zero():
    """하락일 표본이 floor 미만이면 None(측정 불가) — 0 으로 강등하지 않는다(원칙 D)."""
    stock, mkt = _det_series()
    p = ResidualMomentumParams(min_down_days=10_000)   # 도달 불가 floor
    res = compute_residual_momentum_value(stock, mkt, p)
    assert res is not None
    assert res.down_residual_mom is None
    assert res.down_days_n > 0          # 몇 일이었는지는 그대로 보고(커버리지 각인)
    # 전체 창 축은 floor 와 무관하게 불변.
    base = compute_residual_momentum_value(stock, mkt, ResidualMomentumParams())
    assert base is not None and res.residual_mom == base.residual_mom


def test_down_days_floor_env_override(monkeypatch):
    """FACTOR_DOWN_DAYS_MIN 이 기본 생성 params 에 도달한다(부재/무효 → prior 20)."""
    monkeypatch.delenv(FACTOR_DOWN_DAYS_MIN_ENV, raising=False)
    assert _env_min_down_days() == 20
    assert ResidualMomentumParams().min_down_days == 20
    monkeypatch.setenv(FACTOR_DOWN_DAYS_MIN_ENV, "45")
    assert ResidualMomentumParams().min_down_days == 45
    for bad in ("0", "-3", "abc", "  "):
        monkeypatch.setenv(FACTOR_DOWN_DAYS_MIN_ENV, bad)
        assert _env_min_down_days() == 20


def test_counter_trend_leader_is_not_the_low_beta_artifact():
    """역행 리더는 **β 헤지 후** 잔차로 뽑힌다 — 저베타 방어주가 자동 리더가 되면 안 된다.

    유니버스 = 같은 알파를 가진 저베타(0.3)와 고베타(1.4) 그룹. 원시 상대수익(종목-지수)이면
    하락장에서 저베타가 전부 상위를 먹지만, 잔차 파티션은 알파가 같으므로 저베타 그룹이
    리더를 독식하지 않아야 한다.
    """
    n = _enough() + 5
    mkt, m_rets = _varied_market(n)
    uni: dict[str, list[float]] = {}
    betas = {}
    for k in range(40):
        beta = 0.3 if k % 2 == 0 else 1.4
        alpha = 0.0002 + 0.000004 * k     # 알파는 베타와 무관하게 단조 증가
        closes = [100.0]
        for i, r in enumerate(m_rets):
            closes.append(closes[-1] * (1.0 + beta * r + alpha + 0.0009 * math.sin(i * 0.21 + k)))
        uni[f"S{k:02d}"] = closes
        betas[f"S{k:02d}"] = beta
    out = compute_residual_momentum_map(uni, mkt)
    assert len(out) == 40
    leaders = [s for s, v in out.items() if v.is_counter_trend_leader]
    assert leaders, "역행 리더가 하나도 없으면 축이 죽은 것"
    # 저베타만으로 채워지지 않았음을 실제로 확인(원시 상대수익 축이었다면 전원 0.3 이었다).
    assert any(betas[s] == 1.4 for s in leaders)
    # 대조군 = **원시 상대수익의 하락일 합**(= 우리가 기각한 순진한 역행 강도 구현).
    # 하락일엔 (beta-1)*r_m 이 저베타에게 양의 보너스를 주므로 상위가 저베타로 도배된다 —
    # 같은 유니버스에서 그 편향이 실제로 발생함을 보이고, 잔차 축은 그렇지 않음을 대조한다.
    raw_down: dict[str, float] = {}
    for sym, closes in uni.items():
        rs = [closes[i] / closes[i - 1] - 1.0 for i in range(1, len(closes))]
        raw_down[sym] = sum(
            rs[i] - m_rets[i] for i in range(len(m_rets)) if m_rets[i] < 0.0
        )
    raw_top = sorted(raw_down, key=lambda k: raw_down[k], reverse=True)[:8]
    assert all(betas[s] == 0.3 for s in raw_top)   # 원시 축은 실제로 저베타 편향


def test_down_partition_unrankable_axis_does_not_kill_full_window_axis():
    """하락일 부분 모집단이 min_symbols 미만이면 **그 축만** 무랭크(전체 창 축은 그대로)."""
    uni, mkt = _residual_universe(30)
    out = compute_residual_momentum_map(uni, mkt, ResidualMomentumParams(min_down_days=10_000))
    assert len(out) == 30                     # 전체 창 축 생존
    assert all(v.rating >= 1 for v in out.values())
    assert all(v.down_rating is None for v in out.values())
    assert not any(v.is_counter_trend_leader or v.is_counter_trend_laggard for v in out.values())


def test_counter_trend_votes_emitted_and_absent_when_unmeasured():
    """COUNTER_TREND 태그는 down_rating 이 있을 때만 붙는다(측정 불가 != 열위)."""
    lead = ResidualMomentumSignal(
        symbol="A", residual_mom=0.1, avg_beta=1.0, n_days=252, rating=50,
        is_leader=False, is_laggard=False,
        down_residual_mom=0.05, down_days_n=100, down_rating=90,
        is_counter_trend_leader=True, is_counter_trend_laggard=False,
    )
    v = residual_momentum_vote(lead)
    assert v is not None and v.votes == [TAG_COUNTER_TREND_LEADER]
    lag = ResidualMomentumSignal(
        symbol="B", residual_mom=0.1, avg_beta=1.0, n_days=252, rating=50,
        is_leader=False, is_laggard=False,
        down_residual_mom=-0.05, down_days_n=100, down_rating=5,
        is_counter_trend_leader=False, is_counter_trend_laggard=True,
    )
    assert residual_momentum_vote(lag).votes == [TAG_COUNTER_TREND_LAGGARD]
    unmeasured = ResidualMomentumSignal(
        symbol="C", residual_mom=0.1, avg_beta=1.0, n_days=252, rating=50,
        is_leader=False, is_laggard=False,
    )
    v3 = residual_momentum_vote(unmeasured)
    assert v3 is not None and v3.votes == []
    # 전체 창 축과 공존 가능(포함관계 아님).
    both = ResidualMomentumSignal(
        symbol="D", residual_mom=0.9, avg_beta=1.0, n_days=252, rating=95,
        is_leader=True, is_laggard=False,
        down_residual_mom=0.4, down_days_n=100, down_rating=95,
        is_counter_trend_leader=True, is_counter_trend_laggard=False,
    )
    assert residual_momentum_vote(both).votes == [
        TAG_RESIDUAL_MOMENTUM_LEADER, TAG_COUNTER_TREND_LEADER
    ]
    # 랭킹 채널(raw_factors)은 무접촉 — 역행 축은 아직 가중 0(measure-then-weight).
    assert set(residual_momentum_vote(both).raw_factors) == {"residual_mom_rating"}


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


# ── 커널 승격(DK-18 S11-f) 락 ────────────────────────────────────────────────────────────────
# 순수 수학·태그 어휘는 ``stockbot.market_data.factor_momentum`` 이 소유하고, 구 전략-계층 경로는
# re-export 셔틀이다. 아래 세 테스트가 ①구 경로 import 무변경 동작 ②커널이 계층 경계 밖(us_trade
# 가 부를 수 있는 자리)에 있음 ③태그 정의 자리가 커널 한 곳임을 잠근다. 이 파일의 나머지 테스트는
# 전부 **구 경로**로 import 해 수학을 검증하므로(파일 상단), 그 자체가 셔틀의 실경로 회귀다.


def test_legacy_path_reexports_the_kernel_objects():
    """구 경로(``trade.strategy.signals.factors.factor_momentum``)의 모든 공개 이름 == 커널 **같은 객체**.

    셔틀이 재구현으로 변질되면(또는 커널에 이름이 추가됐는데 셔틀이 안 따라오면) 여기서 깨진다.
    """
    from stockbot.market_data import factor_momentum as kernel
    from stockbot.strategies.signals.factors import factor_momentum as legacy

    assert sorted(legacy.__all__) == sorted(kernel.__all__)
    for name in kernel.__all__:
        assert getattr(legacy, name) is getattr(kernel, name), name
    # 구 경로로 직접 검증하던 내부 헬퍼도 경로 호환 대상이다(이 파일 상단 import).
    for private in ("_annualized_std", "_env_min_down_days", "_rolling_beta",
                    "_ols_alpha_beta", "_percentile_rank", "_pct_changes", "_finite"):
        assert getattr(legacy, private) is getattr(kernel, private), private


def test_kernel_lives_outside_the_us_layer_boundary():
    """승격 위치가 ``us_trade`` 가 import 할 수 있는 커널인지 — 경계 테스트의 금지 prefix 로 판정.

    ``trade.shared.quant.*`` 는 금지 목록에 없어야 하고, 구 경로(``trade.strategy.*``)는 있어야
    한다. 이 단언이 깨지면 S11-f 승격의 전제(US 직접 import 가능)가 무너진 것이다.
    """
    from tests.unit.test_us_layer_boundary import _FORBIDDEN_PREFIXES

    kernel_mod = "stockbot.market_data.factor_momentum"
    legacy_mod = "stockbot.strategies.signals.factors.factor_momentum"
    assert not any(
        kernel_mod == p or kernel_mod.startswith(p + ".") for p in _FORBIDDEN_PREFIXES
    )
    # 단일 트리에서는 KR/US 가 같은 stage 패키지를 쓰므로 구 경로 금지 단언은 없다 — 커널이
    # 시장 무관 패키지(market_data)에 있다는 사실만 잠근다.
    assert legacy_mod.startswith("stockbot.strategies.") and kernel_mod.startswith("stockbot.market_data.")
    # 대조군 라벨도 같은 이유로 커널(contracts)에 있어야 한다.
    control_mod = "stockbot.shared.contracts.candidate_schema"
    assert not any(
        control_mod == p or control_mod.startswith(p + ".") for p in _FORBIDDEN_PREFIXES
    )


def test_tag_vocabulary_has_exactly_one_definition_site():
    """태그 6종의 정의 자리는 커널 **한 곳**. KR enrich 경로·US 어댑터는 그 객체를 re-export 한다."""
    from stockbot.market_data import factor_momentum as kernel
    from stockbot.markets.us.sources import us_factor_provider as ufp
    from stockbot.strategies.signals.enrich import momentum as kr_enrich

    for name in ("TAG_RESIDUAL_MOMENTUM_LEADER", "TAG_RESIDUAL_MOMENTUM_LAGGARD",
                 "TAG_DYNAMIC_MOMENTUM_LEADER", "TAG_DYNAMIC_MOMENTUM_LAGGARD",
                 "TAG_COUNTER_TREND_LEADER", "TAG_COUNTER_TREND_LAGGARD"):
        assert getattr(kr_enrich, name) is getattr(kernel, name), name
    for name in ("TAG_RESIDUAL_MOMENTUM_LEADER", "TAG_RESIDUAL_MOMENTUM_LAGGARD",
                 "TAG_COUNTER_TREND_LEADER", "TAG_COUNTER_TREND_LAGGARD"):
        assert getattr(ufp, name) is getattr(kernel, name), name
    # 커널 밖에서 이 6 문자열을 **상수로 다시 선언**하지 않는다(사본 재발 차단 = S11-f 가 없앤 그
    # 이원화). AST 로 assignment 의 값만 본다 — ``engine_lens`` 처럼 리터럴을 **dict 키**로 쓰는
    # 표시 레지스트리는 대상이 아니다(그 파일은 50여 태그를 전부 리터럴 키로 두는 별개 규약이고,
    # 값 선언이 아니라 소비다). 이 테스트가 잠그는 것은 "같은 태그를 두 곳에서 정의"뿐이다.
    repo = Path(__file__).resolve().parents[2]
    literals = {
        "RESIDUAL_MOMENTUM_LEADER", "RESIDUAL_MOMENTUM_LAGGARD",
        "DYNAMIC_MOMENTUM_LEADER", "DYNAMIC_MOMENTUM_LAGGARD",
        "COUNTER_TREND_LEADER", "COUNTER_TREND_LAGGARD",
    }
    kernel_file = Path(kernel.__file__).resolve()
    offenders: dict[str, list[str]] = {}
    for py in (repo / "stockbot").rglob("*.py"):
        if py.resolve() == kernel_file:
            continue
        tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
        hits = [
            node.value.value
            for node in ast.walk(tree)
            if isinstance(node, (ast.Assign, ast.AnnAssign))
            and isinstance(node.value, ast.Constant)
            and node.value.value in literals
        ]
        if hits:
            offenders[str(py.relative_to(repo))] = hits
    assert not offenders, f"tag strings may be DECLARED only in the kernel: {offenders}"
