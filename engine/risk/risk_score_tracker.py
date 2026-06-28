"""RiskScoreTracker -- dynamic ENTER_NOW/ENTER_SMALL threshold over recent risk_scores.

Thin metric-specific wrapper over the generic DynamicThresholdTracker (direction=BELOW:
a lower risk_score is better, so risk_score <= threshold => ENTER_NOW).

Usage by EntryDecider:
    tracker = RiskScoreTracker(Path("shared/logs/risk_score_log.jsonl"))
    result = engine.evaluate(ctx, portfolio, rr_ratio)
    if result.allowed:
        tracker.record(ctx.symbol, result.risk_score, trading_date)
        threshold = tracker.get_dynamic_threshold()
        action = ENTER_NOW if result.risk_score <= threshold else ENTER_SMALL

Why percentile instead of fixed threshold: when market volatility rises ALL risk_scores rise,
so a fixed cutoff of 30 is too permissive in calm markets and too strict in choppy ones.  The
p50 of the recent window moves with the regime, granting ENTER_NOW only to setups cleaner than
the current norm.  See memory feedback-adaptive-thresholds.
"""
from __future__ import annotations

from pathlib import Path

from engine.measurement.dynamic_threshold import DynamicThresholdTracker, ThresholdDirection

_METRIC = "risk_score"
_DEFAULT_PERCENTILE = 50.0   # median of recent window
_DEFAULT_WINDOW = 200        # last 200 allowed evaluations (~1-2 trading weeks)
_DEFAULT_MIN_SAMPLES = 20    # cold-start guard
_DEFAULT_FALLBACK = 30.0     # fixed threshold when window is too small


class RiskScoreTracker:
    """Append-only log of allowed-entry risk_scores with percentile query."""

    def __init__(self, log_path: Path) -> None:
        self._tracker = DynamicThresholdTracker(
            _METRIC, log_path, direction=ThresholdDirection.BELOW
        )

    def record(self, symbol: str, risk_score: float, trading_date: str) -> None:
        """Append one risk_score to the log. Call only for allowed (not blocked) results."""
        self._tracker.record(
            risk_score, partition_date=trading_date, symbol=symbol, trading_date=trading_date
        )

    def get_dynamic_threshold(
        self,
        *,
        percentile: float = _DEFAULT_PERCENTILE,
        window: int = _DEFAULT_WINDOW,
        min_samples: int = _DEFAULT_MIN_SAMPLES,
        fallback: float = _DEFAULT_FALLBACK,
    ) -> float:
        """Return the percentile-th risk_score from the last `window` records (fallback on cold start)."""
        return self._tracker.get_threshold(
            percentile=percentile,
            window=window,
            min_samples=min_samples,
            fallback=fallback,
        )

    def sample_count(self) -> int:
        """Return total number of records in the log (0 if missing or unreadable)."""
        return self._tracker.sample_count()
