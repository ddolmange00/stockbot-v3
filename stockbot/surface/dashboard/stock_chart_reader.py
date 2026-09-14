"""Read-only adapter from durable ChartSeries to Lightweight Charts candles.

The dashboard never fetches market data.  It returns a chart only when the caller supplies the
exact ``bar_set_id`` already pinned by the selected candidate/scenario/position context.

S13-2(2026-09-05): 표면 스냅샷의 ``chart_series`` 섹션은 봉 본문을 싣지 않는 **신원 인덱스**가
되었다.  exact 판독은 그 인덱스로 신원만 대조하고 봉은 항상 ``ChartSeriesStore`` 에서 읽는다.

``interval`` selects which pinned series of that symbol is meant (``1d`` daily, ``1/5/15m``
intraday).  It is a *disambiguator*, not a second identity: the ``bar_set_id`` still has to
match, so asking for ``15m`` with a daily revision is an explicit mismatch error rather than a
silent fallback to the daily bars.

The exact endpoint remains the audit/replay surface.  ``latest_candles`` is a separate display-only
projection over the store's atomic latest pointer so a newer collected revision can be shown without
changing the candidate, analysis, scenario, or order identity that was pinned earlier.
"""

from __future__ import annotations

from collections.abc import Callable
from datetime import datetime
from typing import Any
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.market_data.bar_integrity import (
    daily_series_integrity,
    expected_sessions_between,
    intraday_series_integrity,
)
from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.shared.contracts.bar_integrity import (
    UNKNOWN_INTEGRITY,
    BarIntegrity,
    BarIntegrityError,
    price_basis_of,
)
from stockbot.shared.contracts.chart_series import ChartSeriesContractError

# 생산자가 실제로 저장하는 시계열 단위만 허용한다. 임의 문자열을 받아 CHART_NOT_FOUND 로
# 흘리면 오타가 "데이터 없음"으로 보인다.
SUPPORTED_INTERVALS = ("1d", "1m", "5m", "15m")
DEFAULT_INTERVAL = "1d"


