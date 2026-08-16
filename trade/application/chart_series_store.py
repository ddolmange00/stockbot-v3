"""Atomic latest pointers plus immutable ChartSeries revisions."""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from trade.shared.contracts.chart_series import (
    ChartSeries,
    ChartSeriesContractError,
    parse_chart_series,
)
from trade.shared.paths import (
    chart_series_dir,
    chart_series_path,
    chart_series_revision_path,
)
from trade.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json


@dataclass(frozen=True)
class ChartSeriesCatalog:
    series: tuple[ChartSeries, ...]
    errors: tuple[tuple[str, str], ...]


class ChartSeriesStore:
    def __init__(self, observe_dir: str | Path) -> None:
        self._observe_dir = Path(observe_dir)

    @property
    def observe_dir(self) -> Path:
        """Resolved observe root for sibling display-only artifacts."""
        return self._observe_dir

    def save(self, series: ChartSeries) -> Path:
        if not isinstance(series, ChartSeries):
            raise TypeError("series must be ChartSeries")
        revision_path = chart_series_revision_path(self._observe_dir, series.bar_set_id)
        path = chart_series_path(
            self._observe_dir, series.market, series.symbol, series.interval
        )
        # Revision first: a latest pointer must never name content that was not durably archived.
        write_json(revision_path, series.to_dict())
        write_json(path, series.to_dict())
        return path

    def load(self, market: str, symbol: str, interval: str) -> ChartSeries | None:
        raw = read_json_state(chart_series_path(self._observe_dir, market, symbol, interval))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise ChartSeriesContractError("unreadable JSON")
        return parse_chart_series(raw)

    def load_by_id(self, bar_set_id: str) -> ChartSeries | None:
        raw = read_json_state(chart_series_revision_path(self._observe_dir, bar_set_id))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise ChartSeriesContractError("unreadable JSON")
        series = parse_chart_series(raw)
        if series.bar_set_id != bar_set_id:
            raise ChartSeriesContractError(
                f"revision identity mismatch: requested={bar_set_id} stored={series.bar_set_id}"
            )
        return series

    def load_ids(self, bar_set_ids: tuple[str, ...]) -> ChartSeriesCatalog:
        series: list[ChartSeries] = []
        errors: list[tuple[str, str]] = []
        for bar_set_id in dict.fromkeys(bar_set_ids):
            try:
                item = self.load_by_id(bar_set_id)
            except (ChartSeriesContractError, ValueError) as exc:
                errors.append((bar_set_id, str(exc)[:300]))
                continue
            if item is None:
                errors.append((bar_set_id, "missing revision"))
            else:
                series.append(item)
        return ChartSeriesCatalog(tuple(series), tuple(errors))

    def load_all(self) -> ChartSeriesCatalog:
        series: list[ChartSeries] = []
        errors: list[tuple[str, str]] = []
        root = chart_series_dir(self._observe_dir)
        if not root.exists():
            return ChartSeriesCatalog((), ())
        for path in sorted(root.glob("*.json")):
            raw = read_json_state(path)
            if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
                errors.append((path.name, "unreadable JSON"))
                continue
            try:
                series.append(parse_chart_series(raw))
            except ChartSeriesContractError as exc:
                errors.append((path.name, str(exc)[:300]))
        return ChartSeriesCatalog(tuple(series), tuple(errors))


__all__ = ["ChartSeriesCatalog", "ChartSeriesStore"]
