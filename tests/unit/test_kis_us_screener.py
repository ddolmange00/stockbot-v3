"""kis_us_screener (U3) — params encoding, verbatim-envelope parsing, honest-empty."""
from __future__ import annotations

from us_trade.observe.providers.kis_us_screener import (
    US_PBMN_PATH,
    US_PBMN_TR_ID,
    US_SEARCH_PATH,
    US_SEARCH_TR_ID,
    UsScreenFilters,
    build_search_params,
    fetch_us_screen,
    fetch_us_trade_pbmn,
    parse_pbmn_rows,
    parse_screen_rows,
)


class _StubClient:
    """Duck-typed KisReadOnlyClient.query — official envelope shapes only."""

    def __init__(self, envelope):
        self.envelope = envelope
        self.calls = []

    def query(self, *, tr_id, path, params):
        self.calls.append((tr_id, path, dict(params)))
        if isinstance(self.envelope, Exception):
            raise self.envelope
        return self.envelope


def _row(symb="AAPL", last="200.5", **over):
    base = {
        "symb": symb, "last": last, "rate": "1.25", "tvol": "1000000",
        "avol": "250000", "valx": "3500000000", "rank": "1",
    }
    base.update(over)
    return base


class TestBuildSearchParams:
    def test_unused_filters_emit_empty_triplets(self):
        params = build_search_params("NAS", UsScreenFilters())
        assert params["CO_YN_PRICECUR"] == ""
        assert params["CO_ST_PRICECUR"] == ""
        assert params["CO_YN_RATE"] == ""
        assert params["AUTH"] == "" and params["EXCD"] == "NAS" and params["KEYB"] == ""

    def test_thousands_conversion_for_valx_and_amt(self):
        f = UsScreenFilters(
            min_price_usd=1.0, min_market_cap_usd=300e6, min_turnover_usd=10e6
        )
        params = build_search_params("NYS", f)
        assert params["CO_YN_PRICECUR"] == "1"
        assert params["CO_ST_PRICECUR"] == "1"
        # official units: VALX/AMT in thousands
        assert params["CO_ST_VALX"] == "300000"
        assert params["CO_ST_AMT"] == "10000"
        # open upper ends use the wide sentinel, filter stays enabled
        assert params["CO_YN_VALX"] == "1"
        assert float(params["CO_EN_VALX"]) > 1e8

    def test_price_band_both_ends(self):
        f = UsScreenFilters(min_price_usd=1.0, max_price_usd=50.0)
        params = build_search_params("AMS", f)
        assert params["CO_ST_PRICECUR"] == "1"
        assert params["CO_EN_PRICECUR"] == "50"


class TestParseScreenRows:
    def test_verbatim_row_parses_with_measured_units(self):
        rows = parse_screen_rows("NAS", [_row()])
        assert len(rows) == 1
        r = rows[0]
        assert r.symbol == "AAPL" and r.excd == "NAS"
        assert r.last == 200.5 and r.rate == 1.25
        assert r.turnover_usd == 250000.0          # avol = plain USD (cross-TR measured)
        assert r.market_cap_usd == 3.5e9 * 1_000   # valx = THOUSANDS of USD
        assert r.rank == 1

    def test_rows_without_symbol_or_price_dropped(self):
        rows = parse_screen_rows(
            "NAS",
            [_row(symb=""), _row(last="0"), _row(last="junk"), _row(symb="msft")],
        )
        assert [r.symbol for r in rows] == ["MSFT"]  # upper-cased, others dropped

    def test_non_dict_rows_skipped(self):
        assert parse_screen_rows("NAS", ["garbage", None, 42]) == ()


def _pbmn_row(symb="NVDA", tamt="30965551362", excd="NAS", **over):
    # probe-verbatim shape (2026-07-12 live: rank/symb/name/ename/last/.../tamt/a_tamt)
    base = {
        "rank": "2", "symb": symb, "name": "엔비디아", "ename": "NVIDIA CORP",
        "last": "210.96", "sign": "2", "diff": "8.17", "rate": "+4.03",
        "tvol": "148421001", "tamt": tamt, "a_tamt": tamt, "excd": excd,
        "pask": "211.0", "pbid": "210.9", "rsym": "DNASNVDA", "e_ordyn": "매매가능",
    }
    base.update(over)
    return base


class TestParsePbmnRows:
    def test_verbatim_ranking_row(self):
        rows = parse_pbmn_rows([_pbmn_row()])
        assert len(rows) == 1
        r = rows[0]
        assert r.symbol == "NVDA" and r.excd == "NAS" and r.rank == 2
        assert r.turnover_usd == 30965551362.0  # tamt = plain USD
        assert r.market_cap_usd is None         # ranking TR has no mcap — honest None

    def test_bad_rows_dropped(self):
        rows = parse_pbmn_rows([_pbmn_row(symb=""), _pbmn_row(last="0"), "junk"])
        assert rows == ()


class TestFetchUsTradePbmn:
    def test_normal_page_and_params(self):
        stub = _StubClient({
            "rt_cd": "0",
            "output1": {"crec": "100", "trec": "4616", "nrec": "100"},
            "output2": [_pbmn_row()],
        })
        page = fetch_us_trade_pbmn(stub, "NAS", min_price_usd=1.0)
        assert len(page.rows) == 1 and page.truncated  # ranking = expected top-cut
        tr_id, path, params = stub.calls[0]
        assert tr_id == US_PBMN_TR_ID and path == US_PBMN_PATH
        assert params["NDAY"] == "0" and params["VOL_RANG"] == "0"
        assert params["PRC1"] == "1" and params["PRC2"] == ""

    def test_kis_error_is_honest_empty(self):
        from trade.shared.kis.transport import KisApiError

        stub = _StubClient(KisApiError("KIS http 500"))
        page = fetch_us_trade_pbmn(stub, "NYS")
        assert page.rows == () and page.crec == 0


class TestFetchUsScreen:
    def test_normal_page(self):
        stub = _StubClient(
            {
                "rt_cd": "0",
                "output1": {"zdiv": "4", "stat": "", "crec": "2", "trec": "2", "nrec": "2"},
                "output2": [_row(), _row(symb="NVDA")],
            }
        )
        page = fetch_us_screen(stub, "NAS", UsScreenFilters(min_price_usd=1.0))
        assert len(page.rows) == 2 and not page.truncated
        tr_id, path, params = stub.calls[0]
        assert tr_id == US_SEARCH_TR_ID and path == US_SEARCH_PATH
        assert params["EXCD"] == "NAS"

    def test_truncation_flagged(self):
        stub = _StubClient(
            {
                "rt_cd": "0",
                "output1": {"crec": "100", "trec": "543"},
                "output2": [_row()],
            }
        )
        page = fetch_us_screen(stub, "NAS", UsScreenFilters())
        assert page.truncated and page.crec == 100 and page.trec == 543

    def test_kis_error_is_honest_empty(self):
        from trade.shared.kis.transport import KisApiError

        stub = _StubClient(KisApiError("KIS http 500 msg_cd=EGW00201"))
        page = fetch_us_screen(stub, "NYS", UsScreenFilters())
        assert page.rows == () and page.crec == 0 and page.trec == 0

    def test_malformed_payload_is_honest_empty(self):
        stub = _StubClient({"rt_cd": "0", "output1": "junk", "output2": "junk"})
        page = fetch_us_screen(stub, "AMS", UsScreenFilters())
        assert page.rows == () and not page.truncated