class StockChartReader:
    def __init__(
        self,
        *,
        snapshot_fn: Callable[[], dict[str, Any]],
        chart_store: ChartSeriesStore | None = None,
    ) -> None:
        self._snapshot = snapshot_fn
        self._chart_store = chart_store

    def latest_candles(
        self,
        symbol: str,
        *,
        market: str,
        interval: str | None = None,
        decision_bar_set_id: str | None = None,
    ) -> dict[str, object]:
        """Return the atomic latest series for display, never as decision evidence."""
        code = str(symbol or "").strip().upper()
        board = str(market or "").strip().upper()
        requested_interval = (interval or DEFAULT_INTERVAL).strip()
        base: dict[str, object] = {
            "symbol": code,
            "market": board,
            "bar_set_id": None,
            "decision_bar_set_id": decision_bar_set_id,
            "is_newer_than_decision": None,
            "interval": requested_interval,
            "candles": [],
            "available": False,
            "source": "chart_series_latest",
            "visual_reference_only": True,
            "identity_status": "DISPLAY_LATEST",
            "context": None,
            "overlays": {"scenarios": [], "scenario": None, "position": None},
            "error": None,
        }
        if board not in {"KR", "US"}:
            base["error"] = "MARKET_UNSUPPORTED"
            return base
        if requested_interval not in SUPPORTED_INTERVALS:
            base["error"] = "INTERVAL_UNSUPPORTED"
            return base
        if self._chart_store is None:
            base["error"] = "CHART_STORE_UNAVAILABLE"
            return base
        try:
            series = self._chart_store.load(board, code, requested_interval)
        except (ChartSeriesContractError, OSError, ValueError):
            base["error"] = "CHART_UNREADABLE"
            return base
        if series is None:
            base["error"] = "CHART_NOT_FOUND"
            return base
        if series.market != board or series.symbol != code or series.interval != requested_interval:
            base["error"] = "LATEST_POINTER_IDENTITY_MISMATCH"
            return base
        base["is_newer_than_decision"] = (
            series.bar_set_id != decision_bar_set_id
            if isinstance(decision_bar_set_id, str) and decision_bar_set_id
            else None
        )
        return _project_series(base, series.to_dict(), requested_interval)

    def candles(
        self,
        symbol: str,
        *,
        bar_set_id: str | None = None,
        interval: str | None = None,
        workspace_id: str | None = None,
        candidate_id: str | None = None,
        match_set_id: str | None = None,
        scenario_id: str | None = None,
        scenario_revision: str | None = None,
        position_id: str | None = None,
    ) -> dict[str, object]:
        code = str(symbol or "").strip()
        requested_interval = (interval or DEFAULT_INTERVAL).strip()
        base: dict[str, object] = {
            "symbol": code,
            "bar_set_id": bar_set_id,
            "interval": requested_interval,
            "candles": [],
            "available": False,
            "source": "chart_series",
            "visual_reference_only": False,
            "identity_status": "UNVERIFIED",
            "context": None,
            "overlays": {"scenarios": [], "scenario": None, "position": None},
            "error": None,
        }
        if requested_interval not in SUPPORTED_INTERVALS:
            base["error"] = "INTERVAL_UNSUPPORTED"
            return base
        if not isinstance(bar_set_id, str) or not bar_set_id.strip():
            base["error"] = "BAR_SET_ID_REQUIRED"
            return base
        try:
            snapshot = self._snapshot()
        except Exception:
            base["error"] = "SNAPSHOT_UNREADABLE"
            return base
        context_requested = any(
            (
                workspace_id,
                candidate_id,
                match_set_id,
                scenario_id,
                scenario_revision,
                position_id,
            )
        )
        if context_requested and not workspace_id:
            base["error"] = "WORKSPACE_ID_REQUIRED"
            return base
        scenario_requested = scenario_id is not None or scenario_revision is not None
        if scenario_requested and not (scenario_id and scenario_revision):
            base["error"] = "SCENARIO_IDENTITY_INCOMPLETE"
            return base
        candidate_requested = candidate_id is not None or match_set_id is not None
        if candidate_requested and not (candidate_id and match_set_id):
            base["error"] = "CANDIDATE_MATCH_IDENTITY_INCOMPLETE"
            return base

        scenario_cohort: list[dict[str, Any]] = []
        scenario_overlay = None
        position_overlay = None
        if workspace_id is not None:
            workspaces = _items(snapshot, "instrument_workspaces")
            workspace = next(
                (
                    item
                    for item in workspaces
                    if item.get("workspace_id") == workspace_id and item.get("symbol") == code
                ),
                None,
            )
            if workspace is None:
                base["error"] = "WORKSPACE_IDENTITY_MISMATCH"
                return base
            chart_ref = workspace.get("chart_ref")
            if not isinstance(chart_ref, dict) or chart_ref.get("bar_set_id") != bar_set_id:
                base["error"] = "WORKSPACE_BAR_IDENTITY_MISMATCH"
                return base
            scenario_refs = workspace.get("scenario_refs")
            scenario_refs = scenario_refs if isinstance(scenario_refs, list) else []
            scenario_ref = None
            if candidate_requested:
                candidate_ref = workspace.get("candidate_ref")
                if (
                    not isinstance(candidate_ref, dict)
                    or candidate_ref.get("candidate_id") != candidate_id
                    or candidate_ref.get("match_set_id") != match_set_id
                    or candidate_ref.get("bar_revision") != bar_set_id
                ):
                    base["error"] = "CANDIDATE_MATCH_IDENTITY_MISMATCH"
                    return base
                candidate_row = next(
                    (
                        row
                        for row in _items(snapshot, "candidates")
                        if row.get("candidate_id") == candidate_id
                        and row.get("bar_revision") == bar_set_id
                        and isinstance(row.get("scenario_match_set"), dict)
                        and row["scenario_match_set"].get("match_set_id") == match_set_id
                    ),
                    None,
                )
                if candidate_row is None:
                    base["error"] = "CANDIDATE_MATCH_RECORD_NOT_FOUND"
                    return base
                outcomes = candidate_row["scenario_match_set"].get("outcomes")
                scenario_cohort = (
                    [
                        _research_scenario_overlay(item)
                        for item in outcomes
                        if isinstance(item, dict)
                    ]
                    if isinstance(outcomes, list)
                    else []
                )
            if scenario_requested:
                scenario_ref = next(
                    (
                        item
                        for item in scenario_refs
                        if isinstance(item, dict)
                        and item.get("scenario_id") == scenario_id
                        and item.get("scenario_revision") == scenario_revision
                    ),
                    None,
                )
                if scenario_ref is None and position_id is None:
                    base["error"] = "SCENARIO_IDENTITY_MISMATCH"
                    return base
            position_ref = None
            if position_id is not None:
                position_refs = workspace.get("position_refs")
                position_refs = position_refs if isinstance(position_refs, list) else []
                position_ref = next(
                    (
                        item
                        for item in position_refs
                        if isinstance(item, dict) and item.get("position_id") == position_id
                    ),
                    None,
                )
                if position_ref is None or position_ref.get("link_status") != "PINNED":
                    base["error"] = "POSITION_IDENTITY_MISMATCH"
                    return base
                if (
                    position_ref.get("bar_revision") != bar_set_id
                    or position_ref.get("originating_scenario_id") != scenario_id
                    or position_ref.get("originating_scenario_revision") != scenario_revision
                ):
                    base["error"] = "POSITION_SCENARIO_IDENTITY_MISMATCH"
                    return base
                if scenario_ref is None:
                    base["error"] = "POSITION_SCENARIO_IDENTITY_MISMATCH"
                    return base

            if scenario_ref is not None:
                scenario_row = next(
                    (
                        row
                        for row in _scenario_rows(snapshot)
                        if row.get("scenario_id") == scenario_id
                        and row.get("scenario_revision") == scenario_revision
                        and row.get("bar_revision") == bar_set_id
                        and (
                            not scenario_ref.get("request_id")
                            or row.get("request_id") == scenario_ref.get("request_id")
                        )
                    ),
                    None,
                )
                if scenario_row is None:
                    base["error"] = "SCENARIO_RECORD_NOT_FOUND"
                    return base
                scenario_overlay = _scenario_overlay(scenario_row)
            if position_ref is not None:
                position_row = next(
                    (
                        row
                        for row in _items(snapshot, "positions", key="rows")
                        if _position_id(row) == position_id
                        and row.get("bar_revision") == bar_set_id
                        and row.get("originating_scenario_id") == scenario_id
                        and row.get("originating_scenario_revision") == scenario_revision
                    ),
                    None,
                )
                if position_row is None:
                    base["error"] = "POSITION_RECORD_NOT_FOUND"
                    return base
                position_overlay = _position_overlay(position_row)
            base["identity_status"] = "EXACT"
            base["context"] = {
                key: value
                for key, value in {
                    "workspace_id": workspace_id,
                    "candidate_id": candidate_id,
                    "match_set_id": match_set_id,
                    "scenario_id": scenario_id,
                    "scenario_revision": scenario_revision,
                    "position_id": position_id,
                }.items()
                if value is not None
            }
            base["overlays"] = {
                "scenarios": scenario_cohort,
                "scenario": scenario_overlay,
                "position": position_overlay,
            }
        else:
            base["identity_status"] = "BAR_ONLY"
        section = snapshot.get("chart_series") if isinstance(snapshot, dict) else None
        items = section.get("items") if isinstance(section, dict) else None
        symbol_items = (
            [
                item
                for item in items
                if isinstance(item, dict)
                and item.get("symbol") == code
                and item.get("interval") == requested_interval
            ]
            if isinstance(items, list)
            else []
        )
        # S13-2: 스냅샷의 ``chart_series`` 는 봉 없는 **신원 인덱스**다. 신원이 그 인덱스에 있어도
        # 봉 본문은 항상 정본 store 에서 읽는다. ``bars`` 가 실린 행(구 스냅샷·fixture)은 그대로
        # 쓴다 — 그때는 store 없이도 같은 답이 나온다.
        indexed = next(
            (item for item in symbol_items if item.get("bar_set_id") == bar_set_id), None
        )
        matching = indexed if isinstance((indexed or {}).get("bars"), list) else None
        loaded_from_store = None
        if matching is None and self._chart_store is not None:
            try:
                loaded_from_store = self._chart_store.load_by_id(bar_set_id)
            except (ChartSeriesContractError, OSError, ValueError):
                base["error"] = "CHART_UNREADABLE"
                return base
            if (
                loaded_from_store is not None
                and loaded_from_store.symbol == code
                and loaded_from_store.interval == requested_interval
            ):
                matching = loaded_from_store.to_dict()
        if matching is None:
            if indexed is not None and self._chart_store is None:
                # 신원은 스냅샷에 있는데 본문을 읽을 store 가 없다 — "차트 없음"이 아니라
                # "판독 경로가 없음"이다(사유를 바꿔 말하지 않는다).
                base["error"] = "CHART_STORE_UNAVAILABLE"
                return base
            base["error"] = (
                "BAR_IDENTITY_MISMATCH"
                if symbol_items or loaded_from_store is not None
                else "CHART_NOT_FOUND"
            )
            return base
        return _project_series(base, matching, requested_interval)


