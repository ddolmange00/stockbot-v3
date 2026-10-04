"""SU-3 SEC EDGAR 클라이언트 + XBRL 재무 정규화 — 무네트워크(주입 fetch) 계약 검증.

합성 companyfacts 는 실측 형상(2026-08-05 AAPL/MSFT)을 재현한다:
  · 손익·EPS 는 10-Q 가 당분기 3개월을 직접 발행(duration ~90) · 연간은 ~365.
  · 현금흐름은 연초 누적만 발행(Q2=6M·Q3=9M) → 형제 차분으로 3개월 정정.
  · 같은 (start,end) 기간이 여러 filing 에 재수록 → filed 최신 우선 dedup.
  · 태그 이질성(구 Revenues vs 신 RevenueFromContract...) → 기간 단위 폴백 병합.
"""
from __future__ import annotations

import json
from datetime import datetime
from pathlib import Path

import pytest

from stockbot.markets.us.sources import sec_edgar_client as sec_module
from stockbot.markets.us.sources.sec_edgar_client import (
    SecEdgarClient,
    _SecRequestThrottle,
    normalize_sec_capital_observations,
    normalize_sec_financials,
    normalize_sec_financials_counted,
    parse_company_facts,
)

_CIK = 320193
_NOW = datetime(2026, 8, 5, 12, 0)


def test_sec_throttle_state_is_shared_by_independent_instances(tmp_path) -> None:
    """U7-n — 별도 프로세스가 만들어도 같은 디스크 슬롯의 마지막 요청을 이어받는다."""
    lock_path = tmp_path / "sec-rate.lock"
    state_path = tmp_path / "sec-rate.json"
    current = [100.0]
    slept: list[float] = []

    def clock() -> float:
        return current[0]

    def sleeper(seconds: float) -> None:
        slept.append(seconds)
        current[0] += seconds

    first = _SecRequestThrottle(
        lock_path, state_path, interval_sec=0.1, clock=clock, sleeper=sleeper
    )
    second = _SecRequestThrottle(
        lock_path, state_path, interval_sec=0.1, clock=clock, sleeper=sleeper
    )
    first.wait()
    second.wait()

    assert slept == pytest.approx([0.1])
    body = json.loads(state_path.read_text(encoding="utf-8"))
    assert body == {
        "schema": "sec_request_throttle.v1",
        "last_request_epoch": pytest.approx(100.1),
    }


def test_sec_throttle_waits_conservatively_when_shared_state_is_corrupt(tmp_path) -> None:
    lock_path = tmp_path / "sec-rate.lock"
    state_path = tmp_path / "sec-rate.json"
    state_path.write_text("{broken", encoding="utf-8")
    current = [200.0]
    slept: list[float] = []

    def sleeper(seconds: float) -> None:
        slept.append(seconds)
        current[0] += seconds

    throttle = _SecRequestThrottle(
        lock_path,
        state_path,
        interval_sec=0.1,
        clock=lambda: current[0],
        sleeper=sleeper,
    )
    throttle.wait()

    assert slept == pytest.approx([0.1])
    assert json.loads(state_path.read_text(encoding="utf-8"))["last_request_epoch"] == (
        pytest.approx(200.1)
    )


class _FakeSecHttp:
    """Stands in for the keep-alive client: records each GET, answers from ``bodies``."""

    def __init__(self, order: list[str], bodies: dict[str, tuple[int, bytes]]) -> None:
        self.order = order
        self.bodies = bodies

    def get(self, url: str):
        import httpx

        self.order.append(f"get {url}")
        status, body = self.bodies[url]
        return httpx.Response(status, content=body, request=httpx.Request("GET", url))


def _fake_transport(monkeypatch, bodies: dict[str, tuple[int, bytes]]) -> list[str]:
    order: list[str] = []
    monkeypatch.setattr(sec_module._SEC_REQUEST_THROTTLE, "wait", lambda: order.append("wait"))
    monkeypatch.setattr(sec_module, "_sec_http", lambda: _FakeSecHttp(order, bodies))
    monkeypatch.setattr(sec_module, "_ARCHIVE_CACHE", sec_module.OrderedDict())
    return order


def test_sec_transport_acquires_the_shared_slot_before_network(monkeypatch) -> None:
    order = _fake_transport(monkeypatch, {"https://data.sec.gov/test": (200, b"{}")})

    assert sec_module.fetch_sec_document("https://data.sec.gov/test") == b"{}"
    assert order == ["wait", "get https://data.sec.gov/test"]


