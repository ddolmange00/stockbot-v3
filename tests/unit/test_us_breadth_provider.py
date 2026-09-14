"""UsBreadthProvider — 미장 내부지표 어댑터(원장/벌크 판독·PIT·evidence·일 원장).

무네트워크·무실데이터: 패널은 합성이고 원장은 ``tmp_path`` 다(실 ``data/`` 무접촉).
"""
from __future__ import annotations

import json

import pytest

from stockbot.market_data.breadth_internals import BreadthInternalsParams
from stockbot.markets.us.sources.us_breadth_provider import (
    PANEL_SOURCE_LEDGER,
    PANEL_SOURCE_SCAN_BULK,
    US_BREADTH_MEASUREMENT_CONTRACT,
    US_BREADTH_SOURCE,
    UsBreadthDailyLedger,
    UsBreadthProvider,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth

SESSIONS = [f"202603{day:02d}" for day in range(1, 9)]
PARAMS = BreadthInternalsParams(
    ma_windows=(3,), high_low_window=4, ad_smoothing_sessions=3,
    min_members=2, min_window_coverage=1.0,
)


def _bars(closes: list[float], sessions: list[str] | None = None) -> list[DailyBar]:
    axis = sessions or SESSIONS
    return [
        DailyBar(date=s, open=c, high=c * 1.01, low=c * 0.99, close=c, volume=1000.0)
        for s, c in zip(axis, closes, strict=True)
    ]


def _panel(n_up: int = 3, n_down: int = 2) -> dict[str, list[DailyBar]]:
    panel: dict[str, list[DailyBar]] = {}
    for i in range(n_up):
        panel[f"UP{i}"] = _bars([100.0 + n for n in range(len(SESSIONS))])
    for i in range(n_down):
        panel[f"DN{i}"] = _bars([100.0 - n for n in range(len(SESSIONS))])
    return panel


class _FakeStore:
    """``UsMarketOhlcvStore`` 판독 계약의 최소 구현(파일 IO 없이 같은 시그니처)."""

    def __init__(self, panel: dict[str, list[DailyBar]], sessions: list[str]) -> None:
        self._panel = panel
        self._sessions = sessions
        self.series_calls = 0

    def load_cached_trading_days(self, *, limit=None, end_date=None, since=None) -> list[str]:
        days = [
            d for d in self._sessions
            if (end_date is None or d <= end_date) and (since is None or d >= since)
        ]
        return days[-limit:] if limit is not None and limit > 0 else days

    def bar_series(self, symbols, *, start=None, end=None):
        self.series_calls += 1
        wanted = list(dict.fromkeys(symbols))
        return {
            symbol: tuple(
                bar for bar in self._panel.get(symbol, ())
                if (start is None or bar.date >= start) and (end is None or bar.date <= end)
            )
            for symbol in wanted
        }


# ── 패널 경로 ──────────────────────────────────────────────────────────────────────────


def test_scan_bulk_panel_needs_no_store_or_network():
    provider = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol=_panel(), params=PARAMS,
        computed_at_utc="2026-03-09T00:00:00+00:00",
    )
    snap = provider.get_breadth_internals()
    assert snap is not None
    assert snap.session == SESSIONS[-1]
    assert (snap.advance_decline.advances, snap.advance_decline.declines) == (3, 2)
    assert provider.panel_source == PANEL_SOURCE_SCAN_BULK


def test_ledger_panel_matches_bulk_panel_and_reads_in_chunks():
    store = _FakeStore(_panel(), SESSIONS)
    provider = UsBreadthProvider(
        SESSIONS[-1], store=store, symbols=sorted(_panel()), params=PARAMS, chunk_symbols=2,
    )
    snap = provider.get_breadth_internals()
    bulk = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol=_panel(), params=PARAMS,
    ).get_breadth_internals()
    assert snap is not None and bulk is not None
    assert snap.to_dict() == bulk.to_dict()
    assert store.series_calls == 3          # 5 심볼 / 청크 2
    assert provider.panel_source == PANEL_SOURCE_LEDGER


