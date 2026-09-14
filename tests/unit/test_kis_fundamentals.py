"""KIS 펀더 fetch + assemble → Piotroski/SUE 입력 (T6, probe 검증 필드)."""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.kis_fundamentals import (
    FINANCE_ENDPOINTS,
    assemble_snapshot,
    eps_series_annual,
    fetch_fundamentals,
    normalize_kis_financial_periods,
    parse_finance_rows,
    piotroski_inputs,
)
from stockbot.shared.contracts.company_analysis import StatementScope
from stockbot.strategies.signals.fundamentals.piotroski import compute_piotroski_f_score


def _env(rows):
    return {"rt_cd": "0", "output": rows}


def _by_label():
    # mimic the live probe shape: annual (Dec) periods 202512 / 202412.
    return {
        "income-statement": {
            "202512": {"stac_yymm": "202512", "thtr_ntin": "100", "op_prfi": "120",
                       "bsop_prti": "118", "sale_account": "5000", "sale_totl_prfi": "1500"},
            "202412": {"stac_yymm": "202412", "thtr_ntin": "80", "op_prfi": "90",
                       "bsop_prti": "88", "sale_account": "4000", "sale_totl_prfi": "1200"},
        },
        "balance-sheet": {
            "202512": {"stac_yymm": "202512", "total_aset": "10000", "cpfn": "1000"},
            "202412": {"stac_yymm": "202412", "total_aset": "9000", "cpfn": "1000"},
        },
        "profit-ratio": {
            "202512": {"stac_yymm": "202512", "cptl_ntin_rate": "8.0", "sale_totl_rate": "30.0"},
            "202412": {"stac_yymm": "202412", "cptl_ntin_rate": "6.0", "sale_totl_rate": "28.0"},
        },
        "financial-ratio": {
            "202512": {"stac_yymm": "202512", "lblt_rate": "40.0", "eps": "3500"},
            "202412": {"stac_yymm": "202412", "lblt_rate": "50.0", "eps": "2800"},
            "202312": {"stac_yymm": "202312", "lblt_rate": "55.0", "eps": "2600"},
            "202212": {"stac_yymm": "202212", "lblt_rate": "60.0", "eps": "2000"},
        },
        "stability-ratio": {
            "202512": {"stac_yymm": "202512", "crnt_rate": "180.0", "lblt_rate": "40.0"},
            "202412": {"stac_yymm": "202412", "crnt_rate": "150.0", "lblt_rate": "50.0"},
        },
    }


def test_parse_finance_rows_keys_by_period():
    env = _env([{"stac_yymm": "202512", "x": "1"}, {"stac_yymm": "202412", "x": "2"}, {"no": "key"}])
    m = parse_finance_rows(env)
    assert set(m) == {"202512", "202412"}
    assert m["202512"]["x"] == "1"


def test_assemble_snapshot_maps_verified_fields():
    s = assemble_snapshot(_by_label(), "202512")
    assert s.net_income == 100.0
    assert s.operating_profit == 120.0     # op_prfi preferred
    assert s.roa_pct == 8.0
    assert s.debt_ratio == 40.0
    assert s.current_ratio == 180.0
    assert s.capital_stock == 1000.0
    assert s.gross_margin_rate == 30.0
    assert s.sales == 5000.0
    assert s.total_assets == 10000.0


def test_operating_profit_falls_back_to_bsop_prti():
    bl = _by_label()
    bl["income-statement"]["202512"].pop("op_prfi")
    s = assemble_snapshot(bl, "202512")
    assert s.operating_profit == 118.0     # bsop_prti fallback (explicit None check, not 0-falsy)


def test_piotroski_inputs_two_recent_annuals():
    pair = piotroski_inputs(_by_label())
    assert pair is not None
    cur, pri = pair
    assert cur.total_assets == 10000.0 and pri.total_assets == 9000.0
    # end-to-end: the assembled snapshots feed the F-score computation.
    r = compute_piotroski_f_score(cur, pri)
    assert r is not None
    assert r.criteria["roa_increase"] is True       # 8.0 > 6.0
    assert r.criteria["leverage_decrease"] is True   # 40 < 50
    assert r.criteria["current_ratio_increase"] is True  # 180 > 150
    assert r.f_score >= 6