def test_sec_transport_keeps_urllib_failure_types(monkeypatch) -> None:
    """Callers record the exception type of a failed document (e.g. a research component's
    "provider failed (HTTPError)"); the keep-alive transport must raise the same types."""
    import urllib.error

    url = "https://www.sec.gov/Archives/edgar/data/1/000000000126000001/missing.htm"
    order = _fake_transport(monkeypatch, {url: (404, b"")})

    with pytest.raises(urllib.error.HTTPError) as caught:
        sec_module.fetch_sec_document(url)
    assert caught.value.code == 404
    # A failure is never remembered: asking again goes back to SEC.
    with pytest.raises(urllib.error.HTTPError):
        sec_module.fetch_sec_document(url)
    assert order.count(f"get {url}") == 2


def test_sec_archive_document_is_fetched_once_per_process(monkeypatch) -> None:
    archive = "https://www.sec.gov/Archives/edgar/data/1/000000000126000001/doc.htm"
    api = "https://data.sec.gov/submissions/CIK0000000001.json"
    order = _fake_transport(monkeypatch, {archive: (200, b"<html/>"), api: (200, b"{}")})

    assert sec_module.fetch_sec_document(archive) == b"<html/>"
    assert sec_module.fetch_sec_document(archive) == b"<html/>"
    sec_module.fetch_sec_document(api)
    sec_module.fetch_sec_document(api)

    # Archives are immutable (one request); the submissions API changes and is always asked.
    assert order.count(f"get {archive}") == 1
    assert order.count(f"get {api}") == 2


def test_filing_documents_persist_across_processes_and_nothing_else_does(monkeypatch, tmp_path) -> None:
    """A file of one filing folder is read from the persistent cache by a later process; a failure,
    a mutable Archives path and the data.sec.gov API are never stored."""
    import sqlite3
    import urllib.error

    doc = "https://www.sec.gov/Archives/edgar/data/2488/000000248826000121/q22026991.htm"
    index = "https://www.sec.gov/Archives/edgar/data/2488/000000248826000121/0000002488-26-000121-index.html"
    listing = "https://www.sec.gov/Archives/edgar/data/2488/"
    missing = "https://www.sec.gov/Archives/edgar/data/2488/000000248826000121/gone.htm"
    api = "https://data.sec.gov/submissions/CIK0000002488.json"
    body = b"<html>" + b"press release " * 500 + b"</html>"
    bodies = {doc: (200, body), index: (200, b"<table/>"), listing: (200, b"<dir/>"),
              missing: (404, b""), api: (200, b"{}")}
    path = tmp_path / "observe" / "sec_documents.sqlite3"
    monkeypatch.setattr(sec_module, "_DOCUMENT_CACHE", None)
    try:
        order = _fake_transport(monkeypatch, bodies)
        sec_module.configure_document_cache(path)
        for url in (doc, index, listing, api):
            sec_module.fetch_sec_document(url)
        with pytest.raises(urllib.error.HTTPError):
            sec_module.fetch_sec_document(missing)

        # "another process": empty memory, a fresh cache handle on the same file
        order = _fake_transport(monkeypatch, bodies)
        sec_module.configure_document_cache(None)
        cache = sec_module.configure_document_cache(path)
        assert sec_module.fetch_sec_document(doc) == body
        assert sec_module.fetch_sec_document(index) == b"<table/>"
        sec_module.fetch_sec_document(listing)
        sec_module.fetch_sec_document(api)
        with pytest.raises(urllib.error.HTTPError):
            sec_module.fetch_sec_document(missing)
        assert f"get {doc}" not in order and f"get {index}" not in order
        assert order.count(f"get {listing}") == 1 and order.count(f"get {api}") == 1
        assert order.count(f"get {missing}") == 1
        assert (cache.stats.hits, cache.stats.stored) == (2, 0)
        summary = cache.summary()
        assert summary["rows"] == 2 and summary["raw_bytes"] == len(body) + len(b"<table/>")
        assert summary["stored_bytes"] < summary["raw_bytes"]  # compressed

        # a row that no longer matches its digest is dropped and fetched again
        conn = sqlite3.connect(path, isolation_level=None)
        conn.execute("UPDATE documents SET body = ? WHERE url = ?", (b"garbage", doc))
        conn.close()
        order = _fake_transport(monkeypatch, bodies)
        assert sec_module.fetch_sec_document(doc) == body
        assert order.count(f"get {doc}") == 1
    finally:
        sec_module.configure_document_cache(None)


def _dur(start, end, val, filed):
    return {"start": start, "end": end, "val": val, "filed": filed, "form": "10-Q"}


def _inst(end, val, filed):
    return {"start": None, "end": end, "val": val, "filed": filed, "form": "10-Q"}


def _concept(unit, rows):
    return {"units": {unit: rows}}


