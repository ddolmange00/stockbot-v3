"""KIS 펀더멘털 fetch + assemble → Piotroski/SUE 입력 (T6 데이터경로).

`scripts/probe_kis_fundamentals.py`가 **2026-06-08 paper 실측**한 필드명으로 KIS 재무 5종 endpoint
응답을 `FundamentalsSnapshot`(현재/직전 연간) + eps_series(SUE)로 조립. 필드명 전부 실측 확인(원칙 A,
추정 0). 순수 parser/assembler(query_fn 주입=무네트워크 테스트) + thin live fetch.

검증 필드(probe): income(thtr_ntin·op_prfi·bsop_prti·sale_account·sale_totl_prfi)·balance(total_aset·
cpfn)·profit(cptl_ntin_rate·sale_totl_rate)·financial(lblt_rate·eps)·stability(crnt_rate·lblt_rate).
연간 행은 stac_yymm 이 "12"로 끝남(12월 결산).

⚠️ **계약/한계(Codex)**:
- **as-reported only**: as_of/공시일 가드 없음. live scanner가 "현재 KIS 공개값"만 쓰는 건 OK이나,
  **point-in-time backtest엔 unsafe**(2026-03 공시 전 날짜에 202512 연간치 사용 = look-ahead).
  backtest 소비 전 filing-date 필터를 별도 계약으로 추가해야 함.
- **fail-closed**: piotroski_inputs는 모든 endpoint 공통 연간 period의 교집합을 씀 → 한 endpoint가
  최신 period를 아직 안 냈으면(또는 fetch 실패→{}) 그 period가 빠져 더 과거로 물러남(mixed-year 방지).
- lblt_rate는 financial·stability 둘 다 부채비율(동일 KIS 지표) — financial 우선(둘 다 있으면 같은 값).
"""
from __future__ import annotations

import math
from collections.abc import Callable

from stockbot.shared.contracts.company_analysis import (
    FINANCIAL_METRIC_FIELDS,
    PERIOD_BASIS_ANNUAL,
    FinancialPeriod,
    StatementScope,
)
from stockbot.strategies.signals.fundamentals.piotroski import FundamentalsSnapshot

# (label, TR_ID, endpoint) — probe 검증값(V2 production과 동일)
FINANCE_ENDPOINTS: tuple[tuple[str, str, str], ...] = (
    ("balance-sheet", "FHKST66430100", "/uapi/domestic-stock/v1/finance/balance-sheet"),
    ("income-statement", "FHKST66430200", "/uapi/domestic-stock/v1/finance/income-statement"),
    ("financial-ratio", "FHKST66430300", "/uapi/domestic-stock/v1/finance/financial-ratio"),
    ("profit-ratio", "FHKST66430400", "/uapi/domestic-stock/v1/finance/profit-ratio"),
    ("stability-ratio", "FHKST66430600", "/uapi/domestic-stock/v1/finance/stability-ratio"),
)


def _to_float(v: object) -> float | None:
    """KIS 문자열 값 → float. 콤마 제거·빈/None/비유한 → None."""
    if v is None:
        return None
    try:
        f = float(str(v).replace(",", "").strip())
    except (ValueError, AttributeError):
        return None
    return f if math.isfinite(f) else None


def _pick(*vals: float | None) -> float | None:
    """첫 non-None(0.0 falsy 버그 방지 — explicit None check)."""
    for v in vals:
        if v is not None:
            return v
    return None


def parse_finance_rows(envelope: dict) -> dict[str, dict]:
    """KIS 재무 응답 → {stac_yymm: row}. output/output1 중 list, stac_yymm 있는 행만."""
    rows: list[dict] = []
    for key in ("output", "output1"):
        v = envelope.get(key)
        if isinstance(v, list):
            rows = [r for r in v if isinstance(r, dict) and r.get("stac_yymm")]
            break
    return {str(r["stac_yymm"]): r for r in rows}


def _annual_periods(by_label: dict[str, dict[str, dict]]) -> list[str]:
    """모든 endpoint에 공통 존재하는 연간(Dec) stac_yymm 내림차순(최신 우선)."""
    if not by_label:
        return []
    common: set[str] | None = None
    for label, _, _ in FINANCE_ENDPOINTS:
        keys = {k for k in by_label.get(label, {}) if k.endswith("12")}
        common = keys if common is None else (common & keys)
    return sorted(common or set(), reverse=True)