def _project_series(
    base: dict[str, object],
    matching: dict[str, Any],
    requested_interval: str,
) -> dict[str, object]:
    raw_bars = matching.get("bars")
    if not isinstance(raw_bars, list) or not raw_bars:
        base["error"] = "CHART_EMPTY"
        return base
    candles = []
    timezone_name = matching.get("timezone")
    try:
        chart_tz = ZoneInfo(str(timezone_name))
    except (ZoneInfoNotFoundError, ValueError):
        chart_tz = None
    for item in raw_bars:
        if not isinstance(item, dict):
            continue
        candle = {
            "time": item.get("date"),
            "open": item.get("open"),
            "high": item.get("high"),
            "low": item.get("low"),
            "close": item.get("close"),
            "volume": item.get("volume"),
        }
        if requested_interval != DEFAULT_INTERVAL and chart_tz is not None:
            try:
                local = datetime.strptime(str(item.get("date")), "%Y-%m-%d %H:%M").replace(
                    tzinfo=chart_tz
                )
            except ValueError:
                pass
            else:
                candle["timestamp"] = int(local.timestamp())
        candles.append(candle)
    if not candles:
        base["error"] = "CHART_EMPTY"
        return base
    integrity = _series_integrity(matching, requested_interval, chart_tz)
    base.update(
        {
            "bar_set_id": matching.get("bar_set_id"),
            "interval": matching.get("interval"),
            "candles": candles,
            "available": True,
            "source": matching.get("source"),
            "as_of": matching.get("as_of"),
            "adjusted": matching.get("adjusted"),
            # 저장된 gap_count 는 그 시계열을 **쓴 시점**의 사실이다(생산자 각인). v1 시절 파일은
            # null 이라 그대로 null 로 남고, 아래 판독-시점 재계산이 그 빈자리를 메운다.
            "gap_count": matching.get("gap_count"),
            "bar_integrity": integrity.to_dict(),
            "timezone": timezone_name,
        }
    )
    return base