def _facts_payload() -> dict:
    """Dec 결산 합성 발행사 — FY2024·FY2025 분기(Q1~Q3)+연간, 태그 이질성·YTD 현금흐름·정정 포함."""
    usd = "USD"
    eps_unit = "USD/shares"

    # 매출: FY2024 = 구 태그 Revenues · FY2025 = 신 태그(폴백 병합 검증).
    revenues_old = _concept(usd, [
        _dur("2024-01-01", "2024-03-31", 100e9, "2024-04-30"),
        _dur("2024-04-01", "2024-06-30", 110e9, "2024-07-30"),
        _dur("2024-07-01", "2024-09-30", 120e9, "2024-10-30"),
        _dur("2024-01-01", "2024-12-31", 460e9, "2025-02-15"),
    ])
    revenue_new = _concept(usd, [
        # FY2025 Q1 정정: 잘못된 값(older filed) + 올바른 값(newer filed) → 최신 우선.
        _dur("2025-01-01", "2025-03-31", 999e9, "2025-04-01"),
        _dur("2025-01-01", "2025-03-31", 130e9, "2025-04-30"),
        _dur("2025-04-01", "2025-06-30", 140e9, "2025-07-30"),
        _dur("2025-07-01", "2025-09-30", 150e9, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 600e9, "2026-02-15"),
    ])
    net_income = _concept(usd, [
        _dur("2024-01-01", "2024-03-31", 20e9, "2024-04-30"),
        _dur("2024-04-01", "2024-06-30", 22e9, "2024-07-30"),
        _dur("2024-07-01", "2024-09-30", 24e9, "2024-10-30"),
        _dur("2024-01-01", "2024-12-31", 90e9, "2025-02-15"),
        _dur("2025-01-01", "2025-03-31", 26e9, "2025-04-30"),
        _dur("2025-04-01", "2025-06-30", 28e9, "2025-07-30"),
        _dur("2025-07-01", "2025-09-30", 30e9, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 120e9, "2026-02-15"),
    ])
    operating_income = _concept(usd, [
        _dur("2024-01-01", "2024-12-31", 100e9, "2025-02-15"),
        _dur("2025-01-01", "2025-03-31", 30e9, "2025-04-30"),
        _dur("2025-04-01", "2025-06-30", 32e9, "2025-07-30"),
        _dur("2025-07-01", "2025-09-30", 34e9, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 135e9, "2026-02-15"),
    ])
    gross_profit = _concept(usd, [
        _dur("2025-01-01", "2025-03-31", 60e9, "2025-04-30"),
        _dur("2025-01-01", "2025-12-31", 270e9, "2026-02-15"),
    ])
    eps = _concept(eps_unit, [
        _dur("2024-01-01", "2024-12-31", 5.0, "2025-02-15"),
        _dur("2025-01-01", "2025-03-31", 1.5, "2025-04-30"),
        _dur("2025-01-01", "2025-12-31", 6.5, "2026-02-15"),
    ])
    # 영업현금흐름: **연초 누적만** — Q1=3M · Q2=6M · Q3=9M · 연간=12M.
    ocf = _concept(usd, [
        _dur("2025-01-01", "2025-03-31", 30e9, "2025-04-30"),
        _dur("2025-01-01", "2025-06-30", 65e9, "2025-07-30"),
        _dur("2025-01-01", "2025-09-30", 100e9, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 150e9, "2026-02-15"),
        _dur("2024-01-01", "2024-12-31", 140e9, "2025-02-15"),
    ])
    capex = _concept(usd, [
        _dur("2025-01-01", "2025-12-31", 20e9, "2026-02-15"),
    ])
    assets = _concept(usd, [
        _inst("2023-12-31", 950e9, "2024-04-30"),
        _inst("2024-12-31", 1000e9, "2025-02-15"),
        _inst("2025-03-31", 1050e9, "2025-04-30"),
        _inst("2025-06-30", 1060e9, "2025-07-30"),
        _inst("2025-09-30", 1080e9, "2025-10-30"),
        _inst("2025-12-31", 1100e9, "2026-02-15"),
    ])
    equity = _concept(usd, [
        _inst("2024-12-31", 500e9, "2025-02-15"),
        _inst("2025-12-31", 560e9, "2026-02-15"),
        _inst("2025-03-31", 510e9, "2025-04-30"),
    ])
    liabilities = _concept(usd, [
        _inst("2024-12-31", 500e9, "2025-02-15"),
        _inst("2025-12-31", 540e9, "2026-02-15"),
    ])
    current_assets = _concept(usd, [_inst("2025-12-31", 300e9, "2026-02-15")])
    current_liabilities = _concept(usd, [_inst("2025-12-31", 200e9, "2026-02-15")])
    cash = _concept(usd, [_inst("2025-12-31", 60e9, "2026-02-15")])
    long_debt = _concept(usd, [_inst("2025-12-31", 90e9, "2026-02-15")])

    return {
        "cik": _CIK,
        "entityName": "Synthetic Inc.",
        "facts": {
            "us-gaap": {
                "Revenues": revenues_old,
                "RevenueFromContractWithCustomerExcludingAssessedTax": revenue_new,
                "NetIncomeLoss": net_income,
                "OperatingIncomeLoss": operating_income,
                "GrossProfit": gross_profit,
                "EarningsPerShareDiluted": eps,
                "NetCashProvidedByUsedInOperatingActivities": ocf,
                "PaymentsToAcquirePropertyPlantAndEquipment": capex,
                "Assets": assets,
                "StockholdersEquity": equity,
                "Liabilities": liabilities,
                "AssetsCurrent": current_assets,
                "LiabilitiesCurrent": current_liabilities,
                "CashAndCashEquivalentsAtCarryingValue": cash,
                "LongTermDebtNoncurrent": long_debt,
            },
            "dei": {},
        },
    }