def assemble_snapshot(by_label: dict[str, dict[str, dict]], yymm: str) -> FundamentalsSnapshot:
    """특정 연간 period의 5종 endpoint 행 → FundamentalsSnapshot(probe 검증 필드 매핑)."""
    inc = by_label.get("income-statement", {}).get(yymm, {})
    bal = by_label.get("balance-sheet", {}).get(yymm, {})
    pro = by_label.get("profit-ratio", {}).get(yymm, {})
    fin = by_label.get("financial-ratio", {}).get(yymm, {})
    sta = by_label.get("stability-ratio", {}).get(yymm, {})
    return FundamentalsSnapshot(
        net_income=_to_float(inc.get("thtr_ntin")),
        operating_profit=_pick(_to_float(inc.get("op_prfi")), _to_float(inc.get("bsop_prti"))),
        roa_pct=_to_float(pro.get("cptl_ntin_rate")),
        debt_ratio=_pick(_to_float(fin.get("lblt_rate")), _to_float(sta.get("lblt_rate"))),
        current_ratio=_to_float(sta.get("crnt_rate")),
        capital_stock=_to_float(bal.get("cpfn")),
        gross_margin_rate=_to_float(pro.get("sale_totl_rate")),
        sales=_to_float(inc.get("sale_account")),
        total_assets=_to_float(bal.get("total_aset")),
    )


def piotroski_inputs(
    by_label: dict[str, dict[str, dict]],
) -> tuple[FundamentalsSnapshot, FundamentalsSnapshot] | None:
    """(현재 연간, 직전 연간) snapshot 쌍. 공통 연간 period < 2 → None(불충분, honest)."""
    periods = _annual_periods(by_label)
    if len(periods) < 2:
        return None
    return assemble_snapshot(by_label, periods[0]), assemble_snapshot(by_label, periods[1])


def eps_series_annual(by_label: dict[str, dict[str, dict]]) -> list[float]:
    """SUE용 동일분기(연간) EPS 시계열 newest-first, **연속 연도만**(Codex HIGH).

    SUE pairwise yoy는 eps[i]·eps[i+1]을 인접연도로 가정 → 결측연도 gap을 그냥 skip하면 2년 gap이
    1년 surprise로 왜곡. 따라서 최신부터 연도가 정확히 1씩 줄어드는 **연속 run만** 반환(gap서 중단).
    """
    fin = by_label.get("financial-ratio", {})
    pairs: list[tuple[int, float]] = []
    for p in sorted((k for k in fin if k.endswith("12")), reverse=True):
        e = _to_float(fin[p].get("eps"))
        if e is None:
            continue
        try:
            yr = int(p[:4])
        except ValueError:
            continue
        pairs.append((yr, e))
    out: list[float] = []
    for i, (yr, e) in enumerate(pairs):
        if i == 0 or pairs[i - 1][0] - yr == 1:   # 인접연도만 이어 붙임
            out.append(e)
        else:
            break                                 # 연도 gap → 중단(왜곡 방지)
    return out


def _yoy(current: float | None, prior: float | None) -> float | None:
    """Return a comparable YoY percent only when the prior base is positive."""
    if current is None or prior is None or prior <= 0:
        return None
    return (current - prior) / prior * 100.0


