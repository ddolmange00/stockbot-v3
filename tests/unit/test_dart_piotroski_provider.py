from __future__ import annotations

from stockbot.markets.kr.sources.dart_piotroski_provider import DartPiotroskiProvider


class _Kis:
    def get_fundamentals(self, symbol):
        return {"income-statement": {symbol: {}}}


def _row(*, year: int, receipt: str, fs_div: str, account_id: str, current: int, prior: int):
    return {
        "rcept_no": receipt,
        "reprt_code": "11011",
        "bsns_year": str(year),
        "corp_code": "00126380",
        "sj_div": fs_div,
        "sj_nm": fs_div,
        "account_id": account_id,
        "account_nm": account_id,
        "account_detail": "-",
        "thstrm_amount": str(current),
        "frmtrm_amount": str(prior),
        "bfefrmtrm_amount": str(prior - 10),
        "ord": "1",
        "currency": "KRW",
    }


def _payload(year: int, receipt: str):
    return {"status": "000", "list": [
        _row(year=year, receipt=receipt, fs_div="IS", account_id="ifrs-full_Revenue", current=500, prior=400),
        _row(year=year, receipt=receipt, fs_div="IS", account_id="dart_OperatingIncomeLoss", current=80, prior=60),
        _row(year=year, receipt=receipt, fs_div="IS", account_id="ifrs-full_ProfitLoss", current=70, prior=50),
        _row(year=year, receipt=receipt, fs_div="BS", account_id="ifrs-full_Assets", current=1000, prior=900),
        _row(year=year, receipt=receipt, fs_div="BS", account_id="ifrs-full_Liabilities", current=300, prior=320),
        _row(year=year, receipt=receipt, fs_div="BS", account_id="ifrs-full_Equity", current=700, prior=580),
        _row(year=year, receipt=receipt, fs_div="BS", account_id="ifrs-full_IssuedCapital", current=100, prior=100),
        _row(year=year, receipt=receipt, fs_div="BS", account_id="ifrs-full_CurrentAssets", current=400, prior=350),
        _row(year=year, receipt=receipt, fs_div="BS", account_id="ifrs-full_CurrentLiabilities", current=200, prior=210),
        _row(year=year, receipt=receipt, fs_div="IS", account_id="ifrs-full_GrossProfit", current=200, prior=150),
        _row(year=year, receipt=receipt, fs_div="CF", account_id="ifrs-full_CashFlowsFromUsedInOperatingActivities", current=90, prior=65),
    ]}


def test_provider_delegates_kis_and_caches_one_pit_safe_dart_bundle(tmp_path):
    calls = []

    def get_bytes(url, params):
        import io
        import zipfile

        out = io.BytesIO()
        with zipfile.ZipFile(out, "w") as zf:
            zf.writestr("CORPCODE.xml", "<result><list><corp_code>00126380</corp_code><stock_code>005930</stock_code></list></result>")
        return out.getvalue()

    def get_json(url, params):
        calls.append(dict(params))
        assert params["fs_div"] == "CFS"
        return _payload(2025, "20260331000123")

    provider = DartPiotroskiProvider(
        _Kis(), api_key="secret", get_bytes=get_bytes, get_json=get_json,
        cache_dir=tmp_path, as_of_yyyymmdd="20260730",
    )

    assert provider.get_fundamentals("005930") == {"income-statement": {"005930": {}}}
    first = provider.get_dart_financial_periods("005930")
    second = provider.get_dart_financial_periods("005930")

    assert [period.fiscal_year for period in first] == [2025, 2024]
    assert first[0].operating_cash_flow == 90.0
    assert second == first
    assert len(calls) == 1


def test_provider_rejects_future_receipt_and_uses_older_filing(tmp_path):
    def get_bytes(url, params):
        import io
        import zipfile

        out = io.BytesIO()
        with zipfile.ZipFile(out, "w") as zf:
            zf.writestr("CORPCODE.xml", "<result><list><corp_code>00126380</corp_code><stock_code>005930</stock_code></list></result>")
        return out.getvalue()

    def get_json(url, params):
        year = int(params["bsns_year"])
        if params["fs_div"] == "OFS":
            return {"status": "013", "message": "no data"}
        if year == 2025:
            return _payload(year, "20260331000123")
        return _payload(2024, "20250331000123")

    provider = DartPiotroskiProvider(
        _Kis(), api_key="secret", get_bytes=get_bytes, get_json=get_json,
        cache_dir=tmp_path, as_of_yyyymmdd="20251231",
    )

    periods = provider.get_dart_financial_periods("005930")

    assert [period.fiscal_year for period in periods] == [2024, 2023]


def test_provider_never_returns_dart_for_unmapped_symbol(tmp_path):
    provider = DartPiotroskiProvider(
        _Kis(), api_key="secret", get_bytes=lambda *_a: b"not-a-zip",
        get_json=lambda *_a: (_ for _ in ()).throw(AssertionError("must not fetch")),
        cache_dir=tmp_path, as_of_yyyymmdd="20260730",
    )

    assert provider.get_dart_financial_periods("999999") == ()
