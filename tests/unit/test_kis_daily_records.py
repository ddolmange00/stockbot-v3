"""Tests for parse_daily_bars (KIS inquire-daily-itemchartprice output2 parser)."""
from __future__ import annotations

from v3_trader.execution.kis_daily_records import parse_daily_bars


def _row(date, o="100", h="110", low="90", c="105", vol="1000"):
    return {
        "stck_bsop_date": date, "stck_oprc": o, "stck_hgpr": h,
        "stck_lwpr": low, "stck_clpr": c, "acml_vol": vol,
    }


def test_sorts_newest_first_to_chronological():
    # KIS returns output2 newest-first; parser must emit oldest-first.
    payload = {"output2": [_row("20260103"), _row("20260102"), _row("20260101")]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260101", "20260102", "20260103"]
    assert bars[-1].close == 105.0


def test_empty_or_missing_output2():
    assert parse_daily_bars({}) == []
    assert parse_daily_bars({"output2": []}) == []
    assert parse_daily_bars({"output2": None}) == []
    assert parse_daily_bars({"output2": "garbage"}) == []


def test_skips_malformed_rows():
    payload = {"output2": [
        _row("20260101"),
        {"not": "a bar"},                       # missing fields
        _row("2026010", h="110"),               # bad date length
        _row("20260102", c="-nan"),             # unparseable close
        _row("20260103", vol="abc"),            # unparseable volume
        _row("20260104"),
    ]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260101", "20260104"]


def test_zero_or_negative_price_skipped():
    payload = {"output2": [_row("20260101", c="0"), _row("20260102")]}
    bars = parse_daily_bars(payload)
    assert [b.date for b in bars] == ["20260102"]


def test_zero_volume_is_kept():
    # Volume may legitimately be 0 (a halted day); only negative/non-finite is rejected.
    payload = {"output2": [_row("20260101", vol="0")]}
    bars = parse_daily_bars(payload)
    assert len(bars) == 1 and bars[0].volume == 0.0
