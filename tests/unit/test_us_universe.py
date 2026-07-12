"""us_universe (U3) — two-axis union/dedupe, turnover-desc cut, funnel surfacing."""
from __future__ import annotations

import pytest

from us_trade.observe.providers.kis_us_screener import (
    US_PBMN_TR_ID,
    US_SEARCH_TR_ID,
)
from us_trade.observe.us_universe import (
    UsUniverseParams,
    build_us_universe,
)


def _envelope(rows, crec=None, trec=None):
    n = len(rows)
    return {
        "rt_cd": "0",
        "output1": {"crec": str(crec if crec is not None else n),
                    "trec": str(trec if trec is not None else n)},
        "output2": rows,
    }


def _screen_row(symb, avol, last="10.0", valx="1000000"):
    return {"symb": symb, "last": last, "rate": "0.5", "tvol": "1000",
            "avol": str(avol), "valx": valx, "rank": "1"}


def _pbmn_row(symb, tamt, excd, last="10.0"):
    return {"rank": "1", "symb": symb, "last": last, "rate": "0.5",
            "tvol": "1000", "tamt": str(tamt), "excd": excd}


class _StubClient:
    """Routes by TR: pbmn (primary axis) vs 조건검색 (filter axis), per EXCD."""

    def __init__(self, pbmn_by_excd, screen_by_excd=None):
        self.pbmn_by_excd = pbmn_by_excd
        self.screen_by_excd = screen_by_excd or {}

    def query(self, *, tr_id, path, params):
        excd = params["EXCD"]
        if tr_id == US_PBMN_TR_ID:
            return self.pbmn_by_excd.get(excd, _envelope([]))
        if tr_id == US_SEARCH_TR_ID:
            return self.screen_by_excd.get(excd, _envelope([]))
        raise AssertionError(f"unexpected TR {tr_id}")


def _params(target=10, min_turnover=0.0):
    return UsUniverseParams(
        min_price_usd=1.0, min_market_cap_usd=0.0, min_turnover_usd=min_turnover,
        target_size=target,
    )


class TestUsUniverseParams:
    @pytest.mark.parametrize(
        "kw",
        [
            {"min_price_usd": 0.0},
            {"min_price_usd": -1.0},
            {"target_size": 0},
            {"min_turnover_usd": -5.0},
        ],
    )
    def test_invalid_params_fail_loud(self, kw):
        base = {"min_price_usd": 1.0, "min_market_cap_usd": 0.0,
                "min_turnover_usd": 0.0, "target_size": 10}
        base.update(kw)
        with pytest.raises(ValueError):
            UsUniverseParams(**base)


