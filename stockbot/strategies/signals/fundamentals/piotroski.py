"""Piotroski (2000) F-Score — 회계 품질 9항목 soft 신호 (T6/AB-0004, 펀더멘털 축).

V2 `pipeline/scanners/_kr_fundamentals_lib.compute_piotroski_f_score` 9항목을 포팅하되, **입력을
source-agnostic 타입 snapshot으로 분리**(V2는 raw KIS dict 키를 직접 읽음 → V3는 KIS/DART 어느
소스든 채울 수 있는 FundamentalsSnapshot으로). 데이터 fetch(KIS 펀더 5종 endpoint 또는 DART)는
probe-gated 후속 슬라이스 — 이 모듈은 순수 계산만(rs_rating 패턴).

9 criteria (각 1점, 만점 9, Piotroski 2000 JAR):
  수익성(4): ①NI>0 ②CFO>0[KIS proxy=영업이익] ③ΔROA>0 ④CFO>NI[proxy=영업이익>NI]
  레버리지/유동성/발행(3): ⑤부채비율↓ ⑥유동비율↑ ⑦신주발행 없음[자본금 미증가]
  운영효율(2): ⑧매출총이익률↑ ⑨자산회전율↑(매출/자산총계)

⚠️ **CFO proxy(Codex/V2 명시)**: KIS 펀더 endpoint에 영업현금흐름 직접 없음 → ②④는 영업이익 proxy.
정확 F-Score엔 DART/현금흐름표 필요(snapshot에 cfo 채우면 proxy 미사용). proxy 사용 항목은 결과에 마킹.

⚠️ **V3 규율(catalog §6.7)**: F≥7 **binary gate 금지**(V2 안티패턴). f_score는 **값(0-9)으로 노출**,
soft 태그(decile 가중)는 어댑터가 prior-first로 배선. 이 모듈은 임계 판정 안 함.

순수·외부의존0. 결측 필드 → 해당 criterion False(확인 불가) + components_available로 coverage 표면화.
"""
from __future__ import annotations

import math
from calendar import monthrange
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import date

# 규칙 어휘(판본·항목 이름)는 기반 계층이 소유한다 — 리포트 계약이 코어를 import 하지 않고 같은 값을
# 검증한다. 기존 import 경로(``piotroski.RULE_VERSION``·``CRITERIA``)는 명시 재수출로 유지한다.
from stockbot.shared.contracts.company_analysis import FinancialPeriod
from stockbot.shared.quant.piotroski_rule import CRITERIA as CRITERIA
from stockbot.shared.quant.piotroski_rule import RULE_VERSION as RULE_VERSION


@dataclass(frozen=True)
class ReportedFlow:
    """Original account duration; missing metadata never acquires a guessed period."""
    name: str
    basis: str | None
    start: str | None
    end: str | None
    value: float | None


@dataclass(frozen=True)
class FundamentalsSnapshot:
    """한 회계기간 펀더멘털(소스 무관). 비율은 % 또는 배수(소스 일관성은 채우는 쪽 책임). None=결측.

    cfo가 채워지면 영업현금흐름 직접 사용(proxy 미사용); None이면 operating_profit proxy(KIS 한계).
    """

    net_income: float | None = None          # 당기순이익 (thtr_ntin)
    operating_profit: float | None = None     # 영업이익 — CFO proxy. KIS fill 계약: op_prfi else bsop_prti
    #                                            (Codex/V2 fidelity: 두 키 중 있는 것). 채우는 adapter 책임.
    cfo: float | None = None                   # 영업현금흐름 (DART 등에서 채우면 proxy 대체)
    roa_pct: float | None = None               # 총자본순이익률 ROA (cptl_ntin_rate)
    debt_ratio: float | None = None            # 부채비율 (lblt_rate)
    current_ratio: float | None = None         # 유동비율 (crnt_rate)
    capital_stock: float | None = None         # 자본금 (cpfn) — 신주발행 proxy
    gross_margin_rate: float | None = None     # 매출총이익률 (sale_totl_rate)
    sales: float | None = None                 # 매출액 (sale_account)
    total_assets: float | None = None          # 자산총계 (total_aset)
    reported_flows: tuple[ReportedFlow, ...] | None = None


