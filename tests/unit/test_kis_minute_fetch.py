"""KIS minute-bar pagination core tests (fetch_minute_bars, common — fake fetch_page).

분기 테이블(원칙 H): 단일 페이지(stop_at 즉시) · 다중 페이지 concat+chronological ·
anchor 스테핑(oldest-1min) 정확성 · stop_at floor 정지 · empty 페이지 정지 ·
무-timestamp 페이지만 정지(무거래 0가 엣지 페이지는 통과해 older 실봉 복구) ·
max_pages cap · no-progress(seen-anchor) guard ·
경계 중복 dedup(safety net) · param builder 키셋(probe 확정) · max_pages<1 raise.

네트워크 없음: fetch_page는 주입된 fake. 코어는 순수.
"""
from __future__ import annotations

import pytest

from engine.shared.market_data.kis_minute_records import (
    MINUTE_CHART_PATH,
    build_minute_chart_params,
    fetch_minute_bars,
)


def _row(date: str, hhmmss: str, o="100", h="110", low="90", prpr="105", vol="1000"):
    return {
        "stck_bsop_date": date, "stck_cntg_hour": hhmmss,
        "stck_oprc": o, "stck_hgpr": h, "stck_lwpr": low,
        "stck_prpr": prpr, "cntg_vol": vol,
    }


def _minutes(start_hhmm: str, end_hhmm: str) -> list[str]:
    """Inclusive HHMMSS list at 1-min steps, e.g. _minutes('0900','1000') -> 61 entries."""
    sh, sm = int(start_hhmm[:2]), int(start_hhmm[2:])
    eh, em = int(end_hhmm[:2]), int(end_hhmm[2:])
    start, end = sh * 60 + sm, eh * 60 + em
    return [f"{t // 60:02d}{t % 60:02d}00" for t in range(start, end + 1)]


class _RealisticEndpoint:
    """Mimics inquire-time-itemchartprice: ≤page_size bars at-or-below anchor, NEWEST-FIRST."""

    def __init__(self, times: list[str], *, page_size: int = 30, date: str = "20260601"):
        self._times = set(times)
        self._page_size = page_size
        self._date = date
        self.anchors: list[str] = []

    def __call__(self, anchor: str) -> dict:
        self.anchors.append(anchor)
        eligible = sorted((t for t in self._times if t <= anchor), reverse=True)
        page = eligible[: self._page_size]
        return {"output2": [_row(self._date, t) for t in page]}


class _ScriptedEndpoint:
    """Returns pre-built pages in order, then empty. For concat/dedup/stop edge cases."""

    def __init__(self, pages: list[dict]):
        self._pages = pages
        self.anchors: list[str] = []

    def __call__(self, anchor: str) -> dict:
        self.anchors.append(anchor)
        i = len(self.anchors) - 1
        return self._pages[i] if i < len(self._pages) else {"output2": []}


# -- param builder --------------------------------------------------------------------------

def test_build_minute_chart_params_probe_keyset():
    params = build_minute_chart_params("005930", "100000")
    assert params == {
        "FID_ETC_CLS_CODE": "",
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": "005930",
        "FID_INPUT_HOUR_1": "100000",
        "FID_PW_DATA_INCU_YN": "Y",
    }


def test_minute_chart_path_is_inquire_time():
    assert MINUTE_CHART_PATH.endswith("/inquire-time-itemchartprice")


# -- single page ----------------------------------------------------------------------------

def test_single_page_stops_when_oldest_at_floor():
    # 5 bars 09:56-10:00; floor 095600 == oldest -> one call only.
    ep = _RealisticEndpoint(_minutes("0956", "1000"))
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="095600")
    assert ep.anchors == ["100000"]
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == [
        "095600", "095700", "095800", "095900", "100000",
    ]


# -- multi-page concat + stepping -----------------------------------------------------------

def test_full_session_concat_chronological_and_anchor_stepping():
    # 09:00-10:00 = 61 bars, 30/page. Expect 3 calls with oldest-1min anchors, full set deduped.
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    times = [b.timestamp.strftime("%H%M%S") for b in bars]
    assert times == _minutes("0900", "1000")        # chronological, complete, deduped
    assert len(times) == 61
    # page1 oldest=093100 -> next 093000; page2 oldest=090100 -> next 090000; page3 oldest=090000 floor.
    assert ep.anchors == ["100000", "093000", "090000"]


def test_max_pages_caps_call_count():
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss=None, max_pages=2)
    assert len(ep.anchors) == 2          # capped before reaching the open
    assert len(bars) == 60               # two 30-bar pages, no overlap


# -- stop conditions ------------------------------------------------------------------------

def test_empty_page_stops_pagination():
    page = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    ep = _ScriptedEndpoint([page])  # page 2 onward -> empty
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000")
    assert len(bars) == 2
    assert len(ep.anchors) == 2          # one real page + one empty probe -> stop


def test_all_malformed_page_stops_without_crashing():
    # rows present but every row unparseable -> cannot derive a safe next anchor -> stop.
    good = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    junk = {"output2": ["nope", {"stck_bsop_date": "bad", "stck_cntg_hour": "xx"}]}
    ep = _ScriptedEndpoint([good, junk])
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss=None)
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095900", "100000"]
    assert len(ep.anchors) == 2          # fetched the junk page, then stopped (no 3rd)


