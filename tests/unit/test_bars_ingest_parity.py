"""`normalize/bars.py` (now a thin layer over `stockcore.bars_*`) replays the verdicts its Python
original recorded in `rust/stock-data/tests/fixtures/bars_ingest_parity.json` — through the binding,
so the dict ↔ row conversion and the error-class translation are what is checked (the Rust golden
`golden_bars_ingest.rs` covers the kernel; the cases only the binding sees — a mapping with the wrong
column set, a price mapping without `close` — are here)."""

from __future__ import annotations

import json
from decimal import Decimal
from pathlib import Path

import pytest
from stockbot_io.normalize import bars as B

FIXTURE = Path(__file__).resolve().parents[2] / "rust/stock-data/tests/fixtures/bars_ingest_parity.json"
CASES = json.loads(FIXTURE.read_text(encoding="utf-8"))


def _row(encoded):
    if isinstance(encoded, list):
        return dict(zip(B.BARS_COLUMNS, encoded, strict=True))
    return dict(encoded["dict"])


def _encoded(row):
    return [row[c] for c in B.BARS_COLUMNS]


@pytest.mark.parametrize("case", CASES["merge"], ids=lambda c: c["name"])
def test_merge_matches_the_python_original(case) -> None:
    committed = [_row(r) for r in case["committed"]]
    fetched = [_row(r) for r in case["fetched"]]
    if "error" in case:
        with pytest.raises(getattr(B, case["error"]["type"])) as caught:
            B.merge_with_committed(committed, fetched)
        assert str(caught.value) == case["error"]["message"]
        return
    merged = B.merge_with_committed(committed, fetched)
    assert [_encoded(r) for r in merged.rows] == case["merged"]["rows"]
    assert (merged.carried_pit_rows, merged.added_rows, merged.revised) == (
        case["merged"]["carried_pit_rows"],
        case["merged"]["added_rows"],
        case["merged"]["revised"],
    )
    # The rows are copies — the caller's dicts are not the snapshot's.
    assert all(r is not s for r in merged.rows for s in (*committed, *fetched))


@pytest.mark.parametrize("case", CASES["bars_row"], ids=lambda c: c["instrument_id"])
def test_bars_row_matches_the_python_original(case) -> None:
    names = ("open", "high", "low", "close")
    prices = {n: Decimal(t) for n, t in zip(names, case["prices"], strict=True) if t is not None}
    turnover = case["turnover"]
    if turnover is not None:
        turnover = turnover[1] if turnover[0] == "int" else Decimal(turnover[1])
    kwargs = {
        k: case[k]
        for k in ("instrument_id", "market", "ts_ns", "volume", "pit_available_at_ns", "quality", "source_id", "revision")
    }
    if "error" in case:
        with pytest.raises(B.NormalizeError, match="^" + case["error"]["message"].replace("[", r"\[").replace("]", r"\]") + "$"):
            B.bars_row(prices=prices, turnover=turnover, **kwargs)
        return
    assert _encoded(B.bars_row(prices=prices, turnover=turnover, **kwargs)) == case["row"]


def test_markers_match_the_python_original() -> None:
    markers = CASES["markers"]
    for item in markers["listed_scope"]:
        assert B.listed_scope(item["symbols"]) == item["scope"]
    for item in markers["bar_status_marker"]:
        if "error" in item:
            with pytest.raises(B.NormalizeError) as caught:
                B.bar_status_marker(*item["args"])
            assert str(caught.value) == item["error"]["message"]
        else:
            assert B.bar_status_marker(*item["args"]) == item["marker"]
    for item in markers["bar_coverage_of"]:
        if "error" in item:
            with pytest.raises(B.NormalizeError) as caught:
                B.bar_coverage_of(item["entries"])
            assert str(caught.value) == item["error"]["message"]
            continue
        parsed = B.bar_coverage_of(item["entries"])
        assert [[tf, day, [list(s) for s in sources]] for (tf, day), sources in sorted(parsed.coverage.items())] == item["coverage"]
        assert [[*key, status] for key, status in sorted(parsed.statuses.items())] == item["statuses"]


def test_a_nan_price_raises_what_decimal_raises() -> None:
    """Python compared a NaN price (`value <= 0`) and `decimal` raised `InvalidOperation` — the
    kernel refuses the same comparison and the layer raises the same class."""
    from decimal import InvalidOperation

    import stockcore

    record = ("S 20260901 090000", 1, 2, ("ok", None), ("ok", (["NaN", "1", "1", "1"], 5)))
    with pytest.raises(InvalidOperation):
        B.call_kernel(stockcore.kis_minute_day, [record], True)