def _fetch(url: str):
    if url.endswith("company_tickers.json"):
        return {"0": {"cik_str": _CIK, "ticker": "AAPL", "title": "Apple Inc."}}
    if "companyfacts" in url:
        return _facts_payload()
    raise AssertionError(f"unexpected url {url}")


def _periods():
    facts = parse_company_facts(_facts_payload())
    assert facts is not None
    return {(p.period_type, p.fiscal_year, p.fiscal_quarter): p for p in
            normalize_sec_financials(facts)}


def test_sec_capital_observations_keep_actual_repurchase_and_proxy_semantics() -> None:
    payload = _facts_payload()
    concepts = payload["facts"]["us-gaap"]
    concepts["PaymentsForRepurchaseOfCommonStock"] = _concept("USD", [
        {**_dur("2026-01-01", "2026-03-31", 23e9, "2026-04-30"),
         "accn": "0000320193-26-000050"},
    ])
    concepts["StockRepurchasedAndRetiredDuringPeriodShares"] = _concept("shares", [
        {**_dur("2026-01-01", "2026-03-31", 95e6, "2026-04-30"),
         "accn": "0000320193-26-000050"},
    ])
    concepts["WeightedAverageNumberOfSharesOutstandingBasic"] = _concept("shares", [
        {**_dur("2026-01-01", "2026-03-31", 14.9e9, "2026-04-30"),
         "accn": "0000320193-26-000050"},
    ])
    concepts["WeightedAverageNumberOfDilutedSharesOutstanding"] = _concept("shares", [
        {**_dur("2026-01-01", "2026-03-31", 14.95e9, "2026-04-30"),
         "accn": "0000320193-26-000050"},
    ])
    facts = parse_company_facts(payload)
    assert facts is not None

    repurchases, dilution = normalize_sec_capital_observations(facts)

    assert repurchases[0].amount == 23e9 and repurchases[0].shares == 95e6
    assert repurchases[0].currency == "USD"
    assert dilution[0].incremental_dilutive_shares == 50e6
    assert dilution[0].dilution_pct == pytest.approx(50e6 / 14.9e9 * 100)
    assert dilution[0].accession_number == "0000320193-26-000050"


def test_sec_capital_observations_are_newest_filing_first_after_comparatives() -> None:
    payload = _facts_payload()
    concepts = payload["facts"]["us-gaap"]
    concepts["PaymentsForRepurchaseOfCommonStock"] = _concept("USD", [
        {**_dur("2026-01-01", "2026-03-31", 23e9, "2026-04-30"),
         "accn": "new-period"},
        {**_dur("2025-01-01", "2025-03-31", 21e9, "2026-05-01"),
         "accn": "older-comparative-refiled-later"},
    ])
    facts = parse_company_facts(payload)
    assert facts is not None

    repurchases, _ = normalize_sec_capital_observations(facts)

    assert [row.accession_number for row in repurchases] == [
        "older-comparative-refiled-later",
        "new-period",
    ]