def _zero(t: str) -> dict:
    """A no-trade minute: valid timestamp, 0-price OHLC (unusable bar) — KIS's live-edge form."""
    return _row("20260601", t, o="0", h="0", low="0", prpr="0", vol="0")


def test_no_trade_edge_page_pages_through_to_older_good_bars():
    # A live-edge page that is all no-trade (0-price OHLC) but has valid timestamps must NOT
    # truncate: the older real bars below it are still paged in (the bug this fixes — a symbol
    # quiet in the last minutes used to lose its whole earlier session).
    edge = {"output2": [_zero("100000"), _zero("095900")]}
    older = {"output2": [_row("20260601", "095800"), _row("20260601", "095700")]}
    ep = _ScriptedEndpoint([edge, older])
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss=None)
    times = [b.timestamp.strftime("%H%M%S") for b in bars]
    assert times == ["095700", "095800"]          # zero-price edge dropped, older bars recovered
    # edge oldest ts=095900 -> next anchor 095800 (older page) -> oldest 095700 -> 095600 -> empty.
    assert ep.anchors == ["100000", "095800", "095600"]


def test_no_trade_edge_page_does_not_warn_truncation(caplog):
    edge = {"output2": [_zero("100000"), _zero("095900")]}
    older = {"output2": [_row("20260601", "095800"), _row("20260601", "095700")]}
    ep = _ScriptedEndpoint([edge, older])
    with caplog.at_level("WARNING"):
        fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    # no-trade is benign paging-through, not corruption — no truncation warning.
    assert not any("stopping pagination early" in r.message for r in caplog.records)


def test_no_trade_edge_page_respects_stop_at_floor():
    # A no-trade page whose oldest timestamp is already at/below the floor stops there cleanly.
    edge = {"output2": [_zero("095700"), _zero("095600")]}    # oldest 095600 == floor
    ep = _ScriptedEndpoint([edge])
    bars = fetch_minute_bars(ep, anchor_hhmmss="095700", stop_at_hhmmss="095600")
    assert bars == []                              # all no-trade, nothing usable
    assert ep.anchors == ["095700"]                # floor reached on the no-trade page -> no 2nd call


def test_no_progress_anchor_breaks_loop():
    # An endpoint that ignores the anchor and always returns the same page would loop; the
    # seen-anchor guard breaks after the computed next anchor repeats.
    fixed = {"output2": [_row("20260601", "095900"), _row("20260601", "095800")]}

    calls = {"n": 0}

    def constant(anchor: str) -> dict:
        calls["n"] += 1
        return fixed

    bars = fetch_minute_bars(constant, anchor_hhmmss="100000", max_pages=14)
    assert calls["n"] == 2               # 100000 -> (oldest-1)=095700 -> 095700 repeats -> break
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095800", "095900"]


# -- dedup safety net (concatenated boundary) -----------------------------------------------

def test_boundary_duplicate_minute_deduped():
    # Two pages share 095900 (a boundary repeat a real endpoint shouldn't produce given the
    # oldest-1 step, but the parser dedups concatenated pages as a safety net).
    p1 = {"output2": [_row("20260601", "100000"), _row("20260601", "095900", prpr="105")]}
    p2 = {"output2": [_row("20260601", "095900", prpr="999"), _row("20260601", "095800")]}
    ep = _ScriptedEndpoint([p1, p2])
    bars = fetch_minute_bars(ep, anchor_hhmmss="100000")
    times = [b.timestamp.strftime("%H%M%S") for b in bars]
    assert times == ["095800", "095900", "100000"]   # 095900 appears once
    # first-wins dedup keeps the page1 close after the chronological sort.
    dup = next(b for b in bars if b.timestamp.strftime("%H%M%S") == "095900")
    assert dup.close == 105.0


# -- guards ---------------------------------------------------------------------------------

def test_max_pages_below_one_raises():
    with pytest.raises(ValueError, match="max_pages"):
        fetch_minute_bars(lambda a: {"output2": []}, anchor_hhmmss="100000", max_pages=0)


def test_non_padded_anchor_raises():
    with pytest.raises(ValueError, match="anchor_hhmmss"):
        fetch_minute_bars(lambda a: {"output2": []}, anchor_hhmmss="90000")


def test_non_padded_stop_at_raises_not_silent_short_series():
    # "90000" (5-digit) would make the lexicographic floor compare terminate early; reject it.
    ep = _RealisticEndpoint(_minutes("0900", "1000"))
    with pytest.raises(ValueError, match="stop_at_hhmmss"):
        fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="90000")


def test_all_malformed_page_logs_truncation_warning(caplog):
    good = {"output2": [_row("20260601", "100000"), _row("20260601", "095900")]}
    junk = {"output2": ["nope", {"stck_bsop_date": "bad", "stck_cntg_hour": "xx"}]}
    ep = _ScriptedEndpoint([good, junk])
    with caplog.at_level("WARNING"):
        bars = fetch_minute_bars(ep, anchor_hhmmss="100000", stop_at_hhmmss="090000")
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095900", "100000"]
    assert any("stopping pagination early" in r.message for r in caplog.records)