def test_piotroski_inputs_insufficient_periods_none():
    bl = _by_label()
    # leave only one common annual period
    for label, *_ in [("income-statement",), ("balance-sheet",), ("profit-ratio",),
                       ("financial-ratio",), ("stability-ratio",)]:
        bl[label].pop("202412", None)
    assert piotroski_inputs(bl) is None


def test_eps_series_annual_newest_first():
    eps = eps_series_annual(_by_label())
    assert eps == [3500.0, 2800.0, 2600.0, 2000.0]  # 202512, 202412, 202312, 202212


def test_eps_series_stops_at_year_gap():
    # Codex HIGH: a missing year must truncate the series (no 2-yr gap treated as 1-yr surprise).
    bl = _by_label()
    bl["financial-ratio"]["202412"].pop("eps")  # 2024 EPS missing → gap after 2025
    eps = eps_series_annual(bl)
    assert eps == [3500.0]  # only the newest contiguous run (2025), then gap → stop


def test_fetch_fundamentals_via_query_fn():
    bl = _by_label()
    # a fake query_fn returns an envelope per endpoint based on tr_id.
    tr_to_label = {tr: lbl for lbl, tr, _ in FINANCE_ENDPOINTS}

    def query_fn(tr_id, path, params):
        label = tr_to_label[tr_id]
        return {"rt_cd": "0", "output": list(bl[label].values())}

    out = fetch_fundamentals(query_fn, "005930")
    assert set(out) == set(bl)
    assert out["income-statement"]["202512"]["thtr_ntin"] == "100"


def test_fetch_isolates_failing_endpoint():
    def query_fn(tr_id, path, params):
        if tr_id == "FHKST66430100":   # balance-sheet fails
            raise RuntimeError("boom")
        return {"rt_cd": "0", "output": []}

    out = fetch_fundamentals(query_fn, "005930")
    assert out["balance-sheet"] == {}   # failed endpoint → {}, others proceed
    assert "income-statement" in out


def test_to_float_handles_commas_and_blanks():
    bl = {"balance-sheet": {"202512": {"stac_yymm": "202512", "total_aset": "1,234,567", "cpfn": ""}}}
    s = assemble_snapshot(bl, "202512")
    assert s.total_assets == 1234567.0
    assert s.capital_stock is None       # blank → None


def test_normalize_kis_financials_requires_explicit_unit_and_scope_metadata():
    periods = normalize_kis_financial_periods(
        _by_label(),
        currency="KRW",
        unit=1_000_000,
        statement_scope=StatementScope.UNKNOWN,
        source_revision="kis:005930",
    )

    assert [item.period for item in periods] == ["2025FY", "2024FY"]
    latest = periods[0]
    assert latest.currency == "KRW"
    assert latest.unit == 1_000_000
    assert latest.statement_scope is StatementScope.UNKNOWN
    assert latest.revenue == 5000.0
    assert latest.operating_profit == 120.0
    assert latest.net_income == 100.0
    assert latest.total_assets == 10000.0
    assert latest.capital_stock == 1000.0
    assert latest.eps == 3500.0
    assert latest.revenue_yoy_pct == 25.0
    assert latest.operating_profit_yoy_pct == pytest.approx(33.3333333333)
    assert latest.net_income_yoy_pct == 25.0
    assert latest.coverage == pytest.approx(13 / 17)
    assert latest.proxy_fields == ()


def test_normalize_kis_financials_does_not_guess_missing_unit():
    with pytest.raises(ValueError):
        normalize_kis_financial_periods(
            _by_label(),
            currency="KRW",
            unit=0,
            statement_scope=StatementScope.UNKNOWN,
            source_revision="kis:005930",
        )
