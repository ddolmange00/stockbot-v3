"""Portfolio allocator — cross-candidate 자본 배분 cap-dict 생산자 (flow/07, pure·SHADOW).

자료조사 SSOT = flow/07_risk_allocation/research/allocator_methodology.md. skeleton 결정 D/C0-6/CX-3:
Allocator = `ranking → Allocator → Risk → Execution` 사이 **read-only cap-dict 생산자**(Risk는 차단/축소
전담·배분 안 함). 이 모듈은 PURE 계산만 — 소비자(entry phase would_allocate 기록) 배선은 SHADOW/attended
게이트(주문 qty 무변경). measure-first(원칙 G): 초기 임계(budget·throttle) 측정 후 튜닝.

초기 로직 = 총 R 예산 + Bridgewater drawdown throttle + ranked-priority passthrough. sector/correlation/
liquidity/regime/gross cap 은 후속(forward cohort 측정 후·입력 optional). primitive 입력(common 단방향 —
호출자가 RiskSizer 출력·Position R 을 primitive 로 변환).

순수: stdlib + risk_metrics.drawdown_throttle 재사용(common 내부). 상위 레이어 비의존.
"""

from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from common.quant.risk_metrics import drawdown_throttle

# 초기 총 포트폴리오 R 예산(% of equity). RiskEngine max_positions 5 * per-trade 1R = 5% 에 약간의 여유.
# 측정 후 튜닝(원칙 G·모듈 상수). hard-coded 아님 — caller param 으로 주입 가능.
_DEFAULT_PORTFOLIO_RISK_BUDGET_PCT = 6.0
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
    shadow_only: bool = True,
) -> AllocationPlan:
    """ranked 후보들에 총 R 예산을 배분 → cap-dict(AllocationPlan). pure·SHADOW.

    ``candidate_risks`` = ranked 순서의 ``(symbol, base_risk_krw, base_notional_krw)`` — RiskSizer 가 이미
    산정한 단일-포지션 사이즈. Allocator 는 그 위에 **포트폴리오 총 R 예산**(equity·budget_pct·throttle)을
    얹어 상위 후보부터 예산을 소진(ranked-priority); 예산 초과분은 축소(budget_constrained)·0. 증액은 안 함.
    **심볼 고유 필수**(중복은 by_symbol()에서 상위 row 붕괴 → fail-loud, Codex MAJOR).

    ``signed_drawdown_frac`` = SIGNED(음수) drawdown fraction(magnitude/percent 아님 — 이름 명확화로
    sign/unit footgun 차단; -0.12 = -12%). → Bridgewater throttle(risk_metrics). ``open_risk_krw`` = 이미
    보유/주문중 포지션의 총 R(Σ qty·per_share_risk). 결손/non-finite 입력 fail-loud(house style).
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
            reasons.append("passthrough")
        cap_notional = base_notional * (cap_risk / base_risk)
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


__all__ = ["AllocationCap", "AllocationPlan", "allocate_portfolio"]
