"""Portfolio allocator — cross-candidate 자본 배분 cap-dict 생산자 (flow/07, pure·SHADOW).

자료조사 SSOT = flow/07_risk_allocation/research/allocator_methodology.md. skeleton 결정 D/C0-6/CX-3:
Allocator = `ranking → Allocator → Risk → Execution` 사이 **read-only cap-dict 생산자**(Risk는 차단/축소
전담·배분 안 함). 이 모듈은 PURE 계산만 — 소비자(entry phase would_allocate 기록) 배선은 SHADOW/attended
게이트(주문 qty 무변경). prior-first: 초기 임계(budget·throttle)는 이론 prior, shadow 성과로 조정.

초기 로직 = 총 R 예산 + Bridgewater drawdown throttle + ranked-priority passthrough. sector/correlation/
liquidity/regime/gross cap 은 후속(forward cohort 측정 후·입력 optional). primitive 입력(common 단방향 —
호출자가 RiskSizer 출력·Position R 을 primitive 로 변환).

순수: stdlib + risk_metrics.drawdown_throttle 재사용(common 내부). 상위 레이어 비의존.
"""

from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass

from trade.shared.quant.risk_metrics import drawdown_throttle
from trade.shared.quant.slippage import square_root_impact_bps

# 초기 총 포트폴리오 R 예산(% of equity). RiskEngine portfolio_heat_limit_pct(총-R heat cap 기본 6%)와
# 정합 — 동시 open-risk 를 6R 로 bound(개수 cap 폐지·노출은 heat/gross 로 관리).
# 측정 후 튜닝(원칙 G·모듈 상수). hard-coded 아님 — caller param 으로 주입 가능.
_DEFAULT_PORTFOLIO_RISK_BUDGET_PCT = 6.0
# ADV(평균 거래대금) 참여율 cap — 소형주 주문이 일중 유동성을 과점하지 않게(research §4: liquidity cap > alpha).
# 보수적 1% 기본·측정 후 튜닝. 유동성 제약은 alpha 측정과 무관(과적합 아님).
_DEFAULT_MAX_PARTICIPATION_PCT = 1.0
_EPS = 1e-9


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


@dataclass(frozen=True)
class AllocationCap:
    """한 후보의 배분 cap (cap-dict 1행). cap_risk/notional <= base (Allocator는 축소만·증액 안 함)."""

    symbol: str
    cap_risk_krw: float
    cap_notional_krw: float
    reason_codes: tuple[str, ...]
    shadow_only: bool

    def to_dict(self) -> dict:
        return {
            "symbol": self.symbol,
            "cap_risk_krw": self.cap_risk_krw,
            "cap_notional_krw": self.cap_notional_krw,
            "reason_codes": list(self.reason_codes),
            "shadow_only": self.shadow_only,
        }


@dataclass(frozen=True)
class AllocationPlan:
    """포트폴리오 배분 계획 (ranked order cap-dict). total_budget_risk_krw = throttle 적용 후 총 예산."""

    caps: tuple[AllocationCap, ...]
    total_budget_risk_krw: float
    throttle_mult: float

    def by_symbol(self) -> dict[str, AllocationCap]:
        return {c.symbol: c for c in self.caps}

    def to_dict(self) -> dict:
        return {
            "caps": [c.to_dict() for c in self.caps],
            "total_budget_risk_krw": self.total_budget_risk_krw,
            "throttle_mult": self.throttle_mult,
        }


