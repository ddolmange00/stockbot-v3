"""yf_bar_provider — bulk download → DailyBar adapt, batching, retry, silent-drop surfacing.

The ``download`` callable is injected with pandas frames the test builds — no network/yfinance.
"""
from __future__ import annotations

import pandas as pd

from stockbot.markets.us.sources.yf_bar_provider import fetch_yf_daily_bars_bulk

_FIELDS = ["Open", "High", "Low", "Close", "Volume"]


def _series(sym_rows: dict) -> pd.DataFrame:
    """sym_rows: {sym: {date_str: (o,h,l,c,v)}} → multi-ticker frame (group_by='ticker' shape)."""
    frames = {}
    for sym, rows in sym_rows.items():
        idx = pd.to_datetime(list(rows.keys()), format="%Y%m%d")
        data = {f: [rows[d][i] for d in rows] for i, f in enumerate(_FIELDS)}
        frames[sym] = pd.DataFrame(data, index=idx)
    return pd.concat(frames, axis=1)


def _bar(c):
    return (c * 0.99, c * 1.01, c * 0.98, c, 1000.0)


def test_multi_ticker_adapts_to_ascending_dailybars():
    df = _series({
        "AAPL": {"20260708": _bar(10), "20260709": _bar(11), "20260710": _bar(12)},
        "MSFT": {"20260709": _bar(20), "20260710": _bar(21)},
    })
    res = fetch_yf_daily_bars_bulk(["AAPL", "MSFT"], download=lambda batch, **_: df)
    assert res.requested == 2 and res.returned == 2 and res.empty_symbols == ()
    aapl = res.bars["AAPL"]
    assert [b.date for b in aapl] == ["20260708", "20260709", "20260710"]  # ascending
    assert aapl[-1].close == 12.0 and aapl[-1].high == 12 * 1.01
    assert len(res.bars["MSFT"]) == 2


def test_nan_and_nonpositive_rows_dropped():
    df = _series({
        "AAPL": {"20260708": _bar(10), "20260709": (float("nan"), 11, 10, 11, 5),
                 "20260710": (0.0, 12, 11, 12, 5), "20260713": _bar(13)},
    })
    res = fetch_yf_daily_bars_bulk(["AAPL"], download=lambda batch, **_: df)
    # NaN-open row and zero-open row both dropped; 2 clean bars remain
    assert [b.date for b in res.bars["AAPL"]] == ["20260708", "20260713"]


def test_impossible_ohlc_row_is_dropped_without_losing_clean_symbol_history(caplog):
    df = _series({
        "AAPL": {
            "20260708": _bar(10),
            "20260709": (10.0, 10.5, 9.5, 11.0, 1000.0),
            "20260710": _bar(12),
        },
    })

    res = fetch_yf_daily_bars_bulk(["AAPL"], download=lambda batch, **_: df)

    assert [bar.date for bar in res.bars["AAPL"]] == ["20260708", "20260710"]
    assert "OHLC_RANGE_IMPOSSIBLE" in caplog.text


def test_silent_drop_surfaced_as_empty_symbol():
    df = _series({"AAPL": {"20260710": _bar(12)}})  # MSFT requested but absent from frame
    res = fetch_yf_daily_bars_bulk(["AAPL", "MSFT"], download=lambda batch, **_: df)
    assert res.returned == 1 and res.empty_symbols == ("MSFT",)


def test_partial_batch_retries_only_unresolved_symbols():
    calls = []

    def dl(batch, **_):
        calls.append(list(batch))
        symbol = "AAPL" if len(calls) == 1 else "MSFT"
        return _series({symbol: {"20260710": _bar(12)}})

    res = fetch_yf_daily_bars_bulk(
        ["AAPL", "MSFT"], max_retries=1, download=dl, sleep=lambda _s: None
    )

    assert calls == [["AAPL", "MSFT"], ["MSFT"]]
    assert res.returned == 2
    assert res.empty_symbols == ()
    assert res.failed_batches == 0


def test_batching_splits_requests():
    seen_batches = []

    def dl(batch, **_):
        seen_batches.append(list(batch))
        return _series({s: {"20260710": _bar(10)} for s in batch})

    res = fetch_yf_daily_bars_bulk([f"S{i}" for i in range(5)], batch_size=2, download=dl)
    assert [len(b) for b in seen_batches] == [2, 2, 1]  # 5 symbols / batch 2
    assert res.returned == 5


def test_empty_batch_retries_then_succeeds():
    calls = {"n": 0}

    def dl(batch, **_):
        calls["n"] += 1
        if calls["n"] == 1:
            return pd.DataFrame()  # first attempt empty (transient throttle)
        return _series({s: {"20260710": _bar(10)} for s in batch})

    res = fetch_yf_daily_bars_bulk(["AAPL"], max_retries=2, download=dl, sleep=lambda _s: None)
    assert calls["n"] == 2 and res.returned == 1 and res.failed_batches == 0


def test_persistent_empty_batch_counts_failed_and_surfaces_symbols():
    res = fetch_yf_daily_bars_bulk(
        ["AAPL", "MSFT"], max_retries=1, download=lambda batch, **_: pd.DataFrame(),
        sleep=lambda _s: None,
    )
    assert res.failed_batches == 1 and res.returned == 0
    assert set(res.empty_symbols) == {"AAPL", "MSFT"}


def test_download_exception_does_not_abort_scan():
    def dl(batch, **_):
        raise RuntimeError("yahoo 429")

    res = fetch_yf_daily_bars_bulk(["AAPL"], max_retries=1, download=dl, sleep=lambda _s: None)
    assert res.returned == 0 and res.failed_batches == 1  # honest empty, no raise


def test_single_ticker_nonmultiindex_frame():
    # a 1-symbol batch may come back as a flat (single-level) frame
    idx = pd.to_datetime(["20260709", "20260710"], format="%Y%m%d")
    flat = pd.DataFrame({f: [_bar(10)[i], _bar(11)[i]] for i, f in enumerate(_FIELDS)}, index=idx)
    res = fetch_yf_daily_bars_bulk(["AAPL"], download=lambda batch, **_: flat)
    assert res.returned == 1 and len(res.bars["AAPL"]) == 2


def test_flat_frame_for_multi_symbol_batch_is_dropped_not_fanned_out(caplog):
    # F1 pin: a flat frame on an N>1 batch must NOT fan one ticker's bars onto every symbol
    idx = pd.to_datetime(["20260709", "20260710"], format="%Y%m%d")
    flat = pd.DataFrame({f: [_bar(10)[i], _bar(11)[i]] for i, f in enumerate(_FIELDS)}, index=idx)
    res = fetch_yf_daily_bars_bulk(["AAPL", "MSFT"], batch_size=2, download=lambda batch, **_: flat)
    assert res.returned == 0 and set(res.empty_symbols) == {"AAPL", "MSFT"}  # no phantom bars
