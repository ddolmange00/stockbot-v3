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
soft 태그(decile 가중)는 어댑터가 measure-then-weight로. 이 모듈은 임계 판정 안 함.

순수·외부의존0. 결측 필드 → 해당 criterion False(확인 불가) + components_available로 coverage 표면화.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field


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


@dataclass(frozen=True)
class PiotroskiResult:
    f_score: int                        # 0-9 (충족 criterion 수)
    criteria: dict[str, bool]           # 항목별 충족 여부 (결측도 False — missing_criteria로 구분)
    components_available: int           # 평가 가능했던(데이터 있던) criterion 수 — coverage
    missing_criteria: list[str] = field(default_factory=list)  # 데이터 결측으로 미평가된 항목(Codex)
    proxies_used: list[str] = field(default_factory=list)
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
    if cfo is not None:
        return cfo, False
    return _f(s.operating_profit), True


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

    cfo_cur, cfo_proxy_cur = _cfo_value(current)
    # proxy는 값이 실제로 산출됐을 때만 마킹(operating_profit도 없으면 proxy가 쓰인 게 아님).
    if cfo_proxy_cur and cfo_cur is not None:
        proxies.append("cfo_via_operating_profit")

    def _set(name: str, ok: bool | None) -> None:
        nonlocal available
        if ok is None:  # 데이터 부족 → 미평가(False로 두되 coverage 미포함 + missing 표면화)
            crit[name] = False
            missing.append(name)
            return
        crit[name] = ok
        available += 1

    ni = _f(current.net_income)
    # ① NI > 0
    _set("ni_positive", (ni > 0.0) if ni is not None else None)
    # ② CFO > 0 (proxy=영업이익)
    _set("cfo_positive", (cfo_cur > 0.0) if cfo_cur is not None else None)
    # ③ ΔROA > 0
    roa, roa_p = _f(current.roa_pct), _f(prior.roa_pct)
    _set("roa_increase", (roa > roa_p) if (roa is not None and roa_p is not None) else None)
    # ④ CFO > NI (이익 품질; proxy=영업이익>NI)
    _set("cfo_gt_ni", (cfo_cur > ni) if (cfo_cur is not None and ni is not None) else None)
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
    _set("gross_margin_increase", (gm > gm_p) if (gm is not None and gm_p is not None) else None)
    # ⑨ 자산회전율 증가 (매출/자산총계)
    s_c, a_c = _f(current.sales), _f(current.total_assets)
    s_p, a_p = _f(prior.sales), _f(prior.total_assets)
    turn = (s_c / a_c) if (s_c is not None and a_c is not None and a_c > 0) else None
    turn_p = (s_p / a_p) if (s_p is not None and a_p is not None and a_p > 0) else None
    _set("asset_turnover_increase", (turn > turn_p) if (turn is not None and turn_p is not None) else None)

    if available == 0:
        return None  # 데이터 전무 → 판정 불가(honest, 0점 날조 금지)

    f_score = sum(1 for v in crit.values() if v)
    return PiotroskiResult(
        f_score=f_score,
        criteria=crit,
        components_available=available,
        missing_criteria=missing,
        proxies_used=sorted(set(proxies)),
    )
