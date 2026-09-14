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

Residual momentum also carries a **down-day partition** (DK-18 S7(b)): the same residuals, summed
only over sessions where the MARKET return was negative (``r_m,t < 0``) → ``down_residual_mom``.
That is the "역행 강도" axis — 하락장에서도 오르는 종목. It must be read off the beta-hedged residual,
never off raw relative return (종목 마이너스 지수): KR 유니버스의 β 중앙값이 0.46 이라 원시 상대수익 상위는
저베타 방어주로 채워진다(2026-09-03 실측). The partition is cross-sectionally ranked exactly like
the full-window value (같은 percentile 규약) → COUNTER_TREND leader/laggard flags.

Both are pure (stdlib only, no I/O; the single ``os.getenv`` is a construction-time prior lookup —
:func:`_env_min_down_days`, approach_router 선례). They take a stock close series + the MARKET
(benchmark index) close series — the live authed fetch of those series lives in the market
adapters (KR ``krx_factor_provider.py`` · US ``us_factor_provider.py``); this module only does the
date alignment (:func:`date_align`), the OLS / vol-scaling / cumulation math, the cross-sectional
ranking, and the **tag vocabulary** those flags emit under.

KERNEL (DK-18 S11-f, 2026-09-05): 이 모듈은 원래 ``stockbot/strategies/signals/factors/factor_momentum.py``
에 있었고, ``us_trade/`` 는 계층 경계(``tests/unit/test_us_layer_boundary.py`` — ``stockbot.strategies``
import 금지)로 그것을 부르지 못해 계산 함수를 주입받고 태그 문자열을 리터럴로 복제했다. 순수 수학이
전략 계층에 얹혀 있던 것이 원인이라 커널(``stockbot.shared.quant``)로 승격했다 — ``sector_rs`` 선례와
같은 구조다(KR 엔진 기원이지만 커널에 있어 US 가 그대로 재사용). 구 경로는 re-export 셔틀로 남아
기존 import 가 전부 그대로 동작하고, KR/US 어댑터는 이제 **같은 객체**를 부른다(이원화 0).

Look-ahead discipline (원칙 A): every window is TRAILING. The caller supplies COMPLETED bars
only (≤ latest_completed_date); the skip-month and vol windows look only backward; the rolling
β at time t uses bars strictly before t. No future bar enters any computation.

Role boundary: this module only produces the per-symbol factor values + the
cross-sectional leader/laggard flags. The funnel vote (``signal_enrichment``) sets
``family_scores={}`` so these factors currently have ZERO ranking / activation weight
(weighting is wired prior-first). No magic absolute thresholds: leadership is a relative
percentile within the day's cross-section (self-normalizing), every cut in the params dataclass.

Tag routing (DK-18 S9-b, 2026-09-05) — where the COUNTER_TREND flags go once they become
``engine_votes`` tags (KR ``enrich.momentum.residual_momentum_vote`` · US
``us_factor_provider.UsFactorMomentumProvider.tags``), all at weight 0:
  · measurement — ``signal_unit_registry.MOMENTUM_TAGS`` (RS_LEADER 와 동일 import 계약) → the
    day-stratified / FDR-controlled forward edge table (``tag_edge_report.measure_tag_edges``).
    This is the ONLY place the axis can earn weight later, and only after a significant q.
  · entry evidence — ``stockbot.strategies.matrix.LEADERSHIP_EVIDENCE``: which 2nd-stage entry label
    (BREAKOUT_WAIT / SUPPORT_WAIT — 12-1 residual horizon, never an intraday wait) this fact
    corroborates + the sleeve horizon hint. Strings only; not a matrix row, not a screener, so
    candidate rank / scenario template / plan_qty are byte-identical with or without the tag.
  · grade axis — ``stockbot.shared.quant.candidate_grade`` LEADERSHIP (UNMEASURED_PRIOR label).