def test_a_negative_repurchase_fact_is_not_a_repurchase_and_does_not_break_the_rest() -> None:
    # GWW/BPOP (amount) and ET/CNI/CNO (shares) filed a negative value for these outflow concepts;
    # the contract refused it and the whole governance section was stored as "provider failed".
    payload = _facts_payload()
    concepts = payload["facts"]["us-gaap"]
    concepts["PaymentsForRepurchaseOfCommonStock"] = _concept("USD", [
        {**_dur("2026-01-01", "2026-03-31", -4e6, "2026-04-30"), "accn": "sign-error"},
        {**_dur("2025-10-01", "2025-12-31", 30e6, "2026-02-15"), "accn": "good"},
    ])
    concepts["StockRepurchasedAndRetiredDuringPeriodShares"] = _concept("shares", [
        {**_dur("2026-01-01", "2026-03-31", 2e5, "2026-04-30"), "accn": "sign-error"},
        {**_dur("2025-07-01", "2025-09-30", -1e5, "2025-10-30"), "accn": "negative-shares-only"},
    ])
    facts = parse_company_facts(payload)
    assert facts is not None

    repurchases, _ = normalize_sec_capital_observations(facts)

    rows = {row.accession_number: row for row in repurchases}
    assert rows["sign-error"].amount is None and rows["sign-error"].shares == 2e5
    assert rows["good"].amount == 30e6
    assert "negative-shares-only" not in rows


# ── 클라이언트: 티커→CIK 맵 + 캐시 ─────────────────────────────────────────────────

def test_cik_map_resolves_and_caches_to_disk(tmp_path) -> None:
    calls: list[str] = []

    def counting_fetch(url: str):
        calls.append(url)
        return _fetch(url)

    path = tmp_path / "us_cik_map.json"
    client = SecEdgarClient(cik_map_path=path, fetch_fn=counting_fetch, now=_NOW)
    assert client.cik_for("AAPL") == _CIK
    assert path.exists()
    # 같은 날 두 번째 조회는 디스크 캐시 재사용(다운로드 0).
    again = SecEdgarClient(cik_map_path=path, fetch_fn=counting_fetch, now=_NOW)
    assert again.cik_for("aapl") == _CIK  # 소문자 정규화
    assert calls.count("https://www.sec.gov/files/company_tickers.json") == 1


def test_cik_for_normalizes_class_share_dot_to_hyphen(tmp_path) -> None:
    def fetch(url: str):
        if url.endswith("company_tickers.json"):
            return {"0": {"cik_str": 1067983, "ticker": "BRK-A", "title": "BERKSHIRE"}}
        raise AssertionError
    client = SecEdgarClient(cik_map_path=tmp_path / "m.json", fetch_fn=fetch, now=_NOW)
    assert client.cik_for("BRK.A") == 1067983


def test_missing_contact_is_rejected(tmp_path) -> None:
    with pytest.raises(ValueError, match="contact"):
        SecEdgarClient(cik_map_path=tmp_path / "m.json", contact="  ")


def test_fetch_companyfacts_parses_and_dedups_latest_filed(tmp_path) -> None:
    client = SecEdgarClient(cik_map_path=tmp_path / "m.json", fetch_fn=_fetch, now=_NOW)
    facts = client.fetch_companyfacts(_CIK)
    assert facts is not None and facts.entity_name == "Synthetic Inc."
    q1 = facts.us_gaap["RevenueFromContractWithCustomerExcludingAssessedTax"]["USD"]
    # 정정된 FY2025 Q1: (start,end) 중복은 filed 최신(130e9)만 남는다.
    matches = [f for f in q1 if f.start and f.start.isoformat() == "2025-01-01"
               and f.end.isoformat() == "2025-03-31"]
    assert len(matches) == 1 and matches[0].val == 130e9


# ── 정규화: 분기/연간·YoY·비율·통화 ────────────────────────────────────────────────

def test_normalize_produces_annuals_and_quarters_with_usd_consolidated() -> None:
    periods = _periods()
    annuals = [k for k in periods if k[0] == "ANNUAL"]
    quarters = [k for k in periods if k[0] == "QUARTERLY"]
    assert {k[1] for k in annuals} == {2024, 2025}
    # FY2025 Q1~Q3 + FY2024 Q1~Q3 (Q4 는 10-Q 미제출 → 생성하지 않는다).
    assert {(k[1], k[2]) for k in quarters} == {
        (2024, 1), (2024, 2), (2024, 3), (2025, 1), (2025, 2), (2025, 3)
    }
    for period in periods.values():
        assert period.currency == "USD"
        assert period.statement_scope.value == "CONSOLIDATED"
        assert period.unit == 1


