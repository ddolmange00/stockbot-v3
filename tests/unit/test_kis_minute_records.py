"""KIS minute-bar parser tests (FHKST03010200, 2026-06-01 probe-confirmed shape).

분기 테이블(원칙 H): probe shape/정렬 · 빈·비list output2 · 깨진 timestamp · 잘못된 시각 ·
unusable OHLC(present 0가=조용히 skip vs OHLC 키 부재=schema drift WARNING) ·
zero-vol keep · negative-vol skip · non-dict row · close=stck_prpr ·
tz-aware KST · forward.compute_forward_windows 소비자 계약 통합.
"""
from __future__ import annotations

from datetime import timedelta

from stockbot.learning.measurement.reject_tracker.forward import compute_forward_windows
from stockbot.markets.kr.feed.kis_minute_records import parse_minute_bars


def _row(date: str, hhmmss: str, o="100", h="110", low="90", prpr="105", vol="1000"):
    return {
        "stck_bsop_date": date, "stck_cntg_hour": hhmmss,
        "stck_oprc": o, "stck_hgpr": h, "stck_lwpr": low,
        "stck_prpr": prpr, "cntg_vol": vol,
    }


def test_probe_shape_newest_first_sorted_chronological():
    # KIS returns NEWEST-FIRST (probe): 100000, 095900, 095800.
    payload = {"output2": [
        _row("20260601", "100000", prpr="105"),
        _row("20260601", "095900", prpr="104"),
        _row("20260601", "095800", prpr="103"),
    ]}
    bars = parse_minute_bars(payload)
    assert len(bars) == 3
    # sorted ascending: bars[-1] is the most recent (10:00).
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095800", "095900", "100000"]
    assert bars[-1].close == 105.0


def test_fields_mapped_correctly():
    payload = {"output2": [_row("20260601", "093100", o="328500", h="330000",
                                low="328000", prpr="330000", vol="373155")]}
    (bar,) = parse_minute_bars(payload)
    assert bar.open == 328500.0
    assert bar.high == 330000.0
    assert bar.low == 328000.0
    assert bar.close == 330000.0   # close sourced from stck_prpr
    assert bar.volume == 373155.0


def test_timestamp_is_kst_tz_aware():
    (bar,) = parse_minute_bars({"output2": [_row("20260601", "100000")]})
    assert bar.timestamp.tzinfo is not None
    assert bar.timestamp.utcoffset() == timedelta(hours=9)  # KST = UTC+9
    assert (bar.timestamp.year, bar.timestamp.month, bar.timestamp.day) == (2026, 6, 1)
    assert (bar.timestamp.hour, bar.timestamp.minute) == (10, 0)


def test_close_uses_stck_prpr_not_clpr():
    # minute output2 has NO stck_clpr key; a stray stck_clpr must be ignored.
    row = _row("20260601", "100000", prpr="105")
    row["stck_clpr"] = "999"
    (bar,) = parse_minute_bars({"output2": [row]})
    assert bar.close == 105.0


def test_empty_payload_yields_empty():
    assert parse_minute_bars({}) == []
    assert parse_minute_bars({"output2": []}) == []


def test_non_list_output2_yields_empty():
    assert parse_minute_bars({"output2": "oops"}) == []


def test_non_dict_row_skipped():
    bars = parse_minute_bars({"output2": ["junk", _row("20260601", "100000")]})
    assert len(bars) == 1


def test_unparseable_timestamp_skipped():
    bad_date = _row("2026060", "100000")     # 7-digit date
    bad_time = _row("20260601", "10000")     # 5-digit time
    bars = parse_minute_bars({"output2": [bad_date, bad_time, _row("20260601", "100000")]})
    assert len(bars) == 1


def test_invalid_hour_skipped():
    # hour 24 is not a valid datetime -> skip rather than fabricate.
    bars = parse_minute_bars({"output2": [_row("20260601", "240000"),
                                          _row("20260601", "100000")]})
    assert len(bars) == 1
    assert bars[0].timestamp.hour == 10


def test_unusable_ohlc_skipped():
    missing = _row("20260601", "100000", prpr="")     # no close
    zero_high = _row("20260601", "100100", h="0")     # non-positive high
    neg_low = _row("20260601", "100200", low="-5")
    ok = _row("20260601", "100300")
    bars = parse_minute_bars({"output2": [missing, zero_high, neg_low, ok]})
    assert len(bars) == 1
    assert bars[0].timestamp.strftime("%H%M%S") == "100300"