def test_ledger_without_symbols_is_broken_not_silently_empty():
    store = _FakeStore(_panel(), SESSIONS)
    provider = UsBreadthProvider(SESSIONS[-1], store=store, params=PARAMS)
    assert provider.get_breadth_internals() is None
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.BROKEN
    assert evidence.error_code is not None
    assert "NO_PANEL_SOURCE" in evidence.error_code


def test_future_sessions_are_never_used_pit():
    """앵커 이후 날짜(미완료 당일 봉)는 세션 축에서 배제된다."""
    future = [*SESSIONS, "20260309"]
    panel = {s: _bars([*[100.0 + n for n in range(len(SESSIONS))], 500.0], future)
             for s in ("A", "B", "C")}
    provider = UsBreadthProvider(SESSIONS[-1], bars_by_symbol=panel, params=PARAMS)
    snap = provider.get_breadth_internals()
    assert snap is not None
    assert snap.session == SESSIONS[-1]
    assert all(row.session <= SESSIONS[-1] for row in snap.session_advance_decline)


def test_ledger_behind_anchor_is_stale_not_live():
    store = _FakeStore(_panel(), SESSIONS[:-1])       # 원장이 1 세션 뒤처짐
    provider = UsBreadthProvider(
        SESSIONS[-1], store=store, symbols=sorted(_panel()), params=PARAMS,
    )
    snap = provider.get_breadth_internals()
    assert snap is not None
    assert snap.session == SESSIONS[-2]
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.STALE
    assert evidence.error_code == "US_BREADTH_LEDGER_BEHIND_ANCHOR"


def test_session_axis_too_short_is_broken_with_reason():
    provider = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol={"A": _bars([100.0] * 8)}, session_dates=SESSIONS[-1:],
        params=PARAMS,
    )
    assert provider.get_breadth_internals() is None
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.BROKEN
    assert "SESSION_AXIS_TOO_SHORT" in (evidence.error_code or "")


def test_sub_min_members_is_empty_evidence_not_broken():
    provider = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol={"A": _bars([100.0 + n for n in range(8)])}, params=PARAMS,
    )
    assert provider.get_breadth_internals() is None
    evidence = provider.source_evidence()
    assert evidence.health is EvidenceHealth.EMPTY
    assert "SUB_MIN_MEMBERS" in (evidence.blank_reason or "")


@pytest.mark.parametrize("bad", ["2026-03-08", "abc", "202603081", ""])
def test_invalid_anchor_raises(bad):
    with pytest.raises(ValueError):
        UsBreadthProvider(bad)


# ── 조정기준 가드(US 임계 SSOT 주입) ───────────────────────────────────────────────────


def test_split_symbol_is_dropped_from_history_axes_by_us_threshold():
    """|log return| >= 0.4 = ``us_core_screen.CORPORATE_ACTION_LOG_RETURN_LIMIT`` 가 실제로 걸린다."""
    panel = _panel()
    # 2:1 분할이 **4 세션 창 안**에서 일어난다(3 세션 창은 그 뒤라 깨끗).
    panel["SPLIT"] = _bars([200.0, 200.0, 200.0, 200.0, 200.0, 100.0, 100.0, 101.0])
    provider = UsBreadthProvider(SESSIONS[-1], bars_by_symbol=panel, params=PARAMS)
    snap = provider.get_breadth_internals()
    assert snap is not None
    assert snap.corporate_action_suspect == 1
    assert snap.new_high_low.counted == 5       # SPLIT 은 4 세션 창에서 빠진다
    assert {ma.window: ma.counted for ma in snap.moving_average}[3] == 6  # 3 세션 창은 유효
    assert provider.counts()["corporate_action_suspect"] == 1


# ── evidence / market_context ──────────────────────────────────────────────────────────


