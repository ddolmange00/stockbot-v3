"""Tiingo 일봉의 US 가격 자릿수(`providers/us/tiingo_daily.py` 모듈 문서 "US 가격 자릿수", 리드 결정 2026-10-06).

값은 lake 에 들어가 있던 실제 Tiingo 행(2026-10-06 실측):

* SPY 2016·QQQ 2017 — 4자리 가격의 float32 를 소수 6자리로 찍은 값(``136.190002`` = float32(136.19)) → 4자리로 되돌린다
* QQQ 2024-09-09 저가 ``449.823428`` · IRD 2013-01-15 의 1달러 미만 5자리 가격 → 봉으로 쓰지 않고 사유를 남긴다
* 4자리 안의 가격은 그대로
"""

from __future__ import annotations

from datetime import date
from decimal import Decimal

from stockbot_io.providers.base import RawPayload
from stockbot_io.providers.us import tiingo_daily as tiingo


def payload(*rows: dict) -> RawPayload:
    return RawPayload(
        endpoint="tiingo/daily",
        params={},
        body={"rows": list(rows)},
        sha256="0" * 64,
        fetched_at_ns=1,
    )


def bar(day: str, o: float, h: float, lo: float, c: float) -> dict:
    return {"date": f"{day}T00:00:00.000Z", "open": o, "high": h, "low": lo, "close": c,
            "volume": 1_000, "splitFactor": 1.0, "divCash": 0.0}  # fmt: skip


def test_a_float32_print_of_a_cent_price_is_decoded_to_four_decimals() -> None:
    # QQQ 2017-07-03 as Tiingo gave it: every price a float32 print of a cent price.
    out = tiingo.normalize(
        "QQQ",
        payload(bar("2017-07-03", 138.270004, 138.429993, 136.100006, 136.190002)),
        [date(2017, 7, 3)],
    )
    assert out.rejected == []
    row = out.rows[date(2017, 7, 3)]
    assert row["price_scale"] <= tiingo.US_PRICE_DECIMALS
    scale = row["price_scale"]
    assert [Decimal(row[k]).scaleb(-scale) for k in ("open", "high", "low", "close")] == [
        Decimal("138.27"), Decimal("138.43"), Decimal("136.10"), Decimal("136.19"),
    ]  # fmt: skip
    assert out.closes[date(2017, 7, 3)] == Decimal("136.19")
    assert out.decoded == [
        f"2017-07-03: open,high,low,close {tiingo.FLOAT32_ENCODING} → 소수 4자리"
    ]


def test_a_value_that_is_no_float32_print_is_refused_not_rounded() -> None:
    days = [date(2024, 9, 9), date(2013, 1, 15)]
    out = tiingo.normalize(
        "X",
        payload(
            bar("2024-09-09", 453.06, 455.46, 449.823428, 454.46),  # QQQ: an odd mid-value
            bar("2013-01-15", 0.34, 0.349, 0.33205, 0.338),  # IRD: a sub-dollar 5-decimal print
        ),
        days,
    )
    assert out.rows == {} and out.decoded == []
    assert len(out.rejected) == 2
    assert "low=449.823428" in out.rejected[0] and "low=0.33205" in out.rejected[1]


def test_prices_within_four_decimals_stand_as_they_are() -> None:
    out = tiingo.normalize(
        "XYZ", payload(bar("2024-09-10", 0.5123, 1.25, 0.5, 1.0001)), [date(2024, 9, 10)]
    )
    assert out.rejected == [] and out.decoded == []
    row = out.rows[date(2024, 9, 10)]
    assert Decimal(row["low"]).scaleb(-row["price_scale"]) == Decimal("0.5")


def test_a_sub_dollar_float32_print_is_not_decoded() -> None:
    # Below $1 a float32 printed at 6 decimals is the 4-decimal price itself (no residual), so a sub-dollar
    # 6-decimal value like AEHL's 0.779899 is never this encoding: refused (and the decode is $1+ only).
    assert tiingo.us_price(Decimal("0.779899")) is None
    assert tiingo.us_price(Decimal("136.190002")) == Decimal("136.1900")
    assert tiingo.us_price(Decimal("54.400000")) == Decimal("54.400000")