def test_annual_values_and_ratios() -> None:
    fy2025 = _periods()[("ANNUAL", 2025, None)]
    assert fy2025.revenue == pytest.approx(600e9)
    assert fy2025.net_income == pytest.approx(120e9)
    assert fy2025.operating_cash_flow == pytest.approx(150e9)
    assert fy2025.eps == pytest.approx(6.5)
    # 매출총이익률 = 270/600 = 45%.
    assert fy2025.gross_margin_pct == pytest.approx(45.0)
    # FCF = OCF - capex = 150 - 20 = 130.
    assert fy2025.free_cash_flow == pytest.approx(130e9)
    # ROA = NI / 평균자산 = 120 / ((1100+1000)/2) = 120/1050 ≈ 11.43%.
    assert fy2025.roa_pct == pytest.approx(120e9 / 1050e9 * 100)
    # 부채비율 = 540/560, 유동비율 = 300/200.
    assert fy2025.debt_ratio_pct == pytest.approx(540 / 560 * 100)
    assert fy2025.current_ratio_pct == pytest.approx(150.0)
    # 매출 YoY = (600-460)/460.
    assert fy2025.revenue_yoy_pct == pytest.approx((600 - 460) / 460 * 100)
    assert fy2025.income_basis == "ANNUAL" and fy2025.cash_flow_basis == "ANNUAL"


def test_quarterly_income_is_three_month_and_yoy_vs_prior_year_quarter() -> None:
    q2 = _periods()[("QUARTERLY", 2025, 2)]
    # 손익은 당분기 3개월 직접 값.
    assert q2.revenue == pytest.approx(140e9)
    assert q2.income_basis == "QUARTER_3M"
    # 매출 YoY = FY2025 Q2 vs FY2024 Q2 = (140-110)/110.
    assert q2.revenue_yoy_pct == pytest.approx((140 - 110) / 110 * 100)


def test_cash_flow_ytd_cumulative_differenced_to_three_month() -> None:
    periods = _periods()
    # Q1 누적 = 3개월(30). Q2 3개월 = 65-30 = 35. Q3 3개월 = 100-65 = 35.
    assert periods[("QUARTERLY", 2025, 1)].operating_cash_flow == pytest.approx(30e9)
    q2 = periods[("QUARTERLY", 2025, 2)]
    q3 = periods[("QUARTERLY", 2025, 3)]
    assert q2.operating_cash_flow == pytest.approx(35e9)
    assert q3.operating_cash_flow == pytest.approx(35e9)
    assert q2.cash_flow_basis == "QUARTER_3M" and q3.cash_flow_basis == "QUARTER_3M"


def test_tag_heterogeneity_merges_old_and_new_revenue_tags() -> None:
    periods = _periods()
    # 구 태그(Revenues)만 있는 FY2024 · 신 태그만 있는 FY2025 둘 다 매출이 채워진다.
    assert periods[("QUARTERLY", 2024, 1)].revenue == pytest.approx(100e9)
    assert periods[("QUARTERLY", 2025, 1)].revenue == pytest.approx(130e9)


def test_empty_facts_yield_no_periods() -> None:
    facts = parse_company_facts({"cik": _CIK, "entityName": "X", "facts": {"us-gaap": {}}})
    assert facts is not None
    assert normalize_sec_financials(facts) == ()


def test_parse_company_facts_rejects_malformed_payload() -> None:
    assert parse_company_facts(None) is None
    assert parse_company_facts({"cik": "not-int", "facts": {}}) is None


def test_zero_padded_string_cik_is_the_same_company() -> None:
    """SEC 가 신규 등록사 일부에 주는 ``"0001699031"`` 꼴(2026-09-27 GRAIL·Gemini 실측) — 버리면 재무가
    Finnhub 폴백으로 떨어져 매출·이익 절대액이 빈다."""
    payload = {**_facts_payload(), "cik": f"{_CIK:010d}"}
    facts = parse_company_facts(payload)
    assert facts is not None and facts.cik == _CIK
    assert normalize_sec_financials(facts)


def test_as_of_keeps_the_value_known_then_and_a_correction_is_a_new_revision() -> None:
    """FY2025 Q1 매출: 04-01 접수 999e9 → 04-30 접수 130e9(정정). 04-15 기준 = 정정 전 값 · 그 뒤 접수는
    없다. 기준 없음 = 정정 값 + 계보 꼬리가 정정 접수일을 말한다."""
    from datetime import date

    before = parse_company_facts(_facts_payload(), filed_before=date(2025, 4, 15))
    assert before is not None
    then = {(p.period_type, p.fiscal_year, p.fiscal_quarter): p for p in normalize_sec_financials(before)}
    assert then[("QUARTERLY", 2025, 1)].revenue == 999e9
    assert ("ANNUAL", 2025, None) not in then  # 2026-02 접수 = 그때 몰랐다
    then_q1 = then[("QUARTERLY", 2025, 1)]
    assert then_q1.source_revision == f"sec:{_CIK}:2025:Q1:filed=2025-04-01:flow_v2={then_q1.flow_receipt.sha256}"
    assert then_q1.flow_receipt.field("revenue")["inputs"][0]["filed"] == "2025-04-01"

    now = _periods()
    q1 = now[("QUARTERLY", 2025, 1)]
    assert q1.revenue == 130e9
    assert q1.source_revision == f"sec:{_CIK}:2025:Q1:filed=2025-04-30:amended=2025-04-30:flow_v2={q1.flow_receipt.sha256}"
    annual = now[("ANNUAL", 2025, None)]
    assert annual.source_revision == f"sec:{_CIK}:2025:FY:filed=2026-02-15:flow_v2={annual.flow_receipt.sha256}"