def normalize_kis_financial_periods(
    by_label: dict[str, dict[str, dict]],
    *,
    currency: str,
    unit: int,
    statement_scope: StatementScope,
    source_revision: str,
) -> tuple[FinancialPeriod, ...]:
    """Normalize verified KIS annual fields without guessing provider metadata.

    KIS response rows used by the scanner do not carry a verified currency/unit or
    consolidated/separate marker.  Callers must therefore supply those values from a
    separately verified provider contract.  Unknown scope is explicit; unit zero or a
    blank currency/revision is rejected instead of silently assuming KRW or raw won.
    """
    if not isinstance(currency, str) or not currency.strip():
        raise ValueError("currency must be explicitly supplied")
    if isinstance(unit, bool) or not isinstance(unit, int) or unit <= 0:
        raise ValueError("unit must be explicitly supplied as a positive integer")
    if not isinstance(statement_scope, StatementScope):
        raise ValueError("statement_scope must be explicitly supplied")
    if not isinstance(source_revision, str) or not source_revision.strip():
        raise ValueError("source_revision must be explicitly supplied")

    periods = _annual_periods(by_label)
    normalized: list[FinancialPeriod] = []
    for index, yymm in enumerate(periods):
        current = assemble_snapshot(by_label, yymm)
        prior = None
        if index + 1 < len(periods):
            prior_yymm = periods[index + 1]
            try:
                adjacent = int(yymm[:4]) - int(prior_yymm[:4]) == 1
            except ValueError:
                adjacent = False
            if adjacent:
                prior = assemble_snapshot(by_label, prior_yymm)
        values = {
            "revenue": current.sales,
            "operating_profit": current.operating_profit,
            "net_income": current.net_income,
            "total_assets": current.total_assets,
            "capital_stock": current.capital_stock,
            "eps": _to_float(by_label.get("financial-ratio", {}).get(yymm, {}).get("eps")),
            "roa_pct": current.roa_pct,
            "debt_ratio_pct": current.debt_ratio,
            "current_ratio_pct": current.current_ratio,
            "gross_margin_pct": current.gross_margin_rate,
            "revenue_yoy_pct": _yoy(current.sales, prior.sales if prior else None),
            "operating_profit_yoy_pct": _yoy(
                current.operating_profit, prior.operating_profit if prior else None
            ),
            "net_income_yoy_pct": _yoy(current.net_income, prior.net_income if prior else None),
        }
        coverage = sum(values.get(name) is not None for name in FINANCIAL_METRIC_FIELDS) / len(
            FINANCIAL_METRIC_FIELDS
        )
        normalized.append(FinancialPeriod(
            period=f"{yymm[:4]}FY",
            period_type="ANNUAL",
            fiscal_year=int(yymm[:4]),
            fiscal_quarter=None,
            statement_scope=statement_scope,
            currency=currency,
            unit=unit,
            source_revision=f"{source_revision}:{yymm}",
            coverage=coverage,
            proxy_fields=(),
            # KIS 재무는 연간 cadence 라 손익·현금흐름 모두 사업연도 12개월이다(SC-4 basis 각인).
            income_basis=PERIOD_BASIS_ANNUAL,
            cash_flow_basis=PERIOD_BASIS_ANNUAL,
            **values,
        ))
    return tuple(normalized)


class KisFundamentalsProvider:
    """라이브 KIS 재무 provider(FundamentalsProvider 구현). KIS 재무는 연간 cadence(intra-day 불변)
    → **scan 1회 per-symbol 캐시**로 중복 fetch 회피(5콜/종목). fail-soft(soft 태그라 per-symbol None).

    client = engine/shared/kis KisReadOnlyClient(quote 키, 계좌·주문 무관). query 덕타이핑(import 불요)."""

    name = "kis_fundamentals"
    capabilities = frozenset({"fundamentals"})

    def __init__(self, client: object) -> None:
        self._client = client
        self._cache: dict[str, dict[str, dict[str, dict]]] = {}

    def get_fundamentals(self, symbol: str) -> dict[str, dict[str, dict]] | None:
        if symbol in self._cache:
            return self._cache[symbol]

        def _q(tr_id: str, path: str, params: dict[str, str]) -> dict:
            return self._client.query(tr_id=tr_id, path=path, params=params)

        try:
            data = fetch_fundamentals(_q, symbol)
        except Exception:
            return None  # fail-soft: 토큰/네트워크 실패가 전체 스캔 중단 안 함(soft enrichment)
        self._cache[symbol] = data
        return data


def fetch_fundamentals(
    query_fn: Callable[[str, str, dict[str, str]], dict],
    ticker: str,
    *,
    fid_div: str = "0",
) -> dict[str, dict[str, dict]]:
    """KIS 재무 5종 fetch → {label: {stac_yymm: row}}. query_fn(tr_id, path, params) 주입.

    per-endpoint 격리: 한 endpoint 실패(예외)는 그 label을 {}로 두고 진행(부분 데이터도 honest 처리).
    """
    params = {"FID_DIV_CLS_CODE": fid_div, "fid_cond_mrkt_div_code": "J", "fid_input_iscd": ticker}
    out: dict[str, dict[str, dict]] = {}
    for label, tr_id, path in FINANCE_ENDPOINTS:
        try:
            env = query_fn(tr_id, path, params)
            out[label] = parse_finance_rows(env)
        except Exception:
            out[label] = {}
    return out