def test_present_zero_ohlc_skipped_quietly(caplog):
    # OHLC keys PRESENT but 0-price (presumed no-trade) -> skipped at DEBUG, no WARNING noise.
    z = _row("20260601", "100000", o="0", h="0", low="0", prpr="0", vol="0")
    with caplog.at_level("WARNING"):
        bars = parse_minute_bars({"output2": [z]})
    assert bars == []
    assert not any(
        "unusable OHLC" in r.message or "schema drift" in r.message for r in caplog.records
    )


def test_missing_ohlc_key_warns_schema_drift(caplog):
    # An ABSENT OHLC key (vs a present 0 value) means KIS likely renamed a field — must stay loud,
    # else a rename silently empties every symbol's series (timestamps keep parsing).
    drifted = {
        "stck_bsop_date": "20260601", "stck_cntg_hour": "100000",
        # stck_oprc absent (renamed)
        "stck_hgpr": "110", "stck_lwpr": "90", "stck_prpr": "105", "cntg_vol": "1000",
    }
    with caplog.at_level("WARNING"):
        bars = parse_minute_bars({"output2": [drifted]})
    assert bars == []
    assert any("schema drift" in r.message for r in caplog.records)


def test_zero_volume_minute_kept():
    # a no-trade minute (vol=0) is a legitimate illiquid bar, not corruption.
    (bar,) = parse_minute_bars({"output2": [_row("20260601", "100000", vol="0")]})
    assert bar.volume == 0.0


def test_negative_and_nonfinite_volume_skipped():
    neg = _row("20260601", "100000", vol="-1")
    nan = _row("20260601", "100100", vol="nan")
    ok = _row("20260601", "100200", vol="5")
    bars = parse_minute_bars({"output2": [neg, nan, ok]})
    assert len(bars) == 1
    assert bars[0].volume == 5.0


def test_unknown_market_raises():
    import pytest
    with pytest.raises(ValueError, match="unknown market"):
        parse_minute_bars({"output2": []}, market="ZZ")


def test_duplicate_timestamps_deduped_across_concatenated_pages():
    # caller concatenates paginated output2; a boundary minute can repeat -> keep one.
    payload = {"output2": [
        _row("20260601", "100000", prpr="105"),
        _row("20260601", "095900", prpr="104"),
        _row("20260601", "095900", prpr="104"),  # boundary dup (same bar)
        _row("20260601", "095800", prpr="103"),
    ]}
    bars = parse_minute_bars(payload)
    assert len(bars) == 3
    assert [b.timestamp.strftime("%H%M%S") for b in bars] == ["095800", "095900", "100000"]


def test_mixed_dates_sorted_chronologically():
    payload = {"output2": [
        _row("20260601", "093000", o="200", h="210", low="190", prpr="200"),
        _row("20260529", "150000", prpr="100"),  # earlier trading day
    ]}
    bars = parse_minute_bars(payload)
    assert [b.timestamp.date().isoformat() for b in bars] == ["2026-05-29", "2026-06-01"]


def test_comma_separated_numbers_parsed():
    (bar,) = parse_minute_bars({"output2": [
        _row("20260601", "100000", h="1,234,500", vol="2,000")
    ]})
    assert bar.high == 1234500.0
    assert bar.volume == 2000.0


def test_non_finite_ohlc_skipped():
    inf_high = _row("20260601", "100000", h="inf")
    ok = _row("20260601", "100100")
    bars = parse_minute_bars({"output2": [inf_high, ok]})
    assert len(bars) == 1
    assert bars[0].timestamp.strftime("%H%M%S") == "100100"


def test_impossible_intrabar_range_skipped(caplog):
    bad = _row("20260601", "100000", o="100", h="104", low="90", prpr="105")
    assert parse_minute_bars({"output2": [bad]}) == []
    assert "OHLC_RANGE_IMPOSSIBLE" in caplog.text


def test_minute_bar_satisfies_forward_consumer_contract():
    """End-to-end: parsed MinuteBar feeds forward.compute_forward_windows (look-ahead).

    reject at 09:30; bars at 09:31(+5% high) and 09:45 should drive max_upside,
    a 09:25 bar (before reject) must be excluded by the look-ahead guard.
    """
    payload = {"output2": [
        _row("20260601", "094500", o="100", h="103", low="99", prpr="102"),
        _row("20260601", "093100", o="100", h="105", low="100", prpr="104"),  # +5% high
        _row("20260601", "092500", o="100", h="120", low="100", prpr="119"),  # BEFORE reject
    ]}
    bars = parse_minute_bars(payload)
    windows = compute_forward_windows(
        reference_price=100.0,
        reject_time="2026-06-01T09:30:00+09:00",
        bars=bars,
        window_minutes=(30,),
    )
    (w30,) = windows
    assert w30.bar_count == 2                       # 09:25 excluded (look-ahead)
    assert abs(w30.max_upside_pct - 5.0) < 1e-9     # from 09:31 high=105, NOT 09:25's 120
