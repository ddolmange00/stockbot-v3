"""US-1 SEC compact 재무 캐시 — TTM 합성·PIT 접수일·재개 예산 계약(무네트워크·주입 fetch).

합성 companyfacts 는 ``test_sec_edgar_client`` 와 같은 실측 형상(Dec 결산 · 손익 3개월 직접 발행 ·
현금흐름 YTD 누적 · 연간 10-K)을 재현한다. 여기서 검증하는 것은 그 위에 얹힌 TTM 항등식과
"이 재무가 언제부터 공개됐나"(``period_filed``)다.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

import pytest

from stockbot.markets.us.sources.sec_edgar_client import parse_company_facts
from stockbot.markets.us.sources.sec_facts_store import (
    TTM_METHOD_ANNUAL,
    TTM_METHOD_ANNUAL_PLUS_YTD_DIFF,
    UsSecFacts,
    build_us_sec_facts,
    collect_us_sec_facts,
    load_us_sec_facts,
    receipt_path,
    save_us_sec_facts,
)
from stockbot.shared.paths import us_sec_facts_path

_CIK = 320193
_NOW = datetime(2026, 8, 23, 3, 0, tzinfo=UTC)
_REFRESH = "2026-08-23"


def _dur(start, end, val, filed):
    return {"start": start, "end": end, "val": val, "filed": filed, "form": "10-Q"}


def _inst(end, val, filed):
    return {"start": None, "end": end, "val": val, "filed": filed, "form": "10-Q"}


def _facts_payload(*, with_q2_2026: bool = True, with_prior_q2: bool = True) -> dict:
    """Dec 결산 발행사: FY2025 확정 + FY2026 Q1/Q2. 손익 3개월·현금흐름 YTD·연간 10-K."""
    usd, shares = "USD", "shares"
    revenue_rows = [
        _dur("2025-01-01", "2025-03-31", 100.0, "2025-04-30"),
        _dur("2025-04-01", "2025-06-30", 110.0, "2025-07-30"),
        _dur("2025-07-01", "2025-09-30", 120.0, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 460.0, "2026-02-15"),
        _dur("2026-01-01", "2026-03-31", 130.0, "2026-04-30"),
    ]
    net_rows = [
        _dur("2025-01-01", "2025-03-31", 10.0, "2025-04-30"),
        _dur("2025-04-01", "2025-06-30", 11.0, "2025-07-30"),
        _dur("2025-07-01", "2025-09-30", 12.0, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 46.0, "2026-02-15"),
        _dur("2026-01-01", "2026-03-31", 13.0, "2026-04-30"),
    ]
    gross_rows = [
        _dur("2025-01-01", "2025-03-31", 40.0, "2025-04-30"),
        _dur("2025-04-01", "2025-06-30", 44.0, "2025-07-30"),
        _dur("2025-07-01", "2025-09-30", 48.0, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 184.0, "2026-02-15"),
        _dur("2026-01-01", "2026-03-31", 52.0, "2026-04-30"),
    ]
    # 현금흐름은 연초 누적만 발행된다(Q1=3M · Q2=6M) → 형제 차분으로 3개월 정정.
    ocf_rows = [
        _dur("2025-01-01", "2025-03-31", 20.0, "2025-04-30"),
        _dur("2025-01-01", "2025-06-30", 42.0, "2025-07-30"),
        _dur("2025-01-01", "2025-09-30", 65.0, "2025-10-30"),
        _dur("2025-01-01", "2025-12-31", 90.0, "2026-02-15"),
        _dur("2026-01-01", "2026-03-31", 24.0, "2026-04-30"),
    ]
    if not with_prior_q2:  # 전년 동기(FY2025 Q2) 결손 재현 — 차분 불가 → 연간 단독 폴백
        revenue_rows = [r for r in revenue_rows if r["end"] != "2025-06-30"]
        net_rows = [r for r in net_rows if r["end"] != "2025-06-30"]
        gross_rows = [r for r in gross_rows if r["end"] != "2025-06-30"]
    if with_q2_2026:
        revenue_rows.append(_dur("2026-04-01", "2026-06-30", 145.0, "2026-08-05"))
        net_rows.append(_dur("2026-04-01", "2026-06-30", 14.0, "2026-08-05"))
        gross_rows.append(_dur("2026-04-01", "2026-06-30", 58.0, "2026-08-05"))
        ocf_rows.append(_dur("2026-01-01", "2026-06-30", 50.0, "2026-08-05"))
    return {
        "cik": _CIK,
        "entityName": "FIXTURE CORP",
        "facts": {
            "us-gaap": {
                "Revenues": {"units": {usd: revenue_rows}},
                "NetIncomeLoss": {"units": {usd: net_rows}},
                "GrossProfit": {"units": {usd: gross_rows}},
                "NetCashProvidedByUsedInOperatingActivities": {"units": {usd: ocf_rows}},
                "Assets": {"units": {usd: [
                    _inst("2025-12-31", 1000.0, "2026-02-15"),
                    _inst("2026-06-30", 1100.0, "2026-08-05"),
                ]}},
                "StockholdersEquity": {"units": {usd: [
                    _inst("2025-12-31", 400.0, "2026-02-15"),
                    _inst("2026-06-30", 430.0, "2026-08-05"),
                ]}},
                "WeightedAverageNumberOfDilutedSharesOutstanding": {"units": {shares: [
                    _dur("2026-04-01", "2026-06-30", 50.0, "2026-08-05"),
                ]}},
            },
            "dei": {},
        },
    }


def _build(payload: dict) -> UsSecFacts:
    facts = parse_company_facts(payload)
    assert facts is not None
    return build_us_sec_facts("FIX", facts, refresh_date=_REFRESH, fetched_at=_NOW)


# ── TTM 합성 ────────────────────────────────────────────────────────────────────────

def test_ttm_uses_annual_plus_ytd_difference_not_quarter_times_four():
    record = _build(_facts_payload())
    assert record.ttm_method == TTM_METHOD_ANNUAL_PLUS_YTD_DIFF
    # FY2025(460) + 2026 H1(130+145) - 2025 H1(100+110) = 525
    assert record.ttm_revenue == pytest.approx(525.0)
    # 46 + (13+14) - (10+11) = 52
    assert record.ttm_net_income == pytest.approx(52.0)
    # 184 + (52+58) - (40+44) = 210 (매출총이익률 → 매출 역산의 항등 변환)
    assert record.ttm_gross_profit == pytest.approx(210.0, rel=1e-9)
    # OCF 는 YTD 발행 → 3개월 차분 후 합산: 90 + (24+26) - (20+22) = 98
    assert record.ttm_operating_cash_flow == pytest.approx(98.0)
    assert record.newer_quarter_available is False


def test_annual_only_when_no_newer_quarter():
    record = _build(_facts_payload(with_q2_2026=True))
    assert record.ttm_method == TTM_METHOD_ANNUAL_PLUS_YTD_DIFF
    # 새 분기 자체가 없으면(연간이 최신) 연간 단독이고 의심 태그도 붙지 않는다.
    payload = _facts_payload()
    payload["facts"]["us-gaap"]["Revenues"]["units"]["USD"] = [
        row for row in payload["facts"]["us-gaap"]["Revenues"]["units"]["USD"]
        if not row["end"].startswith("2026")
    ]
    payload["facts"]["us-gaap"]["NetIncomeLoss"]["units"]["USD"] = [
        row for row in payload["facts"]["us-gaap"]["NetIncomeLoss"]["units"]["USD"]
        if not row["end"].startswith("2026")
    ]
    annual_only = _build(payload)
    assert annual_only.ttm_method == TTM_METHOD_ANNUAL
    assert annual_only.ttm_revenue == pytest.approx(460.0)
    assert annual_only.newer_quarter_available is False


def test_missing_prior_quarter_falls_back_to_annual_and_flags_staleness():
    """전년 동기 분기가 없으면 차분이 불가 — 연간 단독으로 낮추고 그 사실을 표시한다."""
    record = _build(_facts_payload(with_prior_q2=False))
    assert record.ttm_method == TTM_METHOD_ANNUAL
    assert record.newer_quarter_available is True  # 스크린이 ttm_incomplete 태그를 붙이는 근거
    assert "ttm_ytd_quarters_missing" in record.blank_reasons
    assert record.ttm_revenue == pytest.approx(460.0)


def test_period_filed_binds_to_the_anchor_period_not_the_newest_filing():
    """PIT 바인딩은 **앵커 기간**(2026-06-30)의 접수일이지 회사 전체의 최신 접수일이 아니다."""
    record = _build(_facts_payload())
    assert record.fiscal_period_end == "20260630"
    assert record.period_filed == "2026-08-05"


def _annual_anchor_payload(*, comparative_filed: str | None = None) -> dict:
    """FY2025 가 앵커인 발행사(2026 분기 없음). ``comparative_filed`` = 그 기말 잔액의 재수록 접수일.

    실제 형상: 10-K 재무상태표의 ``2025-12-31`` 잔액은 이듬해 **매 10-Q 의 비교 컬럼**으로 다시
    제출된다. companyfacts 파서는 (start,end) 키마다 ``filed`` 최신 1건만 남기므로, 그 재수록이
    앵커 기말의 instant 접수일을 통째로 밀어올린다.
    """
    payload = _facts_payload(with_q2_2026=False)
    usd = "USD"
    for tag in ("Revenues", "NetIncomeLoss", "GrossProfit",
                "NetCashProvidedByUsedInOperatingActivities"):
        payload["facts"]["us-gaap"][tag]["units"][usd] = [
            row for row in payload["facts"]["us-gaap"][tag]["units"][usd]
            if not row["end"].startswith("2026")
        ]
    payload["facts"]["us-gaap"]["Assets"]["units"][usd] = [
        _inst("2025-12-31", 1000.0, comparative_filed or "2026-02-15"),
    ]
    payload["facts"]["us-gaap"]["StockholdersEquity"]["units"][usd] = [
        _inst("2025-12-31", 400.0, comparative_filed or "2026-02-15"),
    ]
    payload["facts"]["us-gaap"][
        "WeightedAverageNumberOfDilutedSharesOutstanding"
    ]["units"]["shares"] = [_dur("2025-01-01", "2025-12-31", 50.0, "2026-02-15")]
    return payload


def test_comparative_refiling_never_pushes_the_public_date_forward():
    """A2 — 비교표시 재수록이 ``period_filed`` 를 밀어올리면 실적시즌 코호트가 계통 배제된다.

    재현: 앵커(FY2025) 잔액이 2026-04-30 자 10-Q 에 재수록되면 그 기말의 **최신** 접수일은
    2026-04-30 이 된다(구 ``_latest_filed`` 값). 그 값으로 PIT 게이트를 걸면 2026-02-15 에 이미
    공개된 실적이 3~4 월 스크린에서 통째로 버려진다.
    수리: 최초 접수일(2026-02-15)을 쓴다 — 그것이 "언제부터 공개됐나"의 사실이다.
    """
    payload = _annual_anchor_payload(comparative_filed="2026-04-30")
    anchor_filed = {
        row["filed"]
        for tag in payload["facts"]["us-gaap"].values()
        for rows in tag["units"].values()
        for row in rows
        if row["end"] == "2025-12-31"
    }
    # 재현 조건 각인: 같은 기말에 두 접수일이 공존한다(최초 02-15 · 재수록 04-30).
    assert (min(anchor_filed), max(anchor_filed)) == ("2026-02-15", "2026-04-30")

    plain = _build(_annual_anchor_payload())
    refiled = _build(payload)

    assert plain.fiscal_period_end == refiled.fiscal_period_end == "20251231"
    # 재수록이 있어도 공개 시점은 그대로다(구 동작이면 2026-04-30 으로 밀렸다).
    assert refiled.period_filed == "2026-02-15"
    # 재수록 사실 자체는 잔액 as-of 로 남는다(사실을 지우는 수리가 아니다).
    assert refiled.total_equity == pytest.approx(400.0)
    assert refiled.total_equity_asof == "20251231"


def test_comparative_refiling_keeps_the_row_inside_the_screen_pit_gate():
    """소비자 경로까지 관통 확인 — 스크린 PIT 게이트가 그 행을 더 이상 버리지 않는다."""
    from stockbot.strategies.us_core_screen import us_axis_values_from_facts

    refiled = _build(_annual_anchor_payload(comparative_filed="2026-04-30"))
    values, reasons = us_axis_values_from_facts(
        refiled, market_cap_usd=1_000.0, trading_date="2026-03-16",
    )

    assert values["earnings_yield_ttm"] == pytest.approx(0.046)
    assert not any(r.startswith("financials_filed_after_session") for r in reasons)


def test_filed_date_absent_on_every_anchor_fact_stays_unknown():
    """접수일이 전혀 없으면 최소값을 지어내지 않는다 — 빈 문자열 + 사유(모르면 안 쓴다)."""
    payload = _annual_anchor_payload()
    for tag, unit in (
        ("Revenues", "USD"), ("NetIncomeLoss", "USD"), ("GrossProfit", "USD"),
        ("NetCashProvidedByUsedInOperatingActivities", "USD"),
        ("Assets", "USD"), ("StockholdersEquity", "USD"),
        ("WeightedAverageNumberOfDilutedSharesOutstanding", "shares"),
    ):
        for row in payload["facts"]["us-gaap"][tag]["units"][unit]:
            if row["end"] == "2025-12-31":
                row["filed"] = ""
    record = _build(payload)
    assert record.period_filed == ""
    assert "period_filed_unavailable" in record.blank_reasons


def test_balance_axes_carry_their_own_asof():
    record = _build(_facts_payload())
    assert record.total_assets == pytest.approx(1100.0)
    assert record.total_assets_asof == "20260630"
    assert record.total_equity == pytest.approx(430.0)
    assert record.total_equity_asof == "20260630"
    assert record.shares_basis == "SEC_DILUTED_WAVG"


def test_book_shares_prefer_the_outstanding_count_over_the_diluted_average():
    """BPS·시가총액의 분모 = 그 시점 유통 보통주(dei, 자기주식 제외) — 희석 가중평균은 dei 가 없을 때만
    (리드 6e 2026-10-14 G4)."""
    payload = _facts_payload()
    payload["facts"]["dei"] = {
        "EntityCommonStockSharesOutstanding": {"units": {"shares": [
            _inst("2026-07-25", 48.0, "2026-08-05"),
        ]}},
    }
    record = _build(payload)
    assert record.shares_basis == "SEC_COMMON_OUTSTANDING"
    assert record.shares_outstanding == pytest.approx(48.0)


def test_no_annual_period_yields_empty_facts_with_reason():
    payload = _facts_payload()
    for tag in ("Revenues", "NetIncomeLoss", "GrossProfit"):
        payload["facts"]["us-gaap"][tag]["units"]["USD"] = [
            row for row in payload["facts"]["us-gaap"][tag]["units"]["USD"]
            if (row["end"], row["start"]) != ("2025-12-31", "2025-01-01")
        ]
    payload["facts"]["us-gaap"]["NetCashProvidedByUsedInOperatingActivities"][
        "units"
    ]["USD"] = []
    record = _build(payload)
    assert record.ttm_method == ""
    assert record.ttm_revenue is None
    assert "annual_period_unavailable" in record.blank_reasons


# ── 영속 round-trip ─────────────────────────────────────────────────────────────────

def test_round_trip_preserves_every_axis(tmp_path):
    record = _build(_facts_payload())
    save_us_sec_facts(record, observe_dir=tmp_path)
    restored = load_us_sec_facts("FIX", observe_dir=tmp_path)
    assert restored == record


def test_unknown_schema_reads_as_absent_not_empty(tmp_path):
    path = us_sec_facts_path(tmp_path, "FIX")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"schema": "other.v9", "symbol": "FIX"}), encoding="utf-8")
    assert load_us_sec_facts("FIX", observe_dir=tmp_path) is None


# ── 수집 예산·재개 ──────────────────────────────────────────────────────────────────

class _StubClient:
    """SecEdgarClient 대역 — CIK 맵과 companyfacts 를 주입하고 콜을 센다(네트워크 0)."""

    def __init__(self, cik_map: dict[str, int], payload: dict):
        self._map = cik_map
        self._payload = payload
        self.calls: list[int] = []

    def cik_for(self, ticker: str) -> int | None:
        return self._map.get(ticker)

    def fetch_companyfacts(self, cik: int):
        self.calls.append(cik)
        return parse_company_facts(self._payload)


def _universe_file(tmp_path, symbols):
    path = tmp_path / "us_universe_master.json"
    path.write_text(
        json.dumps({"symbols": [{"symbol": s} for s in symbols]}), encoding="utf-8"
    )
    return path


def test_collect_skips_same_day_files_and_counts_missing_cik(tmp_path):
    observe = tmp_path / "observe"
    universe = _universe_file(tmp_path, ["AAA", "BBB", "CCC"])
    client = _StubClient({"AAA": 1, "BBB": 2}, _facts_payload())

    first = collect_us_sec_facts(
        observe_dir=observe, universe_path=universe, cik_map_path=tmp_path / "cik.json",
        refresh_date=_REFRESH, now=_NOW, client=client,
    )
    assert first.universe == 3
    assert first.fetched == 2 and first.written == 2
    assert first.no_cik == 1          # CCC 는 CIK 맵에 없다 — 정직 카운트
    assert first.already_fresh == 0
    assert first.with_earnings == 2 and first.with_equity == 2
    assert first.complete is True

    # 같은 사이클 재실행 = 콜 0(crash-safe 재개의 기반).
    second = collect_us_sec_facts(
        observe_dir=observe, universe_path=universe, cik_map_path=tmp_path / "cik.json",
        refresh_date=_REFRESH, now=_NOW, client=client,
    )
    assert second.already_fresh == 2 and second.fetched == 0
    assert len(client.calls) == 2


def test_collect_resumes_from_where_the_budget_stopped(tmp_path):
    observe = tmp_path / "observe"
    universe = _universe_file(tmp_path, ["AAA", "BBB", "CCC", "DDD"])
    client = _StubClient({s: i for i, s in enumerate(["AAA", "BBB", "CCC", "DDD"], 1)},
                         _facts_payload())

    stopped = collect_us_sec_facts(
        observe_dir=observe, universe_path=universe, cik_map_path=tmp_path / "cik.json",
        refresh_date=_REFRESH, now=_NOW, max_calls=2, client=client,
    )
    assert stopped.fetched == 2 and stopped.budget_stopped == 2
    assert stopped.complete is False  # 미완료 → 호출자가 하루 스탬프를 찍지 않는다

    resumed = collect_us_sec_facts(
        observe_dir=observe, universe_path=universe, cik_map_path=tmp_path / "cik.json",
        refresh_date=_REFRESH, now=_NOW, client=client,
    )
    assert resumed.already_fresh == 2 and resumed.fetched == 2
    assert resumed.complete is True
    assert load_us_sec_facts("DDD", observe_dir=observe) is not None


def test_collect_rejects_unsafe_symbol_names(tmp_path):
    observe = tmp_path / "observe"
    universe = _universe_file(tmp_path, ["AAA", "../ESCAPE", "B/C"])
    client = _StubClient({"AAA": 1}, _facts_payload())
    counts = collect_us_sec_facts(
        observe_dir=observe, universe_path=universe, cik_map_path=tmp_path / "cik.json",
        refresh_date=_REFRESH, now=_NOW, client=client,
    )
    assert counts.invalid_symbol == 2 and counts.fetched == 1


def test_receipt_records_completeness(tmp_path):
    from stockbot.markets.us.sources.sec_facts_store import CollectionCounts, write_receipt

    counts = CollectionCounts(universe=10, fetched=10, written=10)
    path = write_receipt(
        counts, observe_dir=tmp_path, refresh_date=_REFRESH, now=_NOW, elapsed_sec=12.5
    )
    assert path == receipt_path(tmp_path)
    body = json.loads(path.read_text(encoding="utf-8"))
    assert body["refresh_date"] == _REFRESH
    assert body["complete"] is True
    assert body["counts"]["written"] == 10