# ── IFRS filers (20-F/40-F): the same companyfacts payload carries ifrs-full, not us-gaap ─────────
# 2026-10-04: 909 of 5,621 US common stocks had companyfacts "with no normalizable period" in the
# tier-1 analysis; NVS, UBS, ERIC, TAC … are IFRS filers whose payload the parser dropped.

_IFRS_CIK = 1114448


def _fy(year, val, filed, *, start=None):
    return {"start": start or f"{year}-01-01", "end": f"{year}-12-31", "val": val, "accn": f"0001-{year}",
            "fy": year + 1, "fp": "FY", "form": "20-F", "filed": filed, "frame": f"CY{year}"}


def _at(year, val, filed):
    return {"end": f"{year}-12-31", "val": val, "accn": f"0001-{year}", "fy": year + 1, "fp": "FY",
            "form": "20-F", "filed": filed, "frame": f"CY{year}Q4I"}


def _ifrs_payload(*, currency: str = "EUR", convenience_usd: bool = True) -> dict:
    filed = {2023: "2024-02-01", 2024: "2025-02-01", 2025: "2026-02-01"}

    def flows(values):
        return {"units": {currency: [_fy(y, v, filed[y]) for y, v in values.items()]}}

    def instants(values):
        return {"units": {currency: [_at(y, v, filed[y]) for y, v in values.items()]}}

    revenue = flows({2023: 45e9, 2024: 50e9, 2025: 54e9})
    if convenience_usd:  # a one-year convenience translation in another unit (the minority unit)
        revenue["units"]["USD"] = [_fy(2025, 58e9, filed[2025])]
    return {"cik": _IFRS_CIK, "entityName": "Novartis AG", "facts": {
        "dei": {"EntityCommonStockSharesOutstanding": {"units": {"shares": [_at(2025, 2.0e9, filed[2025])]}}},
        "ifrs-full": {
            "Revenue": revenue,
            "ProfitLoss": flows({2023: 9.0e9, 2024: 11.0e9, 2025: 12.5e9}),
            "ProfitLossAttributableToOwnersOfParent": flows({2023: 8.6e9, 2024: 10.8e9, 2025: 12.0e9}),
            "ProfitLossFromOperatingActivities": flows({2023: 10e9, 2024: 13e9, 2025: 15e9}),
            "CashFlowsFromUsedInOperatingActivities": flows({2023: 14e9, 2024: 16e9, 2025: 17e9}),
            "PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities": flows(
                {2023: 1.2e9, 2024: 1.3e9, 2025: 1.4e9}),
            "Assets": instants({2023: 100e9, 2024: 105e9, 2025: 110e9}),
            "Liabilities": instants({2023: 55e9, 2024: 57e9, 2025: 60e9}),
            "Equity": instants({2023: 45e9, 2024: 48e9, 2025: 50e9}),
            "EquityAttributableToOwnersOfParent": instants({2023: 44e9, 2024: 47e9, 2025: 49e9}),
            "CurrentAssets": instants({2025: 30e9}),
            "CurrentLiabilities": instants({2025: 25e9}),
            "BasicEarningsLossPerShare": {"units": {f"{currency}/shares": [_fy(2025, 6.1, filed[2025])]}},
        },
    }}


def test_an_ifrs_filer_has_no_period_unless_ifrs_is_asked_for() -> None:
    facts = parse_company_facts(_ifrs_payload())
    assert facts is not None and facts.us_gaap == {} and "Revenue" in facts.ifrs_full
    assert normalize_sec_financials(facts) == ()  # the runner's compact facts path is unchanged