@dataclass(frozen=True)
class PiotroskiResult:
    f_score: int                        # 0-9 (충족 criterion 수)
    criteria: dict[str, bool]           # 항목별 충족 여부 (결측도 False — missing_criteria로 구분)
    components_available: int           # 평가 가능했던(데이터 있던) criterion 수 — coverage
    missing_criteria: list[str] = field(default_factory=list)  # 데이터 결측으로 미평가된 항목(Codex)
    proxies_used: list[str] = field(default_factory=list)
    component_reasons: dict[str, str] = field(default_factory=dict)
    period_basis: str = "LEGACY_UNVERIFIED_ACCOUNT_PERIODS"
    #  ⚠️ 소비자 주의(Codex): low-coverage f_score는 components_available와 함께 봐야 한다.
    #  3/9(coverage 3)를 normalized 품질로 쓰면 오염 — f_score는 lower-bound로만 해석.


def _f(x: float | None) -> float | None:
    """유한 float만 통과(NaN/inf/None → None)."""
    if x is None or not isinstance(x, (int, float)) or isinstance(x, bool) or not math.isfinite(x):
        return None
    return float(x)


def _cfo_value(s: FundamentalsSnapshot) -> tuple[float | None, bool]:
    """영업현금흐름 값 + proxy 사용 여부. cfo 있으면 직접, 없으면 operating_profit proxy."""
    cfo = _f(s.cfo)
    if s.cfo is not None:
        return cfo, False
    return _f(s.operating_profit), True


def _annual(s: FundamentalsSnapshot, *names: str) -> bool:
    if s.reported_flows is None:
        return True  # Preserve legacy semantics, separately labelled as unverified.
    rows = {row.name: row for row in s.reported_flows}
    if len(rows) != len(s.reported_flows):
        return False
    def valid(row: ReportedFlow) -> bool:
        try:
            return (row.basis == "ANNUAL" and _f(row.value) is not None
                    and date.fromisoformat(row.start) <= date.fromisoformat(row.end)
                    and date.fromisoformat(row.start).isoformat() == row.start
                    and date.fromisoformat(row.end).isoformat() == row.end)
        except (TypeError, ValueError):
            return False
    return all(name in rows and valid(rows[name]) for name in names)


def _same(s: FundamentalsSnapshot, *names: str) -> bool:
    if s.reported_flows is None:
        return True
    if not _annual(s, *names):
        return False
    rows = {row.name: row for row in s.reported_flows}
    return len({(rows[name].start, rows[name].end) for name in names}) == 1


def _year_comparable(current: FundamentalsSnapshot, prior: FundamentalsSnapshot, *names: str) -> bool:
    if current.reported_flows is None and prior.reported_flows is None:
        return True
    if current.reported_flows is None or prior.reported_flows is None or not _same(current, *names) or not _same(prior, *names):
        return False
    cur = {row.name: row for row in current.reported_flows}[names[0]]
    old = {row.name: row for row in prior.reported_flows}[names[0]]
    def previous(text: str) -> str:
        value = date.fromisoformat(text)
        year = value.year - 1
        return value.replace(year=year, day=min(value.day, monthrange(year, value.month)[1])).isoformat()
    try:
        return old.start == previous(cur.start) and old.end == previous(cur.end)
    except (TypeError, ValueError):
        return False


