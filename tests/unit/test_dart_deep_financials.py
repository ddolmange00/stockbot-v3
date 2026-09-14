"""SC-3 정본 재무 수집기 — TTM 산식·계정 폴백·point-in-time·콜 예산 잠금(무네트워크).

잠그는 계약:
  · **기간 basis** — 손익(IS/CIS)은 ``thstrm_add_amount``(연초 누적)를, 현금흐름(CF)은
    ``thstrm_amount``(그 자체가 누적)를 쓴다. 실측 근거 = 캐시된 분기보고서 48건 전수
    (``data/observe/dart_analysis_cache``, 2026-08-04). 이 구분이 뒤집히면 TTM 이 3개월치가 된다.
  · **TTM = 당기 누적 + 직전 사업연도 - 전년 동기 누적**. 구성 요소가 하나라도 없으면 값 없음
    (분기 ×4 외삽으로 대체 금지 — 그게 1층의 결함이다).
  · **자산성장은 연간 쌍**(사업보고서의 당기/전기)에서만 나온다 — 분기말 잔액과 전기말을 섞으면
    회사마다 경과 기간이 달라 단위가 섞인다.
  · 지배주주 항목 폴백은 **정의상 같은 값일 때만**(비지배지분 라인 부재 = 소수주주 없음).
  · 접수일이 as-of 이후인 공시는 쓰지 않는다(point-in-time).
  · 콜 예산 소진은 조용한 부분 산출이 아니라 :class:`DeepBudgetExhausted` 다.
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.dart_deep_financials import (
    ACCOUNT_ASSETS,
    ACCOUNT_COST_OF_SALES,
    ACCOUNT_EQUITY,
    ACCOUNT_EQUITY_CONTROLLING,
    ACCOUNT_GROSS_PROFIT,
    ACCOUNT_MINORITY_INTERESTS,
    ACCOUNT_NET_INCOME,
    ACCOUNT_NET_INCOME_CONTROLLING,
    ACCOUNT_OPERATING_CASH_FLOW,
    ACCOUNT_REVENUE,
    DartDeepFinancialCollector,
    DeepBudgetExhausted,
    ReportRequest,
    quarterly_candidates,
)

_CORP = "00126380"
_SYMBOL = "005930"


def _row(
    sj_div: str,
    account_id: str,
    *,
    receipt: str,
    report_code: str,
    year: int,
    current: float | None = None,
    current_add: float | None = None,
    prior: float | None = None,
    prior_quarter: float | None = None,
    prior_add: float | None = None,
) -> dict:
    def text(value: float | None) -> str | None:
        return None if value is None else f"{value:.0f}"

    return {
        "rcept_no": receipt,
        "reprt_code": report_code,
        "bsns_year": str(year),
        "corp_code": _CORP,
        "currency": "KRW",
        "sj_div": sj_div,
        "sj_nm": sj_div,
        "account_id": account_id,
        "account_nm": account_id,
        "account_detail": "-",
        "thstrm_nm": f"제 1 기 {report_code}",
        "thstrm_amount": text(current),
        "thstrm_add_amount": text(current_add),
        "frmtrm_nm": "전기",
        "frmtrm_amount": text(prior),
        "frmtrm_q_nm": "전년동기",
        "frmtrm_q_amount": text(prior_quarter),
        "frmtrm_add_amount": text(prior_add),
        "ord": "1",
    }


def _quarterly_payload(
    *,
    receipt: str = "20260515000001",
    year: int = 2026,
    report_code: str = "11013",
    revenue_ytd: float = 300.0,
    revenue_prior_ytd: float = 200.0,
    gross_ytd: float | None = 120.0,
    gross_prior_ytd: float | None = 80.0,
    cost_ytd: float | None = None,
    cost_prior_ytd: float | None = None,
    net_ytd: float = 60.0,
    net_prior_ytd: float = 40.0,
    controlling_ytd: float | None = 50.0,
    controlling_prior_ytd: float | None = 30.0,
    cfo_ytd: float = 70.0,
    cfo_prior_ytd: float = 45.0,
    assets: float = 1_000.0,
    equity: float = 600.0,
    controlling_equity: float | None = 550.0,
    minority_equity: float | None = None,
) -> dict:
    common = {"receipt": receipt, "report_code": report_code, "year": year}
    rows = [
        _row("IS", ACCOUNT_REVENUE, current=100.0, current_add=revenue_ytd,
             prior_add=revenue_prior_ytd, **common),
        _row("IS", ACCOUNT_NET_INCOME, current=20.0, current_add=net_ytd,
             prior_add=net_prior_ytd, **common),
        _row("CF", ACCOUNT_OPERATING_CASH_FLOW, current=cfo_ytd,
             prior_quarter=cfo_prior_ytd, **common),
        _row("BS", ACCOUNT_ASSETS, current=assets, prior=assets * 0.9, **common),
        _row("BS", ACCOUNT_EQUITY, current=equity, prior=equity * 0.9, **common),
    ]
    if gross_ytd is not None:
        rows.append(
            _row("IS", ACCOUNT_GROSS_PROFIT, current=40.0, current_add=gross_ytd,
                 prior_add=gross_prior_ytd, **common)
        )
    if cost_ytd is not None:
        rows.append(
            _row("IS", ACCOUNT_COST_OF_SALES, current=60.0, current_add=cost_ytd,
                 prior_add=cost_prior_ytd, **common)
        )
    if controlling_ytd is not None:
        rows.append(
            _row("CIS", ACCOUNT_NET_INCOME_CONTROLLING, current=18.0,
                 current_add=controlling_ytd, prior_add=controlling_prior_ytd, **common)
        )
    if controlling_equity is not None:
        rows.append(
            _row("BS", ACCOUNT_EQUITY_CONTROLLING, current=controlling_equity, **common)
        )
    if minority_equity is not None:
        rows.append(
            _row("BS", ACCOUNT_MINORITY_INTERESTS, current=minority_equity, **common)
        )
    return {"status": "000", "message": "정상", "list": rows}


def _annual_payload(
    *,
    receipt: str = "20260320000001",
    year: int = 2025,
    revenue: float = 1_000.0,
    gross: float | None = 400.0,
    net: float = 200.0,
    controlling: float | None = 160.0,
    cfo: float = 250.0,
    assets: float = 900.0,
    prior_assets: float = 750.0,
    equity: float = 560.0,
) -> dict:
    common = {"receipt": receipt, "report_code": "11011", "year": year}
    rows = [
        _row("IS", ACCOUNT_REVENUE, current=revenue, prior=revenue * 0.8, **common),
        _row("IS", ACCOUNT_NET_INCOME, current=net, prior=net * 0.8, **common),
        _row("CF", ACCOUNT_OPERATING_CASH_FLOW, current=cfo, prior=cfo * 0.8, **common),
        _row("BS", ACCOUNT_ASSETS, current=assets, prior=prior_assets, **common),
        _row("BS", ACCOUNT_EQUITY, current=equity, prior=equity * 0.9, **common),
        _row("BS", ACCOUNT_EQUITY_CONTROLLING, current=equity * 0.95, **common),
    ]
    if gross is not None:
        rows.append(_row("IS", ACCOUNT_GROSS_PROFIT, current=gross, prior=gross * 0.8, **common))
    if controlling is not None:
        rows.append(
            _row("CIS", ACCOUNT_NET_INCOME_CONTROLLING, current=controlling,
                 prior=controlling * 0.8, **common)
        )
    return {"status": "000", "message": "정상", "list": rows}


class _Feed:
    """요청 키 → payload. 없는 조합은 DART '조회 데이터 없음'(013)으로 답한다."""

    def __init__(self, payloads: dict[tuple[str, str, str], dict]) -> None:
        self._payloads = payloads
        self.calls: list[tuple[str, str, str]] = []

    def __call__(self, url: str, params: dict[str, str]) -> dict:
        key = (params["bsns_year"], params["reprt_code"], params["fs_div"])
        self.calls.append(key)
        return self._payloads.get(key, {"status": "013", "message": "조회된 데이타가 없습니다."})


def _collector(tmp_path, feed: _Feed, *, as_of: str = "20260803", cap: int = 20):
    return DartDeepFinancialCollector(
        api_key="k", get_json=feed, cache_dir=tmp_path / "dart",
        as_of_yyyymmdd=as_of, call_cap=cap,
    )


def _standard_feed() -> _Feed:
    return _Feed({
        ("2026", "11013", "CFS"): _quarterly_payload(),
        ("2025", "11011", "CFS"): _annual_payload(),
    })


# ══════════════════════════════════════════════════════════════════════════════════════
# TTM 산식
# ══════════════════════════════════════════════════════════════════════════════════════


def test_ttm_uses_cumulative_income_and_cumulative_cash_flow(tmp_path):
    """손익은 누적 컬럼(add), 현금흐름은 당기 컬럼 — 구분이 뒤집히면 TTM 이 3개월치가 된다."""
    feed = _standard_feed()
    facts = _collector(tmp_path, feed).collect(
        _SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3
    )

    assert facts.ttm_revenue == pytest.approx(300.0 + 1_000.0 - 200.0)
    assert facts.ttm_net_income == pytest.approx(60.0 + 200.0 - 40.0)
    assert facts.ttm_net_income_controlling == pytest.approx(50.0 + 160.0 - 30.0)
    assert facts.ttm_gross_profit == pytest.approx(120.0 + 400.0 - 80.0)
    # CF 는 thstrm_amount 가 누적이고 전년 동기는 frmtrm_q_amount 다.
    assert facts.ttm_operating_cash_flow == pytest.approx(70.0 + 250.0 - 45.0)
    assert facts.ttm_method.startswith("YTD(2026 11013, 3M)")
    assert facts.latest_months_accumulated == 3


def test_balance_comes_from_the_latest_report_and_growth_from_the_annual_pair(tmp_path):
    """총자산·지배주주지분 = 최신(분기) 잔액 · 자산성장 = 사업보고서 당기/전기."""
    feed = _standard_feed()
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)

    assert facts.total_assets == pytest.approx(1_000.0)        # 분기말
    assert facts.controlling_equity == pytest.approx(550.0)    # 분기말
    assert facts.annual_total_assets == pytest.approx(900.0)   # FY2025
    assert facts.prior_total_assets == pytest.approx(750.0)    # FY2024
    assert facts.asset_growth == pytest.approx(900.0 / 750.0 - 1.0)


def test_missing_prior_annual_leaves_ttm_empty_instead_of_extrapolating(tmp_path):
    """직전 사업보고서가 없으면 TTM 을 만들지 않는다 — ×4 외삽은 1층 결함의 반복이다."""
    feed = _Feed({("2026", "11013", "CFS"): _quarterly_payload()})
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)

    assert facts.ttm_revenue is None
    assert facts.ttm_net_income_controlling is None
    assert facts.ttm_method == ""
    assert "ttm_prior_annual_missing" in facts.blank_reasons


def test_annual_only_filer_uses_the_annual_figures_as_ttm(tmp_path):
    """최신 보고서가 사업보고서면 그 자체가 12개월이라 TTM = 그 값이다."""
    feed = _Feed({("2025", "11011", "CFS"): _annual_payload()})
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP)

    assert facts.ttm_revenue == pytest.approx(1_000.0)
    assert facts.ttm_net_income_controlling == pytest.approx(160.0)
    assert facts.latest_months_accumulated == 12
    assert "ANNUAL FY2025" in facts.ttm_method


# ══════════════════════════════════════════════════════════════════════════════════════
# 계정 폴백 — 정의상 같은 값일 때만
# ══════════════════════════════════════════════════════════════════════════════════════


def test_gross_profit_falls_back_to_revenue_minus_cost_of_sales(tmp_path):
    feed = _Feed({
        ("2026", "11013", "CFS"): _quarterly_payload(
            gross_ytd=None, gross_prior_ytd=None, cost_ytd=180.0, cost_prior_ytd=120.0
        ),
        ("2025", "11011", "CFS"): _annual_payload(),
    })
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)

    assert facts.ttm_gross_profit == pytest.approx((300.0 - 180.0) + 400.0 - (200.0 - 120.0))
    assert "-" in facts.account_ids["ttm_gross_profit"]  # 산출 근거가 폴백임을 남긴다


def test_controlling_lines_fall_back_only_when_minority_is_structurally_absent(tmp_path):
    """지배주주 라인이 없고 비지배지분도 없으면 전체가 지배주주 몫이다(정의상 동일)."""
    feed = _Feed({
        ("2026", "11013", "CFS"): _quarterly_payload(
            controlling_ytd=None, controlling_prior_ytd=None, controlling_equity=None
        ),
        ("2025", "11011", "CFS"): _annual_payload(controlling=None),
    })
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)

    assert facts.controlling_equity == pytest.approx(600.0)         # 자본총계 그대로
    assert facts.ttm_net_income_controlling == pytest.approx(facts.ttm_net_income)
    assert "no_minority_line" in facts.account_ids["controlling_equity"]
    assert any(r.startswith("controlling_equity_derived") for r in facts.blank_reasons)


def test_controlling_equity_uses_minority_subtraction_when_the_line_exists(tmp_path):
    feed = _Feed({
        ("2026", "11013", "CFS"): _quarterly_payload(
            controlling_equity=None, minority_equity=90.0
        ),
        ("2025", "11011", "CFS"): _annual_payload(),
    })
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)

    assert facts.controlling_equity == pytest.approx(600.0 - 90.0)


def test_controlling_interest_ratio_exposes_minority_leakage(tmp_path):
    facts = _collector(tmp_path, _standard_feed()).collect(
        _SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3
    )
    assert facts.controlling_interest_ratio == pytest.approx(
        facts.ttm_net_income_controlling / facts.ttm_net_income
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# point-in-time · 예산 · 후보 순서
# ══════════════════════════════════════════════════════════════════════════════════════


def test_reports_received_after_the_as_of_date_are_not_used(tmp_path):
    """as-of 이후 접수 공시를 쓰면 과거 순위에 미래 재무가 섞인다(look-ahead)."""
    feed = _Feed({
        ("2026", "11013", "CFS"): _quarterly_payload(receipt="20260901000001"),
        ("2025", "11011", "CFS"): _annual_payload(),
    })
    facts = _collector(tmp_path, feed, as_of="20260803").collect(
        _SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3
    )

    assert facts.latest_report_code == "11011"      # 분기는 미래 접수라 배제되고 연간으로 내려감
    assert facts.ttm_revenue == pytest.approx(1_000.0)


def test_budget_exhaustion_raises_instead_of_silently_returning_empty(tmp_path):
    feed = _standard_feed()
    collector = _collector(tmp_path, feed, cap=1)

    with pytest.raises(DeepBudgetExhausted):
        collector.collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)
    assert collector.calls_used == 1
    assert collector.budget_left == 0


def test_cache_hits_do_not_consume_the_call_budget(tmp_path):
    feed = _standard_feed()
    first = _collector(tmp_path, feed)
    first.collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)
    used = first.calls_used

    second = _collector(tmp_path, feed)
    facts = second.collect(_SYMBOL, _CORP, hint_fiscal_year=2026, hint_months=3)

    assert used > 0
    # 두 번째 실행은 캐시된 보고서를 쓰므로 miss(013) 조회만 남는다.
    assert second.calls_used < used
    assert facts.ttm_revenue == pytest.approx(300.0 + 1_000.0 - 200.0)


def test_quarterly_candidates_probe_the_next_quarter_before_the_hint(tmp_path):
    """마스터 스냅샷 이후 새 분기가 접수됐을 수 있으므로 한 칸 앞을 먼저 본다."""
    candidates = quarterly_candidates(
        as_of_yyyymmdd="20260803", hint_fiscal_year=2026, hint_months=3
    )
    assert candidates[0] == ReportRequest(2026, "11012")   # 다음 분기(반기)
    assert candidates[1] == ReportRequest(2026, "11013")   # 힌트 그대로
    # 1Q 의 직전은 **사업보고서**라 분기 후보에 넣지 않는다 — 연간 조회 경로가 그것을 담당하고,
    # 거기서 잡히면 그 자체가 12개월 실적이라 TTM 이 정확해진다(중복 조회 금지).
    assert all(c.report_code != "11011" for c in candidates)
    assert len(candidates) == 2


def test_quarterly_candidates_without_a_hint_walk_ended_quarters(tmp_path):
    candidates = quarterly_candidates(as_of_yyyymmdd="20260803")
    assert candidates[0] == ReportRequest(2026, "11012")
    assert all(c.report_code != "11011" for c in candidates)


def test_symbol_without_any_report_is_honest_empty_not_zero(tmp_path):
    feed = _Feed({})
    facts = _collector(tmp_path, feed).collect(_SYMBOL, _CORP)

    assert facts.ttm_revenue is None and facts.total_assets is None
    assert "no_dart_report_available" in facts.blank_reasons
