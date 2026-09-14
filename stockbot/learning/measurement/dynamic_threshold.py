"""DynamicThresholdTracker -- generic rolling-percentile threshold.

One algorithm, per-metric parameters.  The core insight (memory feedback-adaptive-thresholds):
a fixed absolute threshold is regime-blind.  When the whole market's volume / volatility /
risk level shifts, a constant cutoff over- or under-filters.  The percentile of a recent
window moves *with* the regime, so a setup is judged against the current norm, not a frozen one.

This generalizes RiskScoreTracker.  Each metric (RVOL, risk_score, ATR multiple, ...) owns its
own log file and its own parameters (percentile / window / floor / direction); the algorithm is
shared.  Parameters are NOT unified across metrics -- see Q2 decision.

Directionality:
    ABOVE  -- the threshold is a lower bar to clear (e.g. RVOL must be >= threshold).
    BELOW  -- the threshold is an upper bar (e.g. risk_score must be <= threshold).

Floor / ceiling are absolute clamps applied after the percentile lookup.  Example: RVOL uses
floor=1.2 so that in a dead-calm regime where p65(RVOL) collapses to ~1.05 we still demand a
minimum of real relative volume -- the dynamic value can only ever make the bar *harder*.

Cold start: with fewer than min_samples valid records the percentile estimate is unreliable,
so get_threshold() returns the fixed fallback (still clamped to floor/ceiling).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from enum import StrEnum
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import append_jsonl, read_jsonl
from stockbot.shared.utils.log_partition import dated_log_filename, dated_log_partition_paths
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)


class ThresholdDirection(StrEnum):
    """Which side of the threshold a value must fall on to 'pass'."""

    ABOVE = "above"  # value >= threshold passes (RVOL, volume)
    BELOW = "below"  # value <= threshold passes (risk_score, ATR multiple)


class DynamicThresholdTracker:
    """Append-only log of one metric's observed values with percentile query."""

    def __init__(
        self,
        metric_name: str,
        log_path: Path,
        *,
        direction: ThresholdDirection = ThresholdDirection.ABOVE,
    ) -> None:
        self._metric = metric_name
        # D4 날짜파티션: log_path(`<dir>/<stem>.jsonl`)에서 dir/stem 도출 → record 는 날짜파티션에 쓰고
        # read(get_threshold/sample_count)는 legacy+날짜 전 파티션 span(rolling window 이력 보존). stem=확장자 제거.
        self._dir = log_path.parent
        self._stem = log_path.stem  # "risk_score_log.jsonl" → "risk_score_log"
        self._direction = direction

    @property
    def metric_name(self) -> str:
        return self._metric

    @property
    def direction(self) -> ThresholdDirection:
        return self._direction

    def record(self, value: float, *, partition_date: str | None = None, **context: Any) -> None:
        """Append one observed value to the (날짜파티션) log.

        `context` is free-form provenance (symbol, trading_date, ...) carried for traceability;
        it never affects the threshold computation. `partition_date` (KST trading_date·D4):
        None=legacy 단일 파일(byte-identical), YYYY-MM-DD=``<stem>-<date>.jsonl`` 파티션(닫힌 날짜
        immutable → retention 압축/cutoff). read 는 span 이라 파티션해도 threshold 값 불변.
        """
        record: dict[str, Any] = {
            "ts": datetime.now(UTC).isoformat(),
            "metric": self._metric,
            "value": float(value),
        }
        record.update(context)
        append_jsonl(self._dir / dated_log_filename(self._stem, partition_date), record)

    def _read_span(self) -> list[dict[str, Any]]:
        """legacy + 날짜파티션 전 파일을 chronological(legacy→날짜 오름차순) concat. read_jsonl 이 손상 시
        raise(호출부가 catch→fallback). 파티션 순서 = append 순서와 동일 → ``[-window:]`` 선택 불변."""
        records: list[dict[str, Any]] = []
        for path in dated_log_partition_paths(self._dir, self._stem):
            records.extend(read_jsonl(path))
        return records

    def get_threshold(
        self,
        *,
        percentile: float,
        window: int,
        min_samples: int,
        fallback: float,
        floor: float | None = None,
        ceiling: float | None = None,
    ) -> float:
        """Return the percentile-th value over the last `window` records, clamped to [floor, ceiling].

        Returns `fallback` (still clamped) when:
        - the log file does not exist
        - the log is unreadable (corrupt JSONL)
        - fewer than `min_samples` valid numeric records are available
        """
        raw = self._percentile_or_fallback(
            percentile=percentile,
            window=window,
            min_samples=min_samples,
            fallback=fallback,
        )
        return self._clamp(raw, floor, ceiling)

    def meets(self, value: float, threshold: float) -> bool:
        """True if `value` passes the bar defined by this metric's direction."""
        if self._direction is ThresholdDirection.ABOVE:
            return value >= threshold
        return value <= threshold

    def sample_count(self) -> int:
        """Total number of records across all partitions (0 if missing or unreadable)."""
        try:
            return len(self._read_span())
        except (json.JSONDecodeError, OSError):
            return 0

    # ------------------------------------------------------------------ #
    # internals
    # ------------------------------------------------------------------ #

    def _percentile_or_fallback(
        self,
        *,
        percentile: float,
        window: int,
        min_samples: int,
        fallback: float,
    ) -> float:
        try:
            records = self._read_span()
        except json.JSONDecodeError as exc:
            log.error(
                "dynamic_threshold_read_error",
                extra={
                    "metric": self._metric,
                    "path": str(self._dir / f"{self._stem}.jsonl"),
                    "error": str(exc),
                    "action": "returning_fallback",
                },
            )
            return fallback

        recent = records[-window:] if len(records) > window else records
        values = [
            r["value"]
            for r in recent
            if isinstance(r.get("value"), (int, float))
            and not isinstance(r.get("value"), bool)
        ]

        if len(values) < min_samples:
            log.info(
                "dynamic_threshold_cold_start",
                extra={
                    "metric": self._metric,
                    "samples": len(values),
                    "min_samples": min_samples,
                    "fallback": fallback,
                },
            )
            return fallback

        sorted_values = sorted(values)
        idx = int(percentile / 100.0 * len(sorted_values))
        idx = max(0, min(idx, len(sorted_values) - 1))
        threshold = float(sorted_values[idx])
        log.info(
            "dynamic_threshold_computed",
            extra={
                "metric": self._metric,
                "percentile": percentile,
                "window_used": len(values),
                "threshold": threshold,
            },
        )
        return threshold

    @staticmethod
    def _clamp(value: float, floor: float | None, ceiling: float | None) -> float:
        if floor is not None and value < floor:
            return floor
        if ceiling is not None and value > ceiling:
            return ceiling
        return value