_US_CALENDAR = UsTradingCalendar()


def _series_integrity(
    matching: dict[str, Any], requested_interval: str, chart_tz: ZoneInfo | None
) -> BarIntegrity:
    """저장된 봉으로 **판독 시점에** 무결성을 다시 센다(W3-T3 데스크 배지의 사실 원천).

    왜 재계산인가: 영속된 ``gap_count`` 는 생산 시점의 스칼라 하나뿐이라 "왜"(결번인지 stale
    인지 조정기준 미상인지)를 담지 못하고, 2026-09-05 이전에 쓰인 1,036 파일은 그 값마저
    null 이다. 봉 라벨은 파일 안에 전부 있으므로 같은 커널로 다시 세면 옛 파일도 판정이 선다.
    실패하면 ``UNKNOWN``(사유 코드 동반) — 빈 값이나 COMPLETE 로 강등하지 않는다.
    """
    labels = [
        item.get("date") for item in matching.get("bars", [])
        if isinstance(item, dict) and isinstance(item.get("date"), str)
    ]
    if not labels:
        return UNKNOWN_INTEGRITY
    market = str(matching.get("market") or "").upper()
    basis = price_basis_of(matching.get("adjusted"))
    try:
        if requested_interval == DEFAULT_INTERVAL:
            expected = None
            if market == "KR":
                expected = expected_sessions_between(labels[0], labels[-1], kr_is_open_day)
            elif market == "US":
                expected = expected_sessions_between(
                    labels[0], labels[-1], _US_CALENDAR.is_open_day
                )
            return daily_series_integrity(
                labels, expected_sessions=expected, price_basis=basis
            )
        if market not in {"KR", "US"}:
            return UNKNOWN_INTEGRITY
        early = []
        if market == "US":
            early = [
                day for day in {label[:10] for label in labels}
                if _US_CALENDAR.is_early_close_day(
                    datetime.strptime(day, "%Y-%m-%d").date()
                )
            ]
        return intraday_series_integrity(
            labels,
            market=market,
            minutes=int(requested_interval[:-1]),
            timezone=chart_tz,
            early_close_sessions=early,
            price_basis=basis,
        )
    except (BarIntegrityError, ValueError):
        return UNKNOWN_INTEGRITY


