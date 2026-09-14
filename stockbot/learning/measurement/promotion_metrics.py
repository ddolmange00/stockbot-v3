"""Pure SH-7.4 promotion-report measurements.

This module computes measures only. It does not own Tier thresholds, verdicts,
report generation, trade loading, or chronological ordering.

Inputs are finite per-trade values from one already-ordered promotion cohort.
Malformed numeric input raises; statistically undefined/insufficient results
are represented by None.
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.markets.kr.cost_model import DEFAULT_ROUND_TRIP_PCT

_EULER_MASCHERONI = 0.5772156649
_EXPECTED_MDD_COEFFICIENT = 1.2533
_MIN_HHI_OBSERVATIONS = 3


def _finite_values(values: Sequence[float], *, name: str) -> list[float]:
    out: list[float] = []
    for value in values:
        if (
            isinstance(value, bool)
            or not isinstance(value, (int, float))
            or not math.isfinite(value)
        ):
            raise ValueError(f"{name} must contain finite numbers, got {value!r}")
        out.append(float(value))
    return out


@dataclass(frozen=True)
class LosingStreakExpectation:
    expected_streak: float
    x95: float

    def to_dict(self) -> dict[str, float]:
        return {
            "expected_streak": self.expected_streak,
            "x95": self.x95,
        }


def max_losing_streak(net_rs: Sequence[float]) -> int | None:
    """Longest consecutive run with net R < 0. Zero breaks a losing run."""
    values = _finite_values(net_rs, name="net_rs")
    if not values:
        return None

    longest = 0
    current = 0
    for value in values:
        if value < 0.0:
            current += 1
            longest = max(longest, current)
        else:
            current = 0
    return longest


def losing_streak_expectation(
    win_rate: float,
    n: int,
) -> LosingStreakExpectation | None:
    """Gordon-Schilling-Waterman expected run and 95% upper bound."""
    if (
        isinstance(win_rate, bool)
        or not isinstance(win_rate, (int, float))
        or not math.isfinite(win_rate)
    ):
        raise ValueError(f"win_rate must be a finite number, got {win_rate!r}")
    if isinstance(n, bool) or not isinstance(n, int):
        raise ValueError(f"n must be an int, got {n!r}")
    if n < 1 or not 0.0 < win_rate < 1.0:
        return None

    q = float(win_rate)
    p = 1.0 - q
    denominator = math.log(1.0 / p)
    expected = (
        math.log(n * q) / denominator
        + _EULER_MASCHERONI / denominator
        - 0.5
    )
    x95 = math.log(n * q / math.log(1.0 / 0.95)) / denominator
    # quant-review S2: 작은 n·q(=기대 손실-run 시작 수)에서는 GSW 극단값 asymptotic 이 붕괴해
    # 음수 "최장 연속손실"을 낸다 — count 는 음수일 수 없으므로 honest-None(승격 범위 n=155-619 는
    # 무영향). 정직-None 계약(:6-8) 준수·downstream 이 음수를 PASS 로 오해할 여지 제거.
    if expected < 0.0 or x95 < 0.0:
        return None
    return LosingStreakExpectation(expected_streak=expected, x95=x95)


@dataclass(frozen=True)
class PnlConcentration:
    positive_count: int
    negative_count: int
    positive_hhi: float | None
    negative_hhi: float | None
    effective_positive_n: float | None
    effective_negative_n: float | None

    def to_dict(self) -> dict[str, int | float | None]:
        return {
            "positive_count": self.positive_count,
            "negative_count": self.negative_count,
            "positive_hhi": self.positive_hhi,
            "negative_hhi": self.negative_hhi,
            "effective_positive_n": self.effective_positive_n,
            "effective_negative_n": self.effective_negative_n,
        }


def _side_concentration(
    magnitudes: Sequence[float],
) -> tuple[float | None, float | None]:
    if len(magnitudes) < _MIN_HHI_OBSERVATIONS:
        return None, None

    total = math.fsum(magnitudes)
    weights = [value / total for value in magnitudes]
    sum_squared = math.fsum(weight * weight for weight in weights)
    n = len(weights)
    hhi = (sum_squared - 1.0 / n) / (1.0 - 1.0 / n)
    # Exact formula is in [0, 1]; clamp only floating-point boundary noise.
    hhi = min(1.0, max(0.0, hhi))
    return hhi, 1.0 / sum_squared


def pnl_concentration(net_rs: Sequence[float]) -> PnlConcentration:
    """AFML Snippet 14.3 concentration for positive and negative net results."""
    values = _finite_values(net_rs, name="net_rs")
    positives = [value for value in values if value > 0.0]
    negatives = [abs(value) for value in values if value < 0.0]
    positive_hhi, effective_positive_n = _side_concentration(positives)
    negative_hhi, effective_negative_n = _side_concentration(negatives)
    return PnlConcentration(
        positive_count=len(positives),
        negative_count=len(negatives),
        positive_hhi=positive_hhi,
        negative_hhi=negative_hhi,
        effective_positive_n=effective_positive_n,
        effective_negative_n=effective_negative_n,
    )


def max_positive_trade_dominance(net_rs: Sequence[float]) -> float | None:
    """Largest positive trade divided by total positive net result."""
    values = _finite_values(net_rs, name="net_rs")
    positives = [value for value in values if value > 0.0]
    if not positives:
        return None
    return max(positives) / math.fsum(positives)


def cost_cushion(
    gross_return_pcts: Sequence[float] | None,
    *,
    round_trip_cost_pct: float = DEFAULT_ROUND_TRIP_PCT,
) -> float | None:
    """Mean absolute per-trade gross return % divided by round-trip cost %.

    ``gross_return_pcts`` and ``round_trip_cost_pct`` are both percentage
    points: e.g. 0.33 means 0.33%, not 0.0033.
    """
    if (
        isinstance(round_trip_cost_pct, bool)
        or not isinstance(round_trip_cost_pct, (int, float))
        or not math.isfinite(round_trip_cost_pct)
        or round_trip_cost_pct <= 0.0
    ):
        raise ValueError(
            "round_trip_cost_pct must be a finite number > 0, "
            f"got {round_trip_cost_pct!r}"
        )
    if gross_return_pcts is None:
        return None

    values = _finite_values(gross_return_pcts, name="gross_return_pcts")
    if not values:
        return None
    mean_absolute_gross_pct = math.fsum(abs(value) for value in values) / len(values)
    return mean_absolute_gross_pct / float(round_trip_cost_pct)


@dataclass(frozen=True)
class NetRDrawdown:
    observed_max_drawdown_r: float | None
    expected_max_drawdown_r: float | None
    observed_to_expected: float | None
    sample_stdev_r: float | None

    def to_dict(self) -> dict[str, float | None]:
        return {
            "observed_max_drawdown_r": self.observed_max_drawdown_r,
            "expected_max_drawdown_r": self.expected_max_drawdown_r,
            "observed_to_expected": self.observed_to_expected,
            "sample_stdev_r": self.sample_stdev_r,
        }


def _observed_max_drawdown_r(net_rs: Sequence[float]) -> float | None:
    """Deepest additive peak-to-trough drawdown (R units) on the cumulative net-R curve.

    Direct additive scan — exact and unbounded. The curve starts at the origin (0R) so a
    strategy that only loses draws down from 0. (An earlier version routed this additive
    quantity through the *ratio* ``max_drawdown`` primitive via exp/log; that saturated to
    None for drawdowns ≳37R and lost precision from ~20R — the deepest drawdowns, exactly
    what an MDD gate must catch. The additive scan has neither blind spot — quant-review S1.)
    """
    if not net_rs:
        return None
    cumulative = 0.0
    peak = 0.0  # 곡선은 원점(0R)에서 시작 — 전량 손실이면 0에서 낙폭
    max_dd = 0.0
    for value in net_rs:
        cumulative += value
        peak = max(peak, cumulative)
        max_dd = max(max_dd, peak - cumulative)
    return max_dd


def net_r_drawdown_metrics(net_rs: Sequence[float]) -> NetRDrawdown:
    """Observed additive net-R MDD and conservative E[MDD] ratio."""
    values = _finite_values(net_rs, name="net_rs")
    observed = _observed_max_drawdown_r(values)

    if len(values) < 2:
        sample_stdev = None
        expected = None
    else:
        sample_stdev = statistics.stdev(values)
        expected = _EXPECTED_MDD_COEFFICIENT * sample_stdev * math.sqrt(len(values))

    ratio = (
        observed / expected
        if observed is not None and expected is not None and expected > 0.0
        else None
    )
    return NetRDrawdown(
        observed_max_drawdown_r=observed,
        expected_max_drawdown_r=expected,
        observed_to_expected=ratio,
        sample_stdev_r=sample_stdev,
    )


def promotion_metrics(
    net_rs: list[float],
    *,
    gross_return_pcts: list[float] | None = None,
) -> dict[str, object]:
    """Aggregate SH-7.4 measures without applying promotion thresholds."""
    values = _finite_values(net_rs, name="net_rs")
    if gross_return_pcts is not None and len(gross_return_pcts) != len(values):
        raise ValueError(
            "gross_return_pcts must align one-to-one with net_rs: "
            f"{len(gross_return_pcts)} != {len(values)}"
        )

    n = len(values)
    wins = sum(1 for value in values if value > 0.0)
    losses = sum(1 for value in values if value < 0.0)
    decisive = wins + losses
    # 보고 승률 = breakeven(0R) 제외 wins/(wins+losses) — reader/summary(F5) 관습 일치.
    win_rate = wins / decisive if decisive else None
    # quant-review S3: GSW 손실확률 p 는 P(v<0)=losses/n 이어야 max_losing_streak(0=非손실·run
    # 끊음)와 정합. losing_streak_expectation 의 q 인자에 non-loss rate=(n-losses)/n 을 넘긴다
    # (breakeven 을 손실로 세던 불일치 제거 — 연속 R 에선 무영향, scratch-heavy 코호트서 정직).
    non_loss_rate = (n - losses) / n if n else None
    streak = (
        losing_streak_expectation(non_loss_rate, n)
        if non_loss_rate is not None
        else None
    )
    concentration = pnl_concentration(values)
    drawdown = net_r_drawdown_metrics(values)

    return {
        "n": n,
        "win_rate": win_rate,
        "losing_streak": {
            "observed_max_losing_streak": max_losing_streak(values),
            "expected_streak": streak.expected_streak if streak is not None else None,
            "x95": streak.x95 if streak is not None else None,
        },
        "pnl_concentration": concentration.to_dict(),
        "max_positive_trade_dominance": max_positive_trade_dominance(values),
        "cost_cushion": cost_cushion(gross_return_pcts),
        "net_r_drawdown": drawdown.to_dict(),
    }


__all__ = [
    "LosingStreakExpectation",
    "NetRDrawdown",
    "PnlConcentration",
    "cost_cushion",
    "losing_streak_expectation",
    "max_losing_streak",
    "max_positive_trade_dominance",
    "net_r_drawdown_metrics",
    "pnl_concentration",
    "promotion_metrics",
]
