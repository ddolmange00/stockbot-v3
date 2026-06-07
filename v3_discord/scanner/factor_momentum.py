"""Residual & Dynamic momentum — cross-sectional factor signals (V2 engine port).

Two complementary academic momentum factors, ported 1:1 from V2's pure math (the V2
yfinance/FDR fetch is US-oriented and NOT ported — V3 feeds adjusted KR closes from its
existing KRX daily-history path):

* **Residual Momentum** (Blitz-Huij-Martens 2011, J. Empirical Finance): 12-1 momentum on
  the RESIDUALS after hedging out market beta. Each stock's daily returns are regressed on
  the market's daily returns with a ROLLING OLS (β_t estimated from the prior
  ``beta_window`` days, V2's honesty fix against in-sample β leakage); the residual
  ``resid_t = r_t - (alpha_t + beta_t * r_m,t)`` is cumulated over the lookback window AFTER skipping the
  most recent ``skip_days`` (the 12-1 skip-month). Sharpe ≈ 2x total momentum, momentum-crash
  resistant. CROSS-SECTIONAL: rank residual-momentum across the liquid universe (like RS).

* **Dynamic Momentum** (Daniel-Moskowitz 2016, JFE "Momentum Crashes"): volatility-scaled
  momentum. raw 12-1 momentum x clamp(``vol_target`` / sigma_6m). sigma_6m is the trailing 6-month
  realized (annualized) vol; the scale deleverages in high-vol (crash) regimes. CROSS-SECTIONAL.

Both are pure (stdlib only, no I/O). They take a stock close series + the MARKET (KOSPI index)
close series — the live KRX-authed fetch of those series lives in ``krx_factor_provider.py``;
this module only does the OLS / vol-scaling / cumulation math and the cross-sectional ranking.

Look-ahead discipline (원칙 A): every window is TRAILING. The caller supplies COMPLETED bars
only (≤ latest_completed_date); the skip-month and vol windows look only backward; the rolling
β at time t uses bars strictly before t. No future bar enters any computation.

measure-then-weight (V3 ⑤): this module only produces the per-symbol factor values + the
cross-sectional leader/laggard flags. The funnel vote (``signal_enrichment``) sets
``family_scores={}`` so these factors have ZERO ranking / activation weight until the Track2
forward verdict measures their edge. No magic absolute thresholds: leadership is a relative
percentile within the day's cross-section (self-normalizing), every cut in the params dataclass.
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass

# ─────────────────────────────────────────────────────────────────────────────
# params (V2-confirmed constants; all overridable — magic-numbers→frozen dataclass)
# ─────────────────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class ResidualMomentumParams:
    """Residual momentum windows (V2 residual_momentum.py). Trading-day units.

    V2: lookback 12M ≈ 252d, skip 1M ≈ 21d, rolling β window ≈ 126d (6M, Blitz-Huij-Martens
    36-month daily-equivalent honesty fix). leader/laggard = cross-sectional percentile cuts.
    """

    lookback_days: int = 252       # 12개월 거래일 (잔차 누적 구간)
    skip_days: int = 21            # 1개월 skip (최근 1M 제외 — 12-1)
    beta_window: int = 126         # rolling OLS β window (6M, in-sample β leakage 방지)
    min_beta_obs: int = 20         # OLS 한 윈도우 최소 표본(미만 → 그 시점 잔차 skip)
    min_residual_days: int = 60    # 누적 잔차 최소 일수(미만 → None, V2 graceful)
    leader_pct: int = 80           # rating >= → residual-momentum leader
    laggard_pct: int = 20          # rating <= → residual-momentum laggard
    min_symbols: int = 20          # cross-sectional 분포 최소 표본(미만 → 무랭크)

    def __post_init__(self) -> None:
        if not (self.skip_days > 0 and self.lookback_days > 0):
            raise ValueError("lookback_days, skip_days must be > 0")
        if self.beta_window < self.min_beta_obs:
            raise ValueError("beta_window must be >= min_beta_obs")
        if self.min_residual_days < 1:
            raise ValueError("min_residual_days must be >= 1")
        if not (1 <= self.laggard_pct < self.leader_pct <= 99):
            raise ValueError("require 1 <= laggard_pct < leader_pct <= 99")
        if self.min_symbols < 1:
            raise ValueError("min_symbols must be >= 1")


@dataclass(frozen=True)
class DynamicMomentumParams:
    """Vol-scaled momentum windows (V2 dynamic_momentum.py, Daniel-Moskowitz 2016)."""

    lookback_days: int = 252       # 12개월 (raw 12-1 momentum 구간)
    skip_days: int = 21            # 1개월 skip
    vol_window: int = 126          # 6개월 realized vol 윈도우 (skip 미적용 — 최신 vol)
    vol_target: float = 0.12       # annualized 목표 변동성 (equity 표준 12%)
    vol_scale_min: float = 0.25    # vol_scale clamp 하한 (극단 deleverage 방지)
    vol_scale_max: float = 4.0     # vol_scale clamp 상한 (극단 leverage 차단)
    min_window_returns: int = 60   # 12-1 윈도우 최소 일수(미만 → None, V2 graceful)
    leader_pct: int = 80
    laggard_pct: int = 20
    min_symbols: int = 20

    def __post_init__(self) -> None:
        if not (self.skip_days > 0 and self.lookback_days > 0 and self.vol_window > 0):
            raise ValueError("lookback_days, skip_days, vol_window must be > 0")
        if not (math.isfinite(self.vol_target) and self.vol_target > 0):
            raise ValueError("vol_target must be finite > 0")
        if not (0 < self.vol_scale_min < self.vol_scale_max):
            raise ValueError("require 0 < vol_scale_min < vol_scale_max")
        if self.min_window_returns < 1:
            raise ValueError("min_window_returns must be >= 1")
        if not (1 <= self.laggard_pct < self.leader_pct <= 99):
            raise ValueError("require 1 <= laggard_pct < leader_pct <= 99")
        if self.min_symbols < 1:
            raise ValueError("min_symbols must be >= 1")


# ─────────────────────────────────────────────────────────────────────────────
# signals
# ─────────────────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class ResidualMomentumSignal:
    symbol: str
    residual_mom: float    # skip 후 lookback 누적 잔차 (decimal, 0.10 = +10%)
    avg_beta: float        # rolling β 평균 (관측용)
    n_days: int            # 잔차 누적에 실제 사용된 일수
    rating: int            # 1-99 cross-sectional percentile (99 = strongest residual mom)
    is_leader: bool
    is_laggard: bool


@dataclass(frozen=True)
class DynamicMomentumSignal:
    symbol: str
    raw_mom: float         # 12-1M cumulative return (skip 적용)
    realized_vol: float    # 6M annualized realized vol
    vol_scale: float       # clamp(vol_target / realized_vol)
    dynamic_mom: float     # raw_mom * vol_scale
    rating: int            # 1-99 cross-sectional percentile
    is_leader: bool
    is_laggard: bool


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _pct_changes(closes: Sequence[float]) -> list[float]:
    """Simple daily returns r_t = close_t/close_{t-1} - 1 (drops non-finite/non-positive base)."""
    out: list[float] = []
    for i in range(1, len(closes)):
        prev = closes[i - 1]
        cur = closes[i]
        if not (_finite(prev) and _finite(cur)) or prev <= 0:
            out.append(math.nan)
            continue
        out.append(cur / prev - 1.0)
    return out


def _annualized_std(returns: Sequence[float], min_obs: int) -> float | None:
    """Sample-std annualized by √252 (V2 _annualized_std). None if too few / non-finite."""
    vals = [r for r in returns if _finite(r)]
    n = len(vals)
    if n < min_obs or n < 2:   # n>=2 for the (n-1) sample-variance denominator (Codex MINOR)
        return None
    mean = sum(vals) / n
    var = sum((r - mean) ** 2 for r in vals) / (n - 1)
    if var < 0:
        return None
    std = math.sqrt(var) * math.sqrt(252.0)
    return std if _finite(std) else None


def _percentile_rank(value: float, distribution: Sequence[float]) -> int:
    """cross-sectional percentile → 1-99 (self-inclusive ≤ ratio x 99, clamp[1,99]).

    Identical convention to rs_rating._percentile_rank (single source of percentile semantics).
    """
    if not distribution:
        return 50
    n = len(distribution)
    below = sum(1 for v in distribution if v <= value)
    rating = round(below / n * 99)
    return max(1, min(99, rating))


# ─────────────────────────────────────────────────────────────────────────────
# residual momentum (per-symbol)
# ─────────────────────────────────────────────────────────────────────────────


def _rolling_beta(
    y_returns: Sequence[float], x_returns: Sequence[float], window: int, min_obs: int
) -> list[tuple[float, float] | None]:
    """Per-time rolling OLS (alpha_t, beta_t): at each t, regress y on x over [t-window, t).

    V2 _rolling_ols_beta: β_t uses ONLY the prior ``window`` observations (strictly before t)
    — causal (no look-ahead), and avoids in-sample β leakage. Index < window → None; a window
    with degenerate var(x) → None (that t's residual is skipped by the caller).
    Returns a list aligned to y_returns (length == n); entries < window are None.
    """
    n = min(len(y_returns), len(x_returns))
    out: list[tuple[float, float] | None] = [None] * n
    if n < window + 1:
        return out
    for t in range(window, n):
        y_w = [y_returns[i] for i in range(t - window, t)]
        x_w = [x_returns[i] for i in range(t - window, t)]
        # finite-pair filter (NaN returns from a zero/missing base must not poison the OLS)
        pairs = [(a, b) for a, b in zip(y_w, x_w, strict=True) if _finite(a) and _finite(b)]
        m = len(pairs)
        if m < min_obs:
            continue
        mean_x = sum(b for _, b in pairs) / m
        mean_y = sum(a for a, _ in pairs) / m
        var_x = sum((b - mean_x) ** 2 for _, b in pairs)
        if var_x <= 1e-12:
            continue
        cov_xy = sum((b - mean_x) * (a - mean_y) for a, b in pairs)
        beta = cov_xy / var_x
        alpha = mean_y - beta * mean_x
        if not (_finite(alpha) and _finite(beta)):
            continue
        out[t] = (alpha, beta)
    return out


def compute_residual_momentum_value(
    stock_closes: Sequence[float],
    market_closes: Sequence[float],
    params: ResidualMomentumParams | None = None,
) -> tuple[float, float, int] | None:
    """Residual momentum 12-1 for one stock vs the market index.

    Returns ``(residual_mom, avg_beta, n_days)`` or None (insufficient / degenerate data).
    closes = oldest-first COMPLETED daily closes (caller drops today's forming bar). The stock
    and market series are aligned by trailing position (both end at the same completed session;
    the caller guarantees same-calendar series from one fetch window). V2 1:1.
    """
    p = params or ResidualMomentumParams()
    # align by trailing length so both series share the same recent sessions.
    n = min(len(stock_closes), len(market_closes))
    need = p.lookback_days + p.skip_days + p.beta_window + 2
    if n < need:
        return None
    s = list(stock_closes[-n:])
    m = list(market_closes[-n:])
    r_s = _pct_changes(s)   # length n-1
    r_m = _pct_changes(m)

    nr = min(len(r_s), len(r_m))
    if nr < p.lookback_days + p.skip_days + p.beta_window:
        return None
    r_s = r_s[-nr:]
    r_m = r_m[-nr:]

    # 12-1 window over RETURNS: skip the most recent skip_days, take the prior lookback_days.
    end_idx = nr - p.skip_days
    start_idx = max(0, end_idx - p.lookback_days)
    if end_idx - start_idx < p.min_residual_days:
        return None

    # rolling β over the full returns series (causal); residuals only on the 12-1 window.
    betas_ab = _rolling_beta(r_s, r_m, p.beta_window, p.min_beta_obs)

    residuals: list[float] = []
    betas: list[float] = []
    for i in range(start_idx, end_idx):
        ab = betas_ab[i]
        if ab is None:
            continue  # β_t not estimable (window/var) → skip this day's residual (V2)
        a_t, b_t = ab
        r_i = r_s[i]
        r_mi = r_m[i]
        if not (_finite(r_i) and _finite(r_mi)):
            continue
        residuals.append(r_i - (a_t + b_t * r_mi))
        betas.append(b_t)
    if len(residuals) < p.min_residual_days or not betas:
        return None
    residual_mom = sum(residuals)
    avg_beta = sum(betas) / len(betas)
    if not (_finite(residual_mom) and _finite(avg_beta)):
        return None
    return (residual_mom, avg_beta, len(residuals))


def compute_residual_momentum_map(
    stock_closes: Mapping[str, Sequence[float]],
    market_closes: Sequence[float],
    params: ResidualMomentumParams | None = None,
) -> dict[str, ResidualMomentumSignal]:
    """{symbol: closes} + market closes → {symbol: ResidualMomentumSignal} (cross-sectional).

    Per-symbol residual momentum is computed, then the values are ranked cross-sectionally into
    1-99 percentiles. Symbols with insufficient/degenerate data are excluded from the distribution
    AND the output (honest — never None-injected). Sub-min_symbols sample or zero dispersion →
    empty map (no fabricated leadership). Mirrors rs_rating.compute_rs_ratings.
    """
    p = params or ResidualMomentumParams()
    raw: dict[str, tuple[float, float, int]] = {}
    for sym, closes in stock_closes.items():
        val = compute_residual_momentum_value(closes, market_closes, p)
        if val is not None and _finite(val[0]):
            raw[sym] = val
    if len(raw) < p.min_symbols:
        return {}
    distribution = [v[0] for v in raw.values()]
    if max(distribution) == min(distribution):
        return {}  # zero cross-sectional dispersion → no variability to rank (honest)
    out: dict[str, ResidualMomentumSignal] = {}
    for sym, (rmom, beta, ndays) in raw.items():
        rating = _percentile_rank(rmom, distribution)
        out[sym] = ResidualMomentumSignal(
            symbol=sym,
            residual_mom=rmom,
            avg_beta=beta,
            n_days=ndays,
            rating=rating,
            is_leader=rating >= p.leader_pct,
            is_laggard=rating <= p.laggard_pct,
        )
    return out


# ─────────────────────────────────────────────────────────────────────────────
# dynamic momentum (per-symbol)
# ─────────────────────────────────────────────────────────────────────────────


def compute_dynamic_momentum_value(
    stock_closes: Sequence[float],
    params: DynamicMomentumParams | None = None,
) -> tuple[float, float, float, float] | None:
    """Vol-scaled momentum (Daniel-Moskowitz) for one stock. Market-independent (per-stock).

    Returns ``(raw_mom, realized_vol, vol_scale, dynamic_mom)`` or None. V2 1:1: raw 12-1M
    cumulative return (skip the most recent skip_days), realized 6M vol (trailing vol_window,
    skip NOT applied = latest vol), vol_scale = clamp(vol_target / realized_vol), dynamic =
    raw x vol_scale. closes = oldest-first COMPLETED daily closes.
    """
    p = params or DynamicMomentumParams()
    closes = list(stock_closes)
    rets = _pct_changes(closes)
    n = len(rets)
    if n < p.skip_days + p.vol_window + 2:
        return None

    # 12-1M window: skip most recent skip_days, take prior lookback_days.
    end_idx = n - p.skip_days
    start_idx = max(0, end_idx - p.lookback_days)
    window_rets = [r for r in rets[start_idx:end_idx] if _finite(r)]
    if len(window_rets) < p.min_window_returns:
        return None
    raw_mom = sum(window_rets)

    realized_vol = _annualized_std(rets[-p.vol_window:], p.min_window_returns)
    if realized_vol is None or realized_vol <= 0:
        return None

    vol_scale = p.vol_target / realized_vol
    vol_scale = max(p.vol_scale_min, min(p.vol_scale_max, vol_scale))
    dynamic_mom = raw_mom * vol_scale
    if not all(_finite(v) for v in (raw_mom, realized_vol, vol_scale, dynamic_mom)):
        return None
    return (raw_mom, realized_vol, vol_scale, dynamic_mom)


def compute_dynamic_momentum_map(
    stock_closes: Mapping[str, Sequence[float]],
    params: DynamicMomentumParams | None = None,
) -> dict[str, DynamicMomentumSignal]:
    """{symbol: closes} → {symbol: DynamicMomentumSignal} (cross-sectional rank of dynamic_mom).

    Per-symbol vol-scaled momentum computed, then ranked cross-sectionally into 1-99 percentiles.
    Insufficient/degenerate symbols excluded (honest). Sub-min_symbols / zero dispersion → empty.
    """
    p = params or DynamicMomentumParams()
    raw: dict[str, tuple[float, float, float, float]] = {}
    for sym, closes in stock_closes.items():
        val = compute_dynamic_momentum_value(closes, p)
        if val is not None and _finite(val[3]):
            raw[sym] = val
    if len(raw) < p.min_symbols:
        return {}
    distribution = [v[3] for v in raw.values()]   # rank by dynamic_mom
    if max(distribution) == min(distribution):
        return {}
    out: dict[str, DynamicMomentumSignal] = {}
    for sym, (rawm, vol, scale, dyn) in raw.items():
        rating = _percentile_rank(dyn, distribution)
        out[sym] = DynamicMomentumSignal(
            symbol=sym,
            raw_mom=rawm,
            realized_vol=vol,
            vol_scale=scale,
            dynamic_mom=dyn,
            rating=rating,
            is_leader=rating >= p.leader_pct,
            is_laggard=rating <= p.laggard_pct,
        )
    return out


__all__ = [
    "DynamicMomentumParams",
    "DynamicMomentumSignal",
    "ResidualMomentumParams",
    "ResidualMomentumSignal",
    "compute_dynamic_momentum_map",
    "compute_dynamic_momentum_value",
    "compute_residual_momentum_map",
    "compute_residual_momentum_value",
]