def test_source_evidence_carries_window_and_frozen_contract():
    provider = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol=_panel(), params=PARAMS,
        computed_at_utc="2026-03-09T00:00:00+00:00",
    )
    evidence = provider.source_evidence()
    assert evidence.source == US_BREADTH_SOURCE
    assert evidence.health is EvidenceHealth.LIVE
    assert evidence.as_of == "2026-03-08T00:00:00+00:00"
    assert "ma3" in (evidence.revision or "")
    assert US_BREADTH_MEASUREMENT_CONTRACT.metric in (evidence.revision or "")
    assert 0.0 < (evidence.coverage or 0.0) <= 1.0


def test_market_context_uses_shared_top_level_keys_and_no_invented_regime_label():
    provider = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol=_panel(), params=PARAMS,
        computed_at_utc="2026-03-09T00:00:00+00:00",
    )
    context = provider.market_context()
    assert context["market"] == "US"
    assert context["asof_session"] == "2026-03-08"
    assert context["computed_at_utc"] == "2026-03-09T00:00:00+00:00"
    assert context["data_sources"] == {"breadth_internals": PANEL_SOURCE_SCAN_BULK}
    assert context["blank_reason"] is None
    assert context["measurement_contract"] == US_BREADTH_MEASUREMENT_CONTRACT.to_dict()
    assert context["breadth"]["above_ma3_pct"] == 60.0
    # 국장 4값 health 라벨은 이 계층에서 만들지 않는다(분류 SSOT 는 market_breadth).
    assert "health" not in context and "market_regime" not in context


def test_market_context_carries_blank_reason_when_unavailable():
    provider = UsBreadthProvider(
        SESSIONS[-1], bars_by_symbol={"A": _bars([100.0] * 8)}, params=PARAMS,
    )
    context = provider.market_context()
    assert context["breadth"] is None
    assert "SUB_MIN_MEMBERS" in context["blank_reason"]


# ── 일 원장 ────────────────────────────────────────────────────────────────────────────


def test_daily_ledger_appends_once_per_session_and_is_immutable(tmp_path):
    path = tmp_path / "us_breadth_daily.json"
    ledger = UsBreadthDailyLedger(path)
    provider = UsBreadthProvider(SESSIONS[-1], bars_by_symbol=_panel(), params=PARAMS)
    snap = provider.get_breadth_internals()
    assert snap is not None
    assert ledger.record(snap, panel_source=PANEL_SOURCE_SCAN_BULK) is True
    assert ledger.record(snap, panel_source=PANEL_SOURCE_SCAN_BULK) is False   # 불변
    payload = json.loads(path.read_text(encoding="utf-8"))
    row = payload["sessions"][SESSIONS[-1]]
    assert row["advances"] == 3
    assert row["panel_source"] == PANEL_SOURCE_SCAN_BULK
    assert row["measurement_contract"] == US_BREADTH_MEASUREMENT_CONTRACT.to_dict()
    assert ledger.load()[SESSIONS[-1]]["advances"] == 3


def test_daily_ledger_keeps_only_the_newest_sessions(tmp_path):
    path = tmp_path / "us_breadth_daily.json"
    ledger = UsBreadthDailyLedger(path, max_sessions=2)
    for index in (5, 6, 7):
        anchor = SESSIONS[index]
        provider = UsBreadthProvider(
            anchor, bars_by_symbol=_panel(), session_dates=SESSIONS[: index + 1], params=PARAMS,
        )
        snap = provider.get_breadth_internals()
        assert snap is not None
        assert ledger.record(snap, panel_source=PANEL_SOURCE_SCAN_BULK) is True
    assert sorted(ledger.load()) == [SESSIONS[6], SESSIONS[7]]


def test_daily_ledger_survives_corrupt_file(tmp_path):
    path = tmp_path / "us_breadth_daily.json"
    path.write_text("{not json", encoding="utf-8")
    ledger = UsBreadthDailyLedger(path)
    assert ledger.load() == {}