class TestBuildUsUniverse:
    def test_pbmn_primary_axis_sorted_by_turnover_desc(self):
        stub = _StubClient({
            "NAS": _envelope([_pbmn_row("AAPL", 900, "NAS"), _pbmn_row("NVDA", 500, "NAS")]),
            "NYS": _envelope([_pbmn_row("KO", 700, "NYS")]),
            "AMS": _envelope([]),
        })
        uni = build_us_universe(stub, _params())
        assert [r.symbol for r in uni.rows] == ["AAPL", "KO", "NVDA"]
        assert uni.per_exchange_counts["pbmn:NAS"] == 2
        assert uni.empty_exchanges == ("AMS",)

    def test_two_axis_dedupe_combines_turnover_authority_and_mcap(self):
        # same symbol on both axes: pbmn wins turnover authority, screen contributes mcap
        stub = _StubClient(
            pbmn_by_excd={"NAS": _envelope([_pbmn_row("NVDA", 30_000, "NAS")]),
                          "NYS": _envelope([]), "AMS": _envelope([])},
            screen_by_excd={"NAS": _envelope([_screen_row("NVDA", 30_000, valx="5000000000")])},
        )
        uni = build_us_universe(stub, _params())
        assert len(uni.rows) == 1
        row = uni.rows[0]
        assert row.turnover_usd == 30_000.0
        assert row.market_cap_usd == 5e9 * 1_000  # valx(천 USD) carried onto the winner

    def test_screen_only_symbol_joins_union(self):
        stub = _StubClient(
            pbmn_by_excd={"NAS": _envelope([_pbmn_row("NVDA", 900, "NAS")]),
                          "NYS": _envelope([]), "AMS": _envelope([])},
            screen_by_excd={"NYS": _envelope([_screen_row("BRKA", 100)])},
        )
        uni = build_us_universe(stub, _params())
        assert [r.symbol for r in uni.rows] == ["NVDA", "BRKA"]

    def test_pbmn_local_turnover_floor(self):
        stub = _StubClient({
            "NAS": _envelope([_pbmn_row("BIG", 1000, "NAS"), _pbmn_row("SMALL", 10, "NAS")]),
            "NYS": _envelope([]), "AMS": _envelope([]),
        })
        uni = build_us_universe(stub, _params(min_turnover=500.0))
        assert [r.symbol for r in uni.rows] == ["BIG"]

    def test_target_cut_after_sort(self):
        rows = [_pbmn_row(f"S{i:03d}", i, "NAS") for i in range(1, 21)]
        stub = _StubClient({"NAS": _envelope(rows), "NYS": _envelope([]), "AMS": _envelope([])})
        uni = build_us_universe(stub, _params(target=5))
        assert [r.symbol for r in uni.rows] == ["S020", "S019", "S018", "S017", "S016"]

    def test_screen_truncation_surfaced(self):
        stub = _StubClient(
            pbmn_by_excd={"NAS": _envelope([_pbmn_row("NVDA", 900, "NAS")]),
                          "NYS": _envelope([]), "AMS": _envelope([])},
            screen_by_excd={"NAS": _envelope([_screen_row("AAPL", 1)], crec=100, trec=1191)},
        )
        uni = build_us_universe(stub, _params())
        assert uni.truncated_exchanges == ("NAS",)

    def test_all_empty_is_honest_empty_universe(self):
        stub = _StubClient({c: _envelope([]) for c in ("NAS", "NYS", "AMS")})
        uni = build_us_universe(stub, _params())
        assert uni.rows == () and set(uni.empty_exchanges) == {"NAS", "NYS", "AMS"}

    def test_fund_etp_excluded_by_default_and_blocked_from_screen_axis(self):
        # SGOV(T-bill ETF)가 저변동 왕관 쓰던 라이브 실측(2026-07-12)의 pin.
        sgov = dict(_pbmn_row("SGOV", 5000, "NAS"),
                    ename="ISHARES 0-3 MONTH TREASURY BOND ETF")
        nvda = dict(_pbmn_row("NVDA", 900, "NAS"), ename="NVIDIA CORP")
        stub = _StubClient(
            pbmn_by_excd={"NAS": _envelope([sgov, nvda]), "NYS": _envelope([]),
                          "AMS": _envelope([])},
            # 조건검색 축(ename 없음)으로 SGOV 재유입 시도 → pbmn에서 펀드 판정된 심볼은 차단
            screen_by_excd={"NAS": _envelope([_screen_row("SGOV", 5000)])},
        )
        uni = build_us_universe(stub, _params())
        assert [r.symbol for r in uni.rows] == ["NVDA"]
        assert uni.funds_excluded == 1

    def test_fund_filter_off_keeps_funds(self):
        sgov = dict(_pbmn_row("SGOV", 5000, "NAS"),
                    ename="ISHARES 0-3 MONTH TREASURY BOND ETF")
        stub = _StubClient({"NAS": _envelope([sgov]), "NYS": _envelope([]),
                            "AMS": _envelope([])})
        params = UsUniverseParams(
            min_price_usd=1.0, min_market_cap_usd=0.0, min_turnover_usd=0.0,
            target_size=10, exclude_funds=False,
        )
        uni = build_us_universe(stub, params)
        assert [r.symbol for r in uni.rows] == ["SGOV"] and uni.funds_excluded == 0

    def test_bank_named_trust_is_not_a_fund(self):
        from us_trade.observe.providers.kis_us_screener import is_probable_fund

        assert not is_probable_fund("NORTHERN TRUST CORP")   # 은행 — 오탐 금지
        assert is_probable_fund("SPDR S&P 500 ETF TRUST")    # 래퍼 토큰(SPDR/ETF)
        assert is_probable_fund("VANGUARD TOTAL STOCK MARKET ETF")
