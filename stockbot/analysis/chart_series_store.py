"""Immutable ChartSeries revisions plus latest pointers — the analysis lake.

Bar sets live in ``<data>/lake/analysis/chart_series`` (``chart_series.v1``, one row per
``bar_set_id`` holding the document verbatim, appended once — analyses, candidates and evaluations
pin the id) and the latest chart of each (market, symbol, interval) is a pointer row in
``chart_latest`` (Rust ``stock_analysis::charts`` through :mod:`stockbot.shared.analysis_lake`).
There is no JSON file store any more (``data/observe/chart_series/{by_id/,}*.json`` was moved into
the lake by ``stock-analysis convert-charts``).
"""
from __future__ import annotations

import json
import logging
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from stockbot.shared import analysis_lake
from stockbot.shared.contracts.chart_series import (
    ChartSeries,
    ChartSeriesContractError,
    parse_chart_series,
)
from stockbot.shared.paths import analysis_lake_dir
from stockbot.shared.utils.atomic_json import json_document_text

log = logging.getLogger(__name__)

# DK-2 downgrade 가드: 같은 (market,symbol,interval) latest 를 교체할 때 새 시리즈의 봉 수가
# 기존의 1/2 미만이면 부분 실패/얕은 소스로 판정하고 latest 포인터를 보존한다(revision 은
# 항상 영속). 실사고(2026-08-16 진단): 스캔의 283봉 KRX 시리즈가 분석의 750봉 latest 를
# 무조건 덮어 분석 10종목 중 8종목이 회귀했다 — provider 부분 실패가 정상 candidate 를
# 덮지 않는다는 RD-1.4 원칙의 저장층 판.
_LATEST_DOWNGRADE_RATIO = 2
#: Writer label of sets saved through this store.
WRITER = "chart_series_store"


@dataclass(frozen=True)
class ChartSeriesCatalog:
    series: tuple[ChartSeries, ...]
    errors: tuple[tuple[str, str], ...]


def _parse(text: str, bar_set_id: str | None = None) -> ChartSeries:
    try:
        raw = json.loads(text)
    except ValueError as exc:
        raise ChartSeriesContractError("unreadable JSON") from exc
    series = parse_chart_series(raw)
    if bar_set_id is not None and series.bar_set_id != bar_set_id:
        raise ChartSeriesContractError(
            f"revision identity mismatch: requested={bar_set_id} stored={series.bar_set_id}"
        )
    return series