def allocate_portfolio(
    *,
    equity_krw: float,
    open_risk_krw: float,
    candidate_risks: Sequence[tuple[str, float, float]],
    signed_drawdown_frac: float = 0.0,
    portfolio_risk_budget_pct: float = _DEFAULT_PORTFOLIO_RISK_BUDGET_PCT,
    liquidity_stats: Mapping[str, float] | None = None,
    shadow_only: bool = True,
) -> AllocationPlan:
    """ranked 후보들에 총 R 예산을 배분 → cap-dict(AllocationPlan). pure·SHADOW.

    ``candidate_risks`` = ranked 순서의 ``(symbol, base_risk_krw, base_notional_krw)`` — RiskSizer 가 이미
    산정한 단일-포지션 사이즈. Allocator 는 그 위에 **포트폴리오 총 R 예산**(equity·budget_pct·throttle)을
    얹어 상위 후보부터 예산을 소진(ranked-priority); 예산 초과분은 축소(budget_constrained)·0. 증액은 안 함.
    **심볼 고유 필수**(중복은 by_symbol()에서 상위 row 붕괴 → fail-loud, Codex MAJOR).

    ``liquidity_stats`` = ``{symbol: adv_krw}`` 주어지면 각 후보 notional 을 ADV 참여율 cap 으로 추가 제약
    (research §4: liquidity cap > alpha — 소형주 유동성 보호). notional 축소 시 risk 도 비례 축소(정합). adv
    결손 symbol 은 미적용. ``signed_drawdown_frac`` = SIGNED(음수) drawdown fraction(magnitude/percent 아님 —
    이름 명확화로 sign/unit footgun 차단; -0.12 = -12%). → Bridgewater throttle(risk_metrics). ``open_risk_krw``
    = 이미 보유/주문중 포지션의 총 R(Σ qty·per_share_risk). 결손/non-finite 입력 fail-loud(house style).
    """
    if not (_finite(equity_krw) and equity_krw >= 0):
        raise ValueError(f"equity_krw must be finite >= 0, got {equity_krw!r}")
    if not (_finite(open_risk_krw) and open_risk_krw >= 0):
        raise ValueError(f"open_risk_krw must be finite >= 0, got {open_risk_krw!r}")
    if not (_finite(portfolio_risk_budget_pct) and portfolio_risk_budget_pct > 0):
        raise ValueError(f"portfolio_risk_budget_pct must be finite > 0, got {portfolio_risk_budget_pct!r}")
    if not _finite(signed_drawdown_frac):
        raise ValueError(f"signed_drawdown_frac must be finite, got {signed_drawdown_frac!r}")

    throttle = drawdown_throttle(signed_drawdown_frac).multiplier
    budget_r = equity_krw * portfolio_risk_budget_pct / 100.0 * throttle
    if not math.isfinite(budget_r):  # 극단 finite 입력의 곱이 inf (Codex MINOR-3)
        raise ValueError(
            f"budget overflow (non-finite): equity={equity_krw!r}, pct={portfolio_risk_budget_pct!r}"
        )
    remaining = max(0.0, budget_r - open_risk_krw)

    caps: list[AllocationCap] = []
    seen: set[str] = set()
    for entry in candidate_risks:
        symbol, base_risk, base_notional = entry
        if not (isinstance(symbol, str) and symbol):
            raise ValueError(f"candidate symbol must be a non-empty str, got {symbol!r}")
        if symbol in seen:
            raise ValueError(f"duplicate candidate symbol {symbol!r} — cap-dict requires unique symbols")
        seen.add(symbol)
        if not (_finite(base_risk) and base_risk >= 0):
            raise ValueError(f"base_risk_krw must be finite >= 0 for {symbol!r}, got {base_risk!r}")
        if not (_finite(base_notional) and base_notional >= 0):
            raise ValueError(f"base_notional_krw must be finite >= 0 for {symbol!r}, got {base_notional!r}")

        if base_risk <= _EPS:
            # 사이즈 0 후보 — cap/notional 0, passthrough 오라벨 금지(Codex MINOR-2)
            caps.append(
                AllocationCap(
                    symbol=symbol, cap_risk_krw=0.0, cap_notional_krw=0.0,
                    reason_codes=("zero_base_risk",), shadow_only=shadow_only,
                )
            )
            continue

        cap_risk = min(base_risk, remaining)
        reasons: list[str] = []
        if throttle < 1.0:
            reasons.append("drawdown_throttle")
        if cap_risk < base_risk - _EPS:
            reasons.append("budget_constrained")
        else:
            reasons.append("budget_passthrough")  # budget 단계 무제약 — liquidity 등 후속 단계 reason과 구분(Codex MINOR)
        cap_notional = base_notional * (cap_risk / base_risk)

        # liquidity cap 통합(research §4: liquidity cap > alpha). notional 을 ADV 참여율로 추가 제약 —
        # notional 축소 시 risk(=qty·per_share_risk)도 비례 축소(정합). adv 결손 symbol 은 미적용.
        if liquidity_stats is not None and symbol in liquidity_stats:
            liq = compute_liquidity_cap(cap_notional, liquidity_stats[symbol])
            if cap_notional > _EPS and liq.capped_notional_krw < cap_notional:
                scale_liq = liq.capped_notional_krw / cap_notional
                cap_risk *= scale_liq
                cap_notional = liq.capped_notional_krw
                reasons.append("liquidity_capped")

        caps.append(
            AllocationCap(
                symbol=symbol,
                cap_risk_krw=cap_risk,
                cap_notional_krw=cap_notional,
                reason_codes=tuple(reasons),
                shadow_only=shadow_only,
            )
        )
        remaining = max(0.0, remaining - cap_risk)

    return AllocationPlan(caps=tuple(caps), total_budget_risk_krw=budget_r, throttle_mult=throttle)