def compute_piotroski_f_score(
    current: FundamentalsSnapshot, prior: FundamentalsSnapshot
) -> PiotroskiResult | None:
    """현재+직전 기간 → F-Score. 평가 가능한 criterion이 0이면 None(데이터 전무, honest).

    각 criterion은 필요한 필드가 모두 있을 때만 평가(없으면 False·미카운트). f_score=충족 수.
    """
    crit: dict[str, bool] = {}
    missing: list[str] = []
    available = 0
    proxies: list[str] = []
    reasons: dict[str, str] = {}

    cfo_cur, cfo_proxy_cur = _cfo_value(current)
    # proxy는 값이 실제로 산출됐을 때만 마킹(operating_profit도 없으면 proxy가 쓰인 게 아님).
    cfo_field = "operating_profit" if cfo_proxy_cur else "operating_cash_flow"

    def _set(name: str, ok: bool | None, *, ready: bool = True, reason: str = "INPUT_MISSING_OR_INVALID") -> None:
        nonlocal available
        if ok is None or not ready:  # 미평가(False로 두되 coverage 미포함 + 사유 보존)
            crit[name] = False
            missing.append(name)
            reasons[name] = reason if not ready else "INPUT_MISSING_OR_INVALID"
            return
        crit[name] = ok
        available += 1

    ni = _f(current.net_income)
    # ① NI > 0
    _set("ni_positive", (ni > 0.0) if ni is not None else None,
         ready=_annual(current, "net_income"), reason="CURRENT_NET_INCOME_NOT_ANNUAL")
    # ② CFO > 0 (proxy=영업이익)
    _set("cfo_positive", (cfo_cur > 0.0) if cfo_cur is not None else None,
         ready=_annual(current, cfo_field), reason="CURRENT_CFO_OR_PROXY_NOT_ANNUAL")
    # ③ ΔROA > 0
    roa, roa_p = _f(current.roa_pct), _f(prior.roa_pct)
    _set("roa_increase", (roa > roa_p) if (roa is not None and roa_p is not None) else None,
         ready=_year_comparable(current, prior, "net_income"), reason="ROA_NET_INCOME_ANNUAL_PERIOD_MISMATCH")
    # ④ CFO > NI (이익 품질; proxy=영업이익>NI)
    _set("cfo_gt_ni", (cfo_cur > ni) if (cfo_cur is not None and ni is not None) else None,
         ready=_same(current, cfo_field, "net_income"), reason="CFO_NET_INCOME_ANNUAL_PERIOD_MISMATCH")
    # ⑤ 부채비율 감소
    lev, lev_p = _f(current.debt_ratio), _f(prior.debt_ratio)
    _set("leverage_decrease", (lev < lev_p) if (lev is not None and lev_p is not None) else None)
    # ⑥ 유동비율 증가
    cr, cr_p = _f(current.current_ratio), _f(prior.current_ratio)
    _set("current_ratio_increase", (cr > cr_p) if (cr is not None and cr_p is not None) else None)
    # ⑦ 신주발행 없음 (자본금 미증가)
    cap, cap_p = _f(current.capital_stock), _f(prior.capital_stock)
    _set("no_new_issuance", (cap <= cap_p) if (cap is not None and cap_p is not None) else None)
    # ⑧ 매출총이익률 증가
    gm, gm_p = _f(current.gross_margin_rate), _f(prior.gross_margin_rate)
    _set("gross_margin_increase", (gm > gm_p) if (gm is not None and gm_p is not None) else None,
         ready=_year_comparable(current, prior, "gross_profit", "revenue"), reason="GROSS_MARGIN_ANNUAL_PERIOD_MISMATCH")
    # ⑨ 자산회전율 증가 (매출/자산총계)
    s_c, a_c = _f(current.sales), _f(current.total_assets)
    s_p, a_p = _f(prior.sales), _f(prior.total_assets)
    turn = _f(s_c / a_c) if (s_c is not None and a_c is not None and a_c > 0) else None
    turn_p = _f(s_p / a_p) if (s_p is not None and a_p is not None and a_p > 0) else None
    _set("asset_turnover_increase", (turn > turn_p) if (turn is not None and turn_p is not None) else None,
         ready=_year_comparable(current, prior, "revenue"), reason="REVENUE_ANNUAL_PERIOD_MISMATCH")

    if cfo_proxy_cur and cfo_cur is not None and any(name not in missing for name in ("cfo_positive", "cfo_gt_ni")):
        proxies.append("cfo_via_operating_profit")

    if available == 0:
        return None  # 데이터 전무 → 판정 불가(honest, 0점 날조 금지)

    f_score = sum(1 for v in crit.values() if v)
    return PiotroskiResult(
        f_score=f_score,
        criteria=crit,
        components_available=available,
        missing_criteria=missing,
        proxies_used=sorted(set(proxies)),
        component_reasons=reasons,
        period_basis=("REPORTED_ACCOUNT_DURATIONS" if current.reported_flows is not None and prior.reported_flows is not None
                      else "PARTIAL_ACCOUNT_DURATIONS" if current.reported_flows is not None or prior.reported_flows is not None
                      else "LEGACY_UNVERIFIED_ACCOUNT_PERIODS"),
    )

