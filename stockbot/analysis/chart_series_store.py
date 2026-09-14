"""Atomic latest pointers plus immutable ChartSeries revisions."""
from __future__ import annotations

import logging
from dataclasses import dataclass
from pathlib import Path

from stockbot.shared.contracts.chart_series import (
    ChartSeries,
    ChartSeriesContractError,
    parse_chart_series,
)
from stockbot.shared.paths import (
    chart_series_dir,
    chart_series_path,
    chart_series_revision_path,
)
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

log = logging.getLogger(__name__)

# DK-2 downgrade 가드: 같은 (market,symbol,interval) latest 를 교체할 때 새 시리즈의 봉 수가
# 기존의 1/2 미만이면 부분 실패/얕은 소스로 판정하고 latest 포인터를 보존한다(revision 은
# 항상 영속). 실사고(2026-08-16 진단): 스캔의 283봉 KRX 시리즈가 분석의 750봉 latest 를
# 무조건 덮어 분석 10종목 중 8종목이 회귀했다 — provider 부분 실패가 정상 candidate 를
# 덮지 않는다는 RD-1.4 원칙의 저장층 판.
_LATEST_DOWNGRADE_RATIO = 2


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
        """Persist the immutable revision, then move the latest pointer — unless downgrade.

        latest 교체 가드(``_LATEST_DOWNGRADE_RATIO``): 새 시리즈 봉 수가 기존 latest 의
        1/2 미만이면 latest 를 보존하고 revision 만 영속한다(경고 로그 — 침묵 폴백 금지).
        기존 latest 가 없거나 손상이면 새 시리즈로 교체한다(fail-open).
        """
        if not isinstance(series, ChartSeries):
            raise TypeError("series must be ChartSeries")
        revision_path = chart_series_revision_path(self._observe_dir, series.bar_set_id)
        path = chart_series_path(
            self._observe_dir, series.market, series.symbol, series.interval
        )
        # Revision first: a latest pointer must never name content that was not durably archived.
        write_json(revision_path, series.to_dict())
        existing = self._readable_latest(path)
        if (
            existing is not None
            and len(series.bars) * _LATEST_DOWNGRADE_RATIO < len(existing.bars)
        ):
            log.warning(
                "chart_series_latest_downgrade_blocked",
                extra={
                    "market": series.market,
                    "symbol": series.symbol,
                    "interval": series.interval,
                    "new_bars": len(series.bars),
                    "existing_bars": len(existing.bars),
                    "new_source": series.source,
                    "existing_source": existing.source,
                },
            )
            return path
        write_json(path, series.to_dict())
        return path

    def _readable_latest(self, path: Path) -> ChartSeries | None:
        """downgrade 가드용 현재 latest — 부재/손상/계약위반은 None(새 쓰기로 교체)."""
        raw = read_json_state(path)
        if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
            return None
        try:
            return parse_chart_series(raw)
        except (ChartSeriesContractError, ValueError):
            return None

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