Ranking / sizing / order path consume none of these.
"""
from __future__ import annotations

import math
import os
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field

# 하락일 파티션 최소 표본 floor 의 env 이름(prior 20). scan 조립 경계가 params 를 주입하지 않아도
# ``ResidualMomentumParams()`` 기본 생성만으로 운영에 도달하도록 default_factory 로 해석한다.
FACTOR_DOWN_DAYS_MIN_ENV = "FACTOR_DOWN_DAYS_MIN"
_DOWN_DAYS_MIN_PRIOR = 20

# ─────────────────────────────────────────────────────────────────────────────
# 태그 어휘 (engine_votes 문자열 SSOT — 시장 중립)
# ─────────────────────────────────────────────────────────────────────────────
# 아래 신호 dataclass 의 boolean flag 들이 vote 로 나갈 때 쓰는 이름이다. 값을 여기 두는 이유:
# 태그를 내는 생산자가 **두 시장**(KR ``enrich.momentum.residual_momentum_vote`` · US
# ``us_factor_provider.UsFactorMomentumProvider.tags``)인데 어휘가 갈리면 측정 등록부
# (``signal_unit_registry.MOMENTUM_TAGS``)·근거 렌즈(``matrix.LEADERSHIP_EVIDENCE``)·데스크 투영이
# 시장별로 이원화된다. 구 SSOT 였던 ``enrich.momentum`` 은 이제 여기서 re-export 한다.

TAG_RESIDUAL_MOMENTUM_LEADER = "RESIDUAL_MOMENTUM_LEADER"


TAG_RESIDUAL_MOMENTUM_LAGGARD = "RESIDUAL_MOMENTUM_LAGGARD"


TAG_DYNAMIC_MOMENTUM_LEADER = "DYNAMIC_MOMENTUM_LEADER"


TAG_DYNAMIC_MOMENTUM_LAGGARD = "DYNAMIC_MOMENTUM_LAGGARD"


# 역행 강도(DK-18 S7(b)) — 잔차 모멘텀의 **하락일 파티션** 횡단면 리더/열위. "지수가 빠진 날에도
# 자기 힘으로 오른 종목". 전체 창 RESIDUAL_MOMENTUM_* 과 별 축이며 동시 부착될 수 있다(같은 잔차의
# 다른 구간 합이라 포함관계가 아니다). 파티션 표본 미달/무랭크면 둘 다 미부착(측정 불가 ≠ 열위).
TAG_COUNTER_TREND_LEADER = "COUNTER_TREND_LEADER"


TAG_COUNTER_TREND_LAGGARD = "COUNTER_TREND_LAGGARD"


def _env_min_down_days() -> int:
    """하락일 최소 표본 floor(부재/무효 → prior 20). approach_router._env_int 동형(fail-soft).

    prior 근거: 12-1 창(252 거래일)에서 지수 하락일은 대략 45~50%지만, 전체 창 floor
    (``min_residual_days``=60)를 하락일 서브셋에 그대로 요구하면 부분 표본 구간에서 축이
    통째로 죽는다. 실측 앵커 = KOSPI 최근 60 거래일 중 하락 25 일(2026-09-03 조사팀) →
    같은 비율이면 252 일 창의 하락일은 ~105 일이라 20 은 보수적 하한이다. 이 값은
    UNMEASURED_PRIOR 이며 forward 표본 축적 후 재교정 대상(원칙 E).
    """
    raw = os.getenv(FACTOR_DOWN_DAYS_MIN_ENV)
    if raw is None or str(raw).strip() == "":
        return _DOWN_DAYS_MIN_PRIOR
    try:
        v = int(str(raw).strip())
    except (TypeError, ValueError):
        return _DOWN_DAYS_MIN_PRIOR
    return v if v > 0 else _DOWN_DAYS_MIN_PRIOR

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
    # 하락일 파티션(역행 강도) 최소 표본 — 전체 창 floor(min_residual_days=60)를 하락일 서브셋에
    # 그대로 요구하면 축이 죽는다. env FACTOR_DOWN_DAYS_MIN(prior 20·근거=_env_min_down_days).
    # 미달 → down_residual_mom=None(정직 결측·0 강등 금지). 전체 창 값·rating 에는 무영향.
    min_down_days: int = field(default_factory=_env_min_down_days)

    def __post_init__(self) -> None:
        if not (self.skip_days > 0 and self.lookback_days > 0):
            raise ValueError("lookback_days, skip_days must be > 0")
        if self.beta_window < self.min_beta_obs:
            raise ValueError("beta_window must be >= min_beta_obs")
        if self.min_residual_days < 1:
            raise ValueError("min_residual_days must be >= 1")
        if self.min_down_days < 1:
            raise ValueError("min_down_days must be >= 1")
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
    """한 종목의 잔차 모멘텀 + **하락일 파티션**(역행 강도, DK-18 S7(b)).

    전체 창 축(``residual_mom``/``rating``/``is_leader``/``is_laggard``)은 종전 그대로다 — 하락일
    파티션은 같은 잔차를 시장 하락일에서만 다시 합한 **별 축**이고, 전체 창 값에 아무 영향을 주지
    않는다(회귀 락 = ``test_factor_momentum``). ``down_residual_mom`` 이 None 이면 하락일 표본이
    ``min_down_days`` 미만이라 **잴 수 없었다**는 뜻이며 0 이 아니다(원칙 D) — 이때 ``down_rating``
    도 None 이고 두 COUNTER_TREND 플래그는 False(날조 금지·"측정 불가"와 "리더 아님"을 구분하려면
    ``down_rating is None`` 을 읽는다).
    """

    symbol: str
    residual_mom: float    # skip 후 lookback 누적 잔차 (decimal, 0.10 = +10%)
    avg_beta: float        # rolling β 평균 (관측용)
    n_days: int            # 잔차 누적에 실제 사용된 일수
    rating: int            # 1-99 cross-sectional percentile (99 = strongest residual mom)
    is_leader: bool
    is_laggard: bool
    # 하락일 파티션(r_m,t < 0 세션만) — 역행 강도 축. None = 표본 미달(측정 불가·0 아님).
    down_residual_mom: float | None = None
    down_days_n: int = 0                      # 파티션에 실제 들어간 하락일 수(커버리지 각인)
    down_rating: int | None = None            # 1-99 cross-sectional percentile (하락일 분포)
    is_counter_trend_leader: bool = False     # down_rating >= leader_pct
    is_counter_trend_laggard: bool = False    # down_rating <= laggard_pct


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
# calendar alignment (residual regression prerequisite — market-neutral)
# ─────────────────────────────────────────────────────────────────────────────


def date_align(
    symbol_to_dated: Mapping[str, Mapping[str, float]],
    benchmark_dated: Mapping[str, float],
) -> tuple[dict[str, list[float]], list[float]]:
    """종목들을 벤치마크 **날짜 spine** 에 투영 → (정렬된 종목 종가, 시장 종가), 오래된→최신.

    Residual momentum REGRESSES stock returns on MARKET returns, so the two series MUST share the
    SAME calendar. :func:`compute_residual_momentum_map` takes ONE market series, so the
    benchmark's own trading dates are the common spine. On a date the symbol traded, its close is
    used; on a halted/missing date its last known close is carried forward (a 0-return that day,
    paired with the market's return on the SAME calendar date). A symbol with a LEADING gap (no
    close before the spine starts) cannot be aligned and is DROPPED — never fabricate a leading
    price. Dates the symbol has but the spine does not are ignored (they must not shift later
    values by one slot). 표본 하한·분산 가드는 하류 compute 함수가 자기 계약으로 건다.

    이력(원칙 B): 과거 KR 어댑터가 후행 **위치** 정렬(positional trailing)을 썼다가 결번(거래정지·
    결측 세션) 하루가 베타를 통째로 오염시키는 조용한 버그를 냈고(Codex MAJOR), 날짜 spine 투영으로
    고쳤다. 그 규약이 이 함수이며, KR/US 어댑터가 **같은 객체**를 부른다(S11-f 승격 — 사본 0).
    """
    spine = sorted(benchmark_dated)
    market_closes = [benchmark_dated[d] for d in spine]
    aligned: dict[str, list[float]] = {}
    for symbol, dated in symbol_to_dated.items():
        closes: list[float] = []
        last: float | None = None
        leading_gap = False
        for day in spine:
            if day in dated:
                last = dated[day]
            if last is None:
                leading_gap = True  # spine date precedes this symbol's first trade
                break
            closes.append(last)     # carry-forward on a halted date (0-return vs the market)
        if not leading_gap and len(closes) == len(spine):
            aligned[symbol] = closes
    return aligned, market_closes


# ─────────────────────────────────────────────────────────────────────────────
# residual momentum (per-symbol)
# ─────────────────────────────────────────────────────────────────────────────


def _ols_alpha_beta(
    y_window: Sequence[float], x_window: Sequence[float], min_obs: int
) -> tuple[float, float, int] | None:
    """One window's OLS of y on x → ``(alpha, beta, sample)``; None if unusable.

    Single implementation shared by the rolling (causal) estimator and the report-facing
    :func:`compute_market_risk` so both read one regression, not two. Non-finite pairs (a NaN
    return from a zero/missing base) are dropped before the fit; a degenerate ``var(x)`` or a
    sample below ``min_obs`` yields None instead of a fabricated slope.
    """
    pairs = [
        (a, b) for a, b in zip(y_window, x_window, strict=True) if _finite(a) and _finite(b)
    ]
    m = len(pairs)
    if m < min_obs:
        return None
    mean_x = sum(b for _, b in pairs) / m
    mean_y = sum(a for a, _ in pairs) / m
    var_x = sum((b - mean_x) ** 2 for _, b in pairs)
    if var_x <= 1e-12:
        return None
    cov_xy = sum((b - mean_x) * (a - mean_y) for a, b in pairs)
    beta = cov_xy / var_x
    alpha = mean_y - beta * mean_x
    if not (_finite(alpha) and _finite(beta)):
        return None
    return alpha, beta, m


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
        fit = _ols_alpha_beta(
            [y_returns[i] for i in range(t - window, t)],
            [x_returns[i] for i in range(t - window, t)],
            min_obs,
        )
        if fit is None:
            continue
        alpha, beta, _sample = fit
        out[t] = (alpha, beta)
    return out


@dataclass(frozen=True)
class ResidualMomentumValue:
    """:func:`compute_residual_momentum_value` 산출 — 전체 창 값 + 하락일 파티션.

    구 3-tuple ``(residual_mom, avg_beta, n_days)`` 을 대체한다(하락일 파티션이 붙으면서 arity 가
    바뀌므로 이름 있는 필드로 승격 — 위치 언패킹 오독 차단). 전체 창 세 값은 파티션 도입 전과
    **수치 동일**(회귀 락 = ``test_residual_momentum_value_regression_lock``).
    """

    residual_mom: float
    avg_beta: float
    n_days: int
    down_residual_mom: float | None   # 하락일 잔차 합. None = 하락일 표본 < min_down_days(측정 불가)
    down_days_n: int                  # 잔차 파티션에 실제 들어간 하락일 수


def compute_residual_momentum_value(
    stock_closes: Sequence[float],
    market_closes: Sequence[float],
    params: ResidualMomentumParams | None = None,
) -> ResidualMomentumValue | None:
    """Residual momentum 12-1 for one stock vs the market index (+ 하락일 파티션).

    Returns :class:`ResidualMomentumValue` or None (insufficient / degenerate data).
    closes = oldest-first COMPLETED daily closes (caller drops today's forming bar). The stock
    and market series are aligned by trailing position (both end at the same completed session;
    the caller guarantees same-calendar series from one fetch window). V2 1:1.

    하락일 파티션(DK-18 S7(b)) = **같은 잔차를 한 번 더 거르는 것뿐**이다: 시장 수익률이 음수인
    세션(``r_m,i < 0``)의 잔차만 따로 합한다. 잔차 자체가 β-헤지된 값이라 저베타 편향이 없다 —
    "지수가 빠진 날 자기 힘으로 버틴 정도". 전체 창 산출 경로·값은 손대지 않는다(동일 루프 1회
    통과 = 추가 fetch·추가 회귀 0).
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
    down_residuals: list[float] = []   # 하락일(r_m,i < 0) 잔차만 — 역행 강도 축
    for i in range(start_idx, end_idx):
        ab = betas_ab[i]
        if ab is None:
            continue  # β_t not estimable (window/var) → skip this day's residual (V2)
        a_t, b_t = ab
        r_i = r_s[i]
        r_mi = r_m[i]
        if not (_finite(r_i) and _finite(r_mi)):
            continue
        resid = r_i - (a_t + b_t * r_mi)
        residuals.append(resid)
        betas.append(b_t)
        if r_mi < 0.0:
            down_residuals.append(resid)
    if len(residuals) < p.min_residual_days or not betas:
        return None
    residual_mom = sum(residuals)
    avg_beta = sum(betas) / len(betas)
    if not (_finite(residual_mom) and _finite(avg_beta)):
        return None
    # 하락일 파티션: 표본 미달 또는 비유한 → None(정직 결측). down_days_n 은 사유가 표본인지
    # 계산 실패인지 읽히도록 항상 실제 관측 수를 낸다.
    down_days_n = len(down_residuals)
    down_residual_mom: float | None = None
    if down_days_n >= p.min_down_days:
        _down_sum = sum(down_residuals)
        if _finite(_down_sum):
            down_residual_mom = _down_sum
    return ResidualMomentumValue(
        residual_mom=residual_mom,
        avg_beta=avg_beta,
        n_days=len(residuals),
        down_residual_mom=down_residual_mom,
        down_days_n=down_days_n,
    )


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

    하락일 파티션(역행 강도)은 **두 번째 독립 횡단면**이다: ``down_residual_mom`` 을 실제로 낸
    종목들만 모아 같은 percentile 규약으로 매겨 COUNTER_TREND leader/laggard 를 판정한다. 그 부분
    모집단이 ``min_symbols`` 미만이거나 분산이 0 이면 **하락일 축만** 무랭크(down_rating=None·
    플래그 False)로 두고 전체 창 축은 그대로 낸다 — 한 축의 결측이 다른 축을 죽이지 않는다.
    """
    p = params or ResidualMomentumParams()
    raw: dict[str, ResidualMomentumValue] = {}
    for sym, closes in stock_closes.items():
        val = compute_residual_momentum_value(closes, market_closes, p)
        if val is not None and _finite(val.residual_mom):
            raw[sym] = val
    if len(raw) < p.min_symbols:
        return {}
    distribution = [v.residual_mom for v in raw.values()]
    if max(distribution) == min(distribution):
        return {}  # zero cross-sectional dispersion → no variability to rank (honest)
    # 하락일 분포 = down_residual_mom 을 낸 종목만(결측 제외 — 0 으로 채워 분포를 오염시키지 않는다).
    down_distribution = [
        v.down_residual_mom for v in raw.values() if v.down_residual_mom is not None
    ]
    down_rankable = (
        len(down_distribution) >= p.min_symbols
        and max(down_distribution) != min(down_distribution)
    )
    out: dict[str, ResidualMomentumSignal] = {}
    for sym, v in raw.items():
        rating = _percentile_rank(v.residual_mom, distribution)
        down_rating: int | None = None
        if down_rankable and v.down_residual_mom is not None:
            down_rating = _percentile_rank(v.down_residual_mom, down_distribution)
        out[sym] = ResidualMomentumSignal(
            symbol=sym,
            residual_mom=v.residual_mom,
            avg_beta=v.avg_beta,
            n_days=v.n_days,
            rating=rating,
            is_leader=rating >= p.leader_pct,
            is_laggard=rating <= p.laggard_pct,
            down_residual_mom=v.down_residual_mom,
            down_days_n=v.down_days_n,
            down_rating=down_rating,
            is_counter_trend_leader=(down_rating is not None and down_rating >= p.leader_pct),
            is_counter_trend_laggard=(down_rating is not None and down_rating <= p.laggard_pct),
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


# ─────────────────────────────────────────────────────────────────────────────
# market risk (per-symbol, report-facing)
# ─────────────────────────────────────────────────────────────────────────────

MARKET_RISK_WINDOW_DAYS = 60   # ~3개월 거래일 — 리포트 관례의 단기 베타 창
MARKET_RISK_MIN_OBS = 30       # 이보다 적은 표본으로는 베타를 내지 않는다


@dataclass(frozen=True)
class MarketRiskSignal:
    """한 종목의 시장 리스크 요약 — 최근 ``window_days`` 수익률로 잰 베타·변동성.

    ``beta`` 는 residual momentum 의 **causal rolling** β 와 달리 마지막 창을 **포함**해 추정한다
    (지금의 시장민감도를 보고하는 것이 목적이라, 마지막 관측을 빼면 오늘 화면이 어제를 말한다).
    파생 신호 계산에 쓰이지 않는 **표시·리스크 판독 전용** 값이므로 look-ahead 는 발생하지 않는다.
    ``residual_vol_annual`` 은 시장 성분을 뺀 잔차의 연율 변동성 = 종목 고유 위험이다.
    """

    beta: float
    alpha: float
    sample: int
    window_days: int
    realized_vol_annual: float | None
    residual_vol_annual: float | None


def compute_market_risk(
    stock_closes: Sequence[float],
    market_closes: Sequence[float],
    *,
    window: int = MARKET_RISK_WINDOW_DAYS,
    min_obs: int = MARKET_RISK_MIN_OBS,
) -> MarketRiskSignal | None:
    """정렬된 종목·지수 종가에서 베타와 (실현·잔차) 변동성을 낸다. 표본 부족 → None.

    두 시계열은 **같은 거래일에 정렬**돼 있어야 한다(호출부가 날짜 교집합으로 맞춘다) — 길이만
    맞추면 휴장일 어긋남이 베타를 오염시킨다. 변동성은 정본 :func:`_annualized_std`(√252),
    회귀는 정본 :func:`_ols_alpha_beta` 를 쓴다(계산식 이원화 0).
    """
    if window < min_obs or min_obs < 2:
        raise ValueError("require window >= min_obs >= 2")
    n = min(len(stock_closes), len(market_closes))
    if n < min_obs + 1:
        return None
    r_s = _pct_changes(list(stock_closes[-n:]))[-window:]
    r_m = _pct_changes(list(market_closes[-n:]))[-window:]
    fit = _ols_alpha_beta(r_s, r_m, min_obs)
    if fit is None:
        return None
    alpha, beta, sample = fit
    residuals = [
        a - (alpha + beta * b)
        for a, b in zip(r_s, r_m, strict=True)
        if _finite(a) and _finite(b)
    ]
    return MarketRiskSignal(
        beta=beta,
        alpha=alpha,
        sample=sample,
        window_days=len(r_s),
        realized_vol_annual=_annualized_std(r_s, min_obs),
        residual_vol_annual=_annualized_std(residuals, min_obs),
    )


__all__ = [
    "FACTOR_DOWN_DAYS_MIN_ENV",
    "MARKET_RISK_MIN_OBS",
    "MARKET_RISK_WINDOW_DAYS",
    "TAG_COUNTER_TREND_LAGGARD",
    "TAG_COUNTER_TREND_LEADER",
    "TAG_DYNAMIC_MOMENTUM_LAGGARD",
    "TAG_DYNAMIC_MOMENTUM_LEADER",
    "TAG_RESIDUAL_MOMENTUM_LAGGARD",
    "TAG_RESIDUAL_MOMENTUM_LEADER",
    "DynamicMomentumParams",
    "DynamicMomentumSignal",
    "MarketRiskSignal",
    "ResidualMomentumParams",
    "ResidualMomentumSignal",
    "ResidualMomentumValue",
    "compute_dynamic_momentum_map",
    "compute_dynamic_momentum_value",
    "compute_market_risk",
    "compute_residual_momentum_map",
    "compute_residual_momentum_value",
    "date_align",
]