class ChartSeriesStore:
    def __init__(self, observe_dir: str | Path) -> None:
        self._observe_dir = Path(observe_dir)
        self._lake = analysis_lake_dir(self._observe_dir)

    @property
    def observe_dir(self) -> Path:
        """Resolved observe root for sibling display-only artifacts."""
        return self._observe_dir

    @property
    def lake_dir(self) -> Path:
        return self._lake

    def archive_many(self, series: tuple[ChartSeries, ...]) -> None:
        """Archive historical derivation inputs without touching any display/latest pointer."""
        if not series:
            return
        if any(not isinstance(item, ChartSeries) for item in series):
            raise TypeError("archived sets must be ChartSeries")
        report = analysis_lake.store_chart_sets(
            self._lake, [json_document_text(item.to_dict()) for item in series], writer=WRITER
        )
        if report["refused"]:
            raise ChartSeriesContractError(f"chart lake refused the set: {report['refused'][0][1]}")

    def save(self, series: ChartSeries, *, input_series: tuple[ChartSeries, ...] = ()) -> str:
        """Store the immutable revision, then move the latest pointer — unless downgrade.

        latest 교체 가드(``_LATEST_DOWNGRADE_RATIO``): 새 시리즈 봉 수가 기존 latest 의
        1/2 미만이면 latest 를 보존하고 revision 만 영속한다(경고 로그 — 침묵 폴백 금지).
        기존 latest 가 없으면 새 시리즈로 교체한다. 반환 = ``bar_set_id``.
        """
        if not isinstance(series, ChartSeries):
            raise TypeError("series must be ChartSeries")
        if any(not isinstance(item, ChartSeries) or (item.market, item.symbol, item.interval)
               != (series.market, series.symbol, series.interval) for item in input_series):
            raise ChartSeriesContractError("archived inputs must belong to the same chart slot")
        # Revision first: a latest pointer must never name content that was not durably archived.
        report = analysis_lake.store_chart_sets(
            self._lake, [json_document_text(item.to_dict()) for item in (*input_series, series)], writer=WRITER
        )
        if report["refused"]:
            raise ChartSeriesContractError(f"chart lake refused the set: {report['refused'][0][1]}")
        existing = self._pointer(series.market, series.symbol, series.interval)
        if (
            existing is not None
            and existing["bar_set_id"] != series.bar_set_id
            and len(series.bars) * _LATEST_DOWNGRADE_RATIO < int(existing["bar_count"])
        ):
            log.warning(
                "chart_series_latest_downgrade_blocked",
                extra={
                    "market": series.market,
                    "symbol": series.symbol,
                    "interval": series.interval,
                    "new_bars": len(series.bars),
                    "existing_bars": int(existing["bar_count"]),
                    "new_source": series.source,
                    "existing_source": existing.get("source"),
                },
            )
            return series.bar_set_id
        if existing is None or existing["bar_set_id"] != series.bar_set_id:
            analysis_lake.point_chart(self._lake, series.bar_set_id)
        return series.bar_set_id

    def _pointer(self, market: str, symbol: str, interval: str) -> dict[str, Any] | None:
        for row in analysis_lake.chart_pointers(self._lake):
            if (row["market"], row["symbol"], row["interval"]) == (market, symbol, interval):
                return row
        return None

    def load(self, market: str, symbol: str, interval: str) -> ChartSeries | None:
        """The latest chart of (market, symbol, interval), or None when none is stored. A lake
        that cannot be read (or a pointer whose set is gone) raises
        :class:`ChartSeriesContractError`."""
        try:
            pointer = self._pointer(str(market).upper(), str(symbol).strip(), str(interval).strip())
            if pointer is None:
                return None
            text = analysis_lake.chart_sets(self._lake, [pointer["bar_set_id"]]).get(
                pointer["bar_set_id"]
            )
        except analysis_lake.AnalysisLakeUnavailable:
            raise
        except (RuntimeError, ValueError) as exc:
            raise ChartSeriesContractError(f"chart lake unreadable: {exc}") from exc
        if text is None:
            raise ChartSeriesContractError(f"latest pointer names a missing set {pointer['bar_set_id']}")
        return _parse(text, pointer["bar_set_id"])

    def load_by_id(self, bar_set_id: str) -> ChartSeries | None:
        try:
            text = analysis_lake.chart_sets(self._lake, [bar_set_id]).get(bar_set_id)
        except analysis_lake.AnalysisLakeUnavailable:
            raise
        except (RuntimeError, ValueError) as exc:
            raise ChartSeriesContractError(f"chart lake unreadable: {exc}") from exc
        if text is None:
            return None
        return _parse(text, bar_set_id)

    def load_ids(self, bar_set_ids: tuple[str, ...]) -> ChartSeriesCatalog:
        """The asked revisions (each lake bucket read once); absent or broken ones are errors."""
        series: list[ChartSeries] = []
        errors: list[tuple[str, str]] = []
        ids = tuple(dict.fromkeys(bar_set_ids))
        try:
            found = analysis_lake.chart_sets(self._lake, ids)
        except analysis_lake.AnalysisLakeUnavailable:
            raise
        except (RuntimeError, ValueError) as exc:
            return ChartSeriesCatalog((), tuple((bar_set_id, str(exc)[:300]) for bar_set_id in ids))
        for bar_set_id in ids:
            text = found.get(bar_set_id)
            if text is None:
                errors.append((bar_set_id, "missing revision"))
                continue
            try:
                series.append(_parse(text, bar_set_id))
            except (ChartSeriesContractError, ValueError) as exc:
                errors.append((bar_set_id, str(exc)[:300]))
        return ChartSeriesCatalog(tuple(series), tuple(errors))

    def latest_index(self) -> list[dict[str, Any]]:
        """Identity of every latest chart without its bars: ``bar_set_id``, ``symbol``,
        ``market``, ``interval``, ``as_of``, ``bar_count`` (from the pointers alone)."""
        return [
            {
                "bar_set_id": row["bar_set_id"],
                "symbol": row["symbol"],
                "market": row["market"],
                "interval": row["interval"],
                "as_of": row["as_of"],
                "bar_count": int(row["bar_count"]),
            }
            for row in sorted(
                analysis_lake.chart_pointers(self._lake),
                key=lambda r: (r["market"], r["symbol"], r["interval"]),
            )
        ]

    def load_all(self) -> ChartSeriesCatalog:
        """Every latest chart (sorted by market, symbol, interval)."""
        pointers = sorted(
            analysis_lake.chart_pointers(self._lake),
            key=lambda r: (r["market"], r["symbol"], r["interval"]),
        )
        catalog = self.load_ids(tuple(row["bar_set_id"] for row in pointers))
        by_id = {item.bar_set_id: item for item in catalog.series}
        series = tuple(by_id[row["bar_set_id"]] for row in pointers if row["bar_set_id"] in by_id)
        errors = tuple(
            (f"{row['market']}_{row['symbol']}_{row['interval']}", detail)
            for row in pointers
            for bar_set_id, detail in catalog.errors
            if bar_set_id == row["bar_set_id"]
        )
        return ChartSeriesCatalog(series, errors)


__all__ = ["ChartSeriesCatalog", "ChartSeriesStore"]
