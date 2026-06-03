"""KOSPI market-regime slice 1 (pure core) tests.

- parse_index_daily_bars: probe-confirmed fields, newest-first -> chronological, honest skip
- compute_kospi_regime: V2-parity ma20/return_20d, honest-None on insufficient/non-finite
- KospiTrendOk condition: PASS/FAIL/NA matrix
"""
from __future__ import annotations

import pytest

from v3_trader.activation.conditions import ActivationParams, KospiTrendOk
from v3_trader.activation.kospi_regime import compute_kospi_regime
from v3_trader.activation.models import ActivationContext
from v3_trader.execution.kis_index_records import parse_index_daily_bars

# --------------------------------------------------------------------------- #
# parse_index_daily_bars
# --------------------------------------------------------------------------- #

def _idx_row(date: str, close: str, *, o="100.0", h="110.0", low="90.0", vol="1000"):
    return {
        "stck_bsop_date": date,
        "bstp_nmix_oprc": o,
        "bstp_nmix_hgpr": h,
        "bstp_nmix_lwpr": low,
        "bstp_nmix_prpr": close,  # 지수는 prpr이 종가(probe 확정)
        "acml_vol": vol,
    }


def test_parse_index_close_is_prpr_and_sorted_chronological():
    # KIS returns newest-first; parser must sort ascending (bars[-1] = newest)
    payload = {"output2": [_idx_row("20260602", "8801.49"), _idx_row("20260601", "8700.00")]}
    bars = parse_index_daily_bars(payload)
    assert len(bars) == 2
    assert bars[0].date == "20260601"
    assert bars[-1].date == "20260602"
    assert bars[-1].close == 8801.49  # prpr -> close


def test_parse_index_skips_malformed_rows():
    payload = {"output2": [
        _idx_row("20260602", "8800.0"),
        {"stck_bsop_date": "bad", "bstp_nmix_prpr": "1"},   # bad date
        _idx_row("20260601", "0"),                          # non-positive close
        _idx_row("2026", "100"),                            # short date
    ]}
    bars = parse_index_daily_bars(payload)
    assert [b.date for b in bars] == ["20260602"]


def test_parse_index_empty_and_non_list():
    assert parse_index_daily_bars({}) == []
    assert parse_index_daily_bars({"output2": None}) == []
    assert parse_index_daily_bars({"output2": "x"}) == []


def test_parse_index_negative_volume_skipped():
    payload = {"output2": [_idx_row("20260602", "8800.0", vol="-5")]}
    assert parse_index_daily_bars(payload) == []


def test_parse_index_zero_volume_kept():
    # zero volume is a valid (no-trade) reading; only negative/non-finite is rejected
    payload = {"output2": [_idx_row("20260602", "8800.0", vol="0")]}
    bars = parse_index_daily_bars(payload)
    assert len(bars) == 1 and bars[0].volume == 0.0


# --------------------------------------------------------------------------- #
# compute_kospi_regime
# --------------------------------------------------------------------------- #

def test_regime_known_values():
    # 21 closes: anchor=100, then 19 bars, latest=130. ma20 = mean(closes[-20:]).
    closes = [100.0] + [110.0] * 19 + [130.0]
    reg = compute_kospi_regime(closes, window=20)
    assert reg is not None
    # ma20 = mean of last 20 = (110*19 + 130)/20 = (2090+130)/20 = 111.0
    assert reg.ma20 == 111.0
    assert reg.price == 130.0
    # return_20d = (130/100 - 1)*100 = 30.0  (anchor = closes[-21] = 100)
    assert reg.return_20d_pct == pytest.approx(30.0)
    assert reg.above_ma20 is True


def test_regime_below_ma20_flag():
    closes = [100.0] * 20 + [90.0]  # latest below the 20-MA of the prior values
    reg = compute_kospi_regime(closes, window=20)
    assert reg is not None
    assert reg.above_ma20 is False


def test_regime_insufficient_bars_none():
    assert compute_kospi_regime([100.0] * 20, window=20) is None  # need window+1=21
    assert compute_kospi_regime([], window=20) is None


def test_regime_non_finite_close_none():
    closes = [100.0] * 20 + [float("nan")]
    assert compute_kospi_regime(closes, window=20) is None


def test_regime_non_positive_anchor_none():
    closes = [0.0] + [110.0] * 20  # anchor (closes[-21]) is 0 -> None
    assert compute_kospi_regime(closes, window=20) is None


def test_regime_small_window():
    # window=2 -> need 3 closes; ma = mean(last 2), anchor = closes[-3]
    reg = compute_kospi_regime([100.0, 120.0, 120.0], window=2)
    assert reg is not None
    assert reg.ma20 == 120.0
    assert reg.return_20d_pct == pytest.approx(20.0)  # (120/100 - 1)*100


def test_regime_return_rounded_v2_parity():
    # V2 rounds index_20d to 2 decimals before `> 1`. raw 1.004% -> 1.00 -> NOT > 1 -> FAIL.
    # 21 closes: anchor=closes[-21]=100, latest=101.004 -> raw 1.004% -> rounds to 1.0.
    reg = compute_kospi_regime([100.0] * 20 + [101.004], window=20)
    assert reg is not None
    assert reg.return_20d_pct == 1.0  # rounded down from 1.004 (V2 parity)
    # and the condition then FAILs the strict `> 1` (price>ma20 but return rounds to exactly 1.0)
    out = KospiTrendOk(ActivationParams()).evaluate(
        _ctx(kospi_price=reg.price, kospi_ma20=reg.ma20, kospi_return_20d_pct=reg.return_20d_pct)
    )
    assert out.value == "fail"


# --------------------------------------------------------------------------- #
# KospiTrendOk condition
# --------------------------------------------------------------------------- #

def _ctx(**signals) -> ActivationContext:
    return ActivationContext(
        symbol="X", candidate_type="EVENT_DRIVEN", tier="large",
        raw_rvol=0.0, signals=dict(signals), activation_required=("kospi_trend_ok",),
    )


def _outcome(**signals):
    return KospiTrendOk(ActivationParams()).evaluate(_ctx(**signals)).value


def test_kospi_trend_pass():
    # price>ma20 AND return>1
    assert _outcome(kospi_price=110.0, kospi_ma20=100.0, kospi_return_20d_pct=2.0) == "pass"


def test_kospi_trend_fail_below_ma():
    assert _outcome(kospi_price=95.0, kospi_ma20=100.0, kospi_return_20d_pct=2.0) == "fail"


def test_kospi_trend_fail_weak_return():
    # above ma20 but return not > 1
    assert _outcome(kospi_price=110.0, kospi_ma20=100.0, kospi_return_20d_pct=0.5) == "fail"


def test_kospi_trend_fail_return_exactly_one():
    # strict >: exactly 1.0 must FAIL (V2 `index_20d > 1`)
    assert _outcome(kospi_price=110.0, kospi_ma20=100.0, kospi_return_20d_pct=1.0) == "fail"


def test_kospi_trend_na_when_signal_absent():
    assert _outcome(kospi_price=110.0, kospi_ma20=100.0) == "na"           # no return
    assert _outcome(kospi_ma20=100.0, kospi_return_20d_pct=2.0) == "na"    # no price
    assert _outcome() == "na"                                             # nothing


def test_kospi_trend_registered_in_defaults():
    from v3_trader.activation.conditions import build_default_conditions
    assert "kospi_trend_ok" in build_default_conditions()