def test_ifrs_periods_are_in_the_reporting_currency_without_eps() -> None:
    from stockbot.shared.contracts.company_analysis import FinancialPeriod

    facts = parse_company_facts(_ifrs_payload())
    periods = {p.fiscal_year: p for p in normalize_sec_financials(facts, include_ifrs=True)}
    assert sorted(periods) == [2023, 2024, 2025] and all(p.period_type == "ANNUAL" for p in periods.values())
    latest = periods[2025]
    assert latest.currency == "EUR" and latest.unit == 1  # the books' unit, never converted
    assert latest.revenue == 54e9                           # not the USD convenience figure
    assert latest.net_income == 12.0e9                      # owners of the parent, as us-gaap NetIncomeLoss
    assert latest.total_equity == 49e9 and latest.total_assets == 110e9
    assert latest.operating_profit == 15e9
    assert latest.free_cash_flow == 17e9 - 1.4e9
    assert latest.current_ratio_pct == pytest.approx(30 / 25 * 100)
    assert latest.revenue_yoy_pct == pytest.approx((54 - 50) / 50 * 100)
    # EPS is per ordinary share; the listed ADS ratio is not in companyfacts, so it is not mapped.
    assert latest.eps is None
    assert latest.flow_receipt.field("eps")["reason"] == "INPUT_MISSING"
    assert latest.flow_receipt.field("revenue")["inputs"][0]["taxonomy"] == "ifrs-full"
    assert latest.source_revision.startswith(f"sec:{_IFRS_CIK}:2025:FY:filed=2026-02-01")
    assert FinancialPeriod.from_dict(latest.to_dict()) == latest  # the receipt contract accepts it


def test_a_us_gaap_filer_keeps_its_us_gaap_periods_when_ifrs_is_allowed() -> None:
    usd = _facts_payload()
    usd["facts"]["ifrs-full"] = _ifrs_payload()["facts"]["ifrs-full"]
    facts = parse_company_facts(usd)
    plain = normalize_sec_financials(parse_company_facts(_facts_payload()))
    assert normalize_sec_financials(facts, include_ifrs=True) == plain
    assert all(p.currency == "USD" for p in plain)


def test_two_currencies_reported_equally_are_not_guessed() -> None:
    payload = _ifrs_payload(convenience_usd=False)
    usd_twin = {k: {"units": {"USD": v["units"]["EUR"]}} for k, v in payload["facts"]["ifrs-full"].items()
                if "EUR" in v["units"]}
    for tag, body in usd_twin.items():
        payload["facts"]["ifrs-full"][tag]["units"].update(body["units"])
    assert normalize_sec_financials(parse_company_facts(payload), include_ifrs=True) == ()


# ── A fiscal year-end change (2026-10-04 US tier-1 run abort) ──────────────────────────────────────
# Aurora Cannabis (CIK 1683541, 40-F, IFRS, CAD) moved its year end from June to March in 2023. Its
# annual facts still end in June five times and in March twice, so the fiscal calendar is anchored on
# June; the new half-year Apr-Sep 2024 ends on a June-calendar Q1 end and was read as a "3-month" Q1
# (182 days) — the flow receipt refused it and the whole US run stopped. The fixture is the real
# companyfacts of those six ifrs-full concepts (CAD rows only, fetched 2026-10-04).

_ACB_FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "sec_companyfacts_ifrs_fye_change_acb.json"


def test_a_year_end_change_keeps_cumulative_facts_out_of_the_wrong_quarter() -> None:
    from stockbot.shared.contracts.company_analysis import FinancialPeriod

    facts = parse_company_facts(json.loads(_ACB_FIXTURE.read_text(encoding="utf-8")))
    periods, skipped = normalize_sec_financials_counted(facts, include_ifrs=True)
    assert normalize_sec_financials(facts, include_ifrs=True) == periods
    # Apr-Sep (6 months, a June-calendar Q1 end) and Apr-Dec (9 months, a Q2 end) of three accounts.
    assert dict(skipped) == {"YTD_END_CONTRADICTS_FISCAL_CALENDAR": 6}
    for period in periods:
        receipt = period.flow_receipt.to_dict()
        for row in (*receipt["fields"].values(), *receipt["prior_year_fields"].values()):
            assert row["end"] not in ("2024-09-30", "2024-12-31")  # never coerced into a period
        assert FinancialPeriod.from_dict(period.to_dict()) == period
    by_name = {p.period: p for p in periods}
    assert sorted(by_name) == ["2022 3Q", "2022 FY", "2023 3Q", "2024 FY", "2025 FY"]
    latest = by_name["2025 FY"]  # April 2024 - March 2025, the new calendar's year
    assert latest.currency == "CAD" and latest.revenue == 343_293_000 and latest.net_income == 1_591_000
    assert latest.flow_receipt.field("revenue")["start"] == "2024-04-01"
    assert latest.revenue_yoy_pct == pytest.approx((343_293_000 - 269_637_000) / 269_637_000 * 100)
    # The 9-month transition period (Jul 2022 - Mar 2023) is what it says: a cumulative year-to-date.
    transition = by_name["2023 3Q"].flow_receipt.field("revenue")
    assert (transition["method"], transition["start"], transition["end"]) == (
        "YTD_UNRESOLVED", "2022-07-01", "2023-03-31")