# ── DART 입력 게이트·필드 매핑 ──────────────────────────────────────────────────────
# 스캐너 vote(enrich.fundamentals)와 기업분석 리포트(build_company_analysis)가 같은 한 벌을 쓴다.
# 2026-10-03 STR-25 S3: enrich 패키지(수급·분봉·모멘텀 enrichment 를 한꺼번에 여는 __init__)를
# 거치지 않고 분석 경로가 직접 import 하도록 계산 모듈 옆으로 옮겼다. 동작 불변.

# dart_piotroski_gate 가 거절할 때 남기는 사유 코드(기계 코드 — 표면이 문장으로 번역한다).
PIOTROSKI_BLANK_NEEDS_TWO_ANNUAL = "piotroski_requires_two_annual_reports"
PIOTROSKI_BLANK_NEEDS_CONSECUTIVE = "piotroski_requires_consecutive_fiscal_years"
PIOTROSKI_BLANK_NEEDS_SAME_BASIS = "piotroski_requires_same_scope_currency_unit"


def dart_piotroski_gate(
    periods: Sequence[FinancialPeriod],
) -> tuple[tuple[FinancialPeriod, FinancialPeriod] | None, str | None]:
    """연속 2개년·동일 basis 게이트 **한 벌**. 통과하면 (현재, 직전) period 쌍, 아니면 사유 코드.

    스캐너(:func:`dart_piotroski_inputs`)와 리포트 투영이 **같은 이 함수**를 부른다 — 두 곳이
    각자 게이트를 구현하면 한쪽만 느슨해져 서로 다른 F-Score 를 말하게 된다. 사유를 함께 돌려주는
    이유는 표면이 "왜 없는지"를 말할 수 있어야 하기 때문이다(빈칸을 이유 없이 두지 않는다).
    """
    annual = sorted(
        (period for period in periods if period.period_type == "ANNUAL"),
        key=lambda period: period.fiscal_year,
        reverse=True,
    )
    if len(annual) < 2:
        return None, PIOTROSKI_BLANK_NEEDS_TWO_ANNUAL
    current, prior = annual[0], annual[1]
    if current.fiscal_year - prior.fiscal_year != 1:
        return None, PIOTROSKI_BLANK_NEEDS_CONSECUTIVE
    if (
        current.statement_scope is not prior.statement_scope
        or current.statement_scope.value not in {"CONSOLIDATED", "SEPARATE"}
        or current.currency != prior.currency
        or len(current.currency) != 3 or not current.currency.isascii() or not current.currency.isupper() or not current.currency.isalpha()
        or current.currency == "XXX"
        or current.unit != prior.unit
        or current.unit <= 0
    ):
        return None, PIOTROSKI_BLANK_NEEDS_SAME_BASIS
    return (current, prior), None


def piotroski_snapshot_from_period(period: FinancialPeriod) -> FundamentalsSnapshot:
    """DART period → Piotroski 입력 snapshot(필드 매핑 SSOT).

    스캐너 vote 경로와 리포트 투영이 **이 한 매핑**을 공유한다 — 사본을 만들면 한쪽만 필드를
    추가했을 때 두 F-Score 가 조용히 갈라진다.
    """
    return FundamentalsSnapshot(
        net_income=period.net_income,
        operating_profit=period.operating_profit,
        cfo=period.operating_cash_flow,
        roa_pct=period.roa_pct,
        debt_ratio=period.debt_ratio_pct,
        current_ratio=period.current_ratio_pct,
        capital_stock=period.capital_stock,
        gross_margin_rate=period.gross_margin_pct,
        sales=period.revenue,
        total_assets=period.total_assets,
        reported_flows=tuple(ReportedFlow(name, row["basis"], row["start"], row["end"], row["value"])
            for name, row in period.flow_receipt.to_dict()["fields"].items()) if period.flow_receipt is not None else None,
    )