def _items(snapshot: object, section: str, *, key: str = "items") -> list[dict[str, Any]]:
    root = snapshot if isinstance(snapshot, dict) else {}
    block = root.get(section)
    values = block.get(key) if isinstance(block, dict) else None
    return [item for item in values if isinstance(item, dict)] if isinstance(values, list) else []


def _scenario_rows(snapshot: dict[str, Any]) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    scenarios = snapshot.get("scenarios")
    if isinstance(scenarios, dict):
        for key in ("watching", "entered"):
            values = scenarios.get(key)
            if isinstance(values, list):
                rows.extend(item for item in values if isinstance(item, dict))
    auto = snapshot.get("auto")
    lanes = auto.get("lanes") if isinstance(auto, dict) else None
    if isinstance(lanes, dict):
        for lane in lanes.values():
            values = lane.get("items") if isinstance(lane, dict) else None
            if isinstance(values, list):
                rows.extend(item for item in values if isinstance(item, dict))
    return rows


def _position_id(row: dict[str, Any]) -> object:
    return row.get("position_id") or row.get("trade_id") or row.get("run_id")


def _project(row: dict[str, Any], keys: tuple[str, ...]) -> dict[str, Any]:
    return {key: row[key] for key in keys if key in row}


def _scenario_overlay(row: dict[str, Any]) -> dict[str, Any]:
    return _project(
        row,
        (
            "request_id",
            "scenario_id",
            "scenario_revision",
            "bar_revision",
            "state",
            "playbook",
            "entry",
            "entry1",
            "entry2",
            "entry_band",
            "stop",
            "target",
            "current_price",
        ),
    )


def _position_overlay(row: dict[str, Any]) -> dict[str, Any]:
    projected = _project(
        row,
        (
            "position_id",
            "trade_id",
            "run_id",
            "bar_revision",
            "originating_scenario_id",
            "originating_scenario_revision",
            "actual_avg_entry",
            "entry_price",
            "current_stop",
            "active_sl",
            "current_price",
            "qty",
            "quantity",
            "position_state",
            "state",
        ),
    )
    projected["position_id"] = _position_id(row)
    return projected


def _research_scenario_overlay(row: dict[str, Any]) -> dict[str, Any]:
    return _project(
        row,
        (
            "scenario_id",
            "revision",
            "status",
            "playbook",
            "entry",
            "stop",
            "target",
            "rr",
            "valid_until",
            "rejection_reason",
        ),
    )


__all__ = ["DEFAULT_INTERVAL", "SUPPORTED_INTERVALS", "StockChartReader"]