def allocator_cap_for_entry(
    *,
    symbol: str,
    base_risk_krw: float,
    base_notional_krw: float,
    equity_krw: float,
    open_risk_krw: float,
    drawdown_pct_magnitude: float,
    portfolio_risk_budget_pct: float,
) -> AllocationCap:
    """C3 배선 어댑터(owner 승인 2026-07-12·AB-0008): 진입 1건의 allocator cap — live/shadow 공용 단일 소스.

    ``allocate_portfolio`` (배분 수식 SSOT)를 단일 후보로 소비한다 — 순차 소비(호출부의 후보 순회 +
    R2-b 동일-틱 open_risk grow)가 ranked-priority 예산 소진과 등가이므로 배치 2-pass 사이징 없이
    같은 수식을 재사용한다. ``drawdown_pct_magnitude`` = **양수 % magnitude**(live order_loop
    ``cumulative_drawdown_pct``·shadow ``(peak-eq_now)/peak*100`` 규약) — allocate_portfolio 의
    SIGNED 음수 fraction 으로 여기서 변환한다(부호/단위 footgun 의 단일 차단 지점: +12.0% → -0.12).
    ``portfolio_risk_budget_pct`` = RiskEngine ``portfolio_heat_limit_pct`` 재사용(6% 이중 소스 금지 —
    Allocator=배분[resize]·RiskEngine heat=차단[hard backstop] 층 분리, flow/07 경계).
    ``liquidity_stats`` 는 v1 미적용 — CandidateItem 에 정직한 평균-ADV 소스 부재(당일 capture_volume
    proxy 는 평균 아님·날조 금지). N일 평균 turnover producer 후속 트랙에서 활성화.
    """
    if not (_finite(drawdown_pct_magnitude) and drawdown_pct_magnitude > 0.0):
        drawdown_pct_magnitude = 0.0  # at/above peak·비유한 = throttle 1.0(normal) — 기존 gate 규약 동형
    plan = allocate_portfolio(
        equity_krw=equity_krw,
        open_risk_krw=open_risk_krw,
        candidate_risks=[(symbol, base_risk_krw, base_notional_krw)],
        signed_drawdown_frac=-drawdown_pct_magnitude / 100.0,
        portfolio_risk_budget_pct=portfolio_risk_budget_pct,
        shadow_only=False,  # 실적용 cap(라벨) — shadow 런타임도 같은 cap 을 실집행(파리티)
    )
    return plan.caps[0]


# ── liquidity cap (research §3-6 — ADV 참여율·sqrt-law impact, allocator notional cap의 한 축) ──────


@dataclass(frozen=True)
class LiquidityCap:
    """유동성 기반 주문 notional cap (소형주 보호·order_loop 무접촉 substrate).

    ``capped_notional_krw`` = min(base, ADV·max_participation). ``participation_ratio`` = base/ADV.
    ``impact_bps_estimate`` = capped notional의 Bouchaud sqrt-law impact(sigma 주어질 때만). cap_dict
    소비자(portfolio_allocator)는 후속 슬라이스에서 cap_notional = min(allocator cap, liquidity cap).
    """

    capped_notional_krw: float
    participation_ratio: float
    impact_bps_estimate: float | None
    reason_codes: tuple[str, ...]

    def to_dict(self) -> dict:
        return {
            "capped_notional_krw": self.capped_notional_krw,
            "participation_ratio": self.participation_ratio,
            "impact_bps_estimate": self.impact_bps_estimate,
            "reason_codes": list(self.reason_codes),
        }


def compute_liquidity_cap(
    base_notional_krw: float,
    adv_krw: float,
    *,
    max_participation_pct: float = _DEFAULT_MAX_PARTICIPATION_PCT,
    sigma_daily_bps: float | None = None,
) -> LiquidityCap:
    """주문 notional 을 ADV 참여율로 cap (소형주 유동성 보호). pure. sqrt-law impact 추정(optional).

    ``adv_krw`` = 평균 일거래대금(> 0 — 0/음수는 유동성 미정의·fail-loud, do not divide by zero).
    ``max_participation_pct`` = ADV 참여 상한(%). ``sigma_daily_bps`` 주어지면 capped notional 의 sqrt-law
    impact(bps)를 추정해 진단축으로 보존(가중 아님·진단 전용). 결손/non-finite 입력 fail-loud.
    """
    if not (_finite(base_notional_krw) and base_notional_krw >= 0):
        raise ValueError(f"base_notional_krw must be finite >= 0, got {base_notional_krw!r}")
    if not (_finite(adv_krw) and adv_krw > 0):
        raise ValueError(f"adv_krw must be finite > 0 (liquidity undefined otherwise), got {adv_krw!r}")
    if not (_finite(max_participation_pct) and max_participation_pct > 0):
        raise ValueError(f"max_participation_pct must be finite > 0, got {max_participation_pct!r}")

    cap = adv_krw * (max_participation_pct / 100.0)  # 좌결합 adv*pct overflow 회피(Codex MINOR-1)
    if not math.isfinite(cap):
        raise ValueError(f"liquidity cap overflow (non-finite): adv={adv_krw!r}, pct={max_participation_pct!r}")
    capped = min(base_notional_krw, cap)
    participation = base_notional_krw / adv_krw
    # strict: _EPS 이내라도 실제 capped 면 participation_capped (reason = strict truth, Codex MINOR-2)
    reasons = ("participation_capped",) if capped < base_notional_krw else ("liquidity_ok",)

    impact: float | None = None
    if sigma_daily_bps is not None:
        if not (_finite(sigma_daily_bps) and sigma_daily_bps >= 0):
            raise ValueError(f"sigma_daily_bps must be finite >= 0 or None, got {sigma_daily_bps!r}")
        impact = square_root_impact_bps(capped, adv_krw, sigma_daily_bps)

    return LiquidityCap(
        capped_notional_krw=capped,
        participation_ratio=participation,
        impact_bps_estimate=impact,
        reason_codes=reasons,
    )


__all__ = [
    "AllocationCap",
    "AllocationPlan",
    "LiquidityCap",
    "allocate_portfolio",
    "compute_liquidity_cap",
]
