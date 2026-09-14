"""Depth/size-aware slippage — order size vs available liquidity (pure, sibling of cost_model).

Why this is separate from cost_model.py: ``KrCostModel.slippage_bps`` is a FLAT per-side slippage
(a constant 5 bps) — correct for a small order in a liquid name, but it ignores that a LARGER order
walks deeper into the book and pays MORE. This module adds the size-aware term WITHOUT touching the
flat model (the flat default stays the conservative fallback for callers that have no size/ADV
data). A caller that DOES know the order's notional and the name's liquidity can use
``size_aware_slippage_bps`` to get a slippage that GROWS with the participation ratio (order
notional ÷ available depth/ADV).

Model (faithful port of V2 ``utils/slippage_model.py``, the impact terms only):
  - **half-spread**: crossing the bid-ask costs spread/2 (a market taker pays it; this is the
    fixed liquidity-removal cost, independent of size).
  - **Almgren-Chriss temporary taker impact** (Almgren & Chriss 2000): a small fixed bps for being
    the aggressor on a market order.
  - **Bouchaud square-root impact law** (Bouchaud et al.): the size-dependent term
        impact_bps = Y · sigma_bps · sqrt( notional / ADV )
    where sigma_bps = the name's daily volatility in bps, Y = a dimensionless coefficient (~0.5), and
    notional/ADV = the participation ratio. The sqrt is the empirically-robust concave market-impact
    shape — doubling size raises impact by sqrt(2), not 2x (the standard "square-root law").

The total is MONOTONE NON-DECREASING in order size (only the Bouchaud term depends on size, and it
rises with notional) — the property the size-aware model exists to capture. Everything is pure
bps math; commission and 증권거래세 (tax) stay in cost_model.py (this module is slippage ONLY, so
the two don't double-count).

Pure: stdlib only (math), no upward imports (engine/shared/ dependency rule). House style: raise on
malformed input (non-finite / negative where a rate must be >= 0), no silent coercion.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.shared.quant._numeric import _finite, _finite_nonneg

# Default model coefficients (mirror V2 utils/slippage_model.py).
_DEFAULT_BOUCHAUD_Y = 0.5        # square-root law coefficient
_DEFAULT_TAKER_IMPACT_BPS = 1.0  # Almgren-Chriss temporary taker impact (market orders)


@dataclass(frozen=True)
class SizeAwareSlippageModel:
    """Coefficients for the depth/size-aware slippage. All non-negative finite (raise otherwise)."""

    bouchaud_y: float = _DEFAULT_BOUCHAUD_Y
    taker_impact_bps: float = _DEFAULT_TAKER_IMPACT_BPS

    def __post_init__(self) -> None:
        for name in ("bouchaud_y", "taker_impact_bps"):
            v = getattr(self, name)
            if not _finite_nonneg(v):
                raise ValueError(f"{name} must be a finite number >= 0, got {v!r}")


DEFAULT_SIZE_AWARE_SLIPPAGE = SizeAwareSlippageModel()


def square_root_impact_bps(
    notional: float,
    adv: float,
    sigma_daily_bps: float,
    *,
    coefficient: float = _DEFAULT_BOUCHAUD_Y,
) -> float:
    """Bouchaud square-root market-impact term in bps: ``coefficient · sigma_bps · sqrt(notional/ADV)``.

    ``notional`` = order value (same currency unit as ``adv``); ``adv`` = average daily traded value
    (> 0); ``sigma_daily_bps`` = the name's daily volatility in bps. The result is 0 when notional is
    0 and rises with the participation ratio notional/ADV (concave: sqrt). Pure.

    Raises if notional/sigma are not finite >= 0, adv not finite > 0, or coefficient not finite >= 0
    (a non-positive ADV is undefined liquidity — fail loud, do not divide by zero).
    """
    if not _finite_nonneg(notional):
        raise ValueError(f"notional must be finite >= 0, got {notional!r}")
    if not (_finite_nonneg(adv) and adv > 0.0):
        raise ValueError(f"adv must be finite > 0, got {adv!r}")
    if not _finite_nonneg(sigma_daily_bps):
        raise ValueError(f"sigma_daily_bps must be finite >= 0, got {sigma_daily_bps!r}")
    if not _finite_nonneg(coefficient):
        raise ValueError(f"coefficient must be finite >= 0, got {coefficient!r}")
    participation = notional / adv
    return coefficient * sigma_daily_bps * math.sqrt(participation)


def size_aware_slippage_bps(
    *,
    notional: float,
    adv: float,
    sigma_daily_bps: float,
    spread_bps: float,
    is_market_order: bool = True,
    model: SizeAwareSlippageModel = DEFAULT_SIZE_AWARE_SLIPPAGE,
) -> float:
    """Per-side slippage in bps that GROWS with order size relative to liquidity.

    Components (all per-side, bps):
      half-spread (spread_bps / 2)                         — taker crosses the book (size-independent)
      + Almgren-Chriss taker impact (market orders only)   — being the aggressor (size-independent)
      + Bouchaud sqrt impact (model.bouchaud_y · sigma · sqrt(notional/ADV))  — the SIZE-DEPENDENT term

    A LIMIT order (``is_market_order=False``) pays NO taker impact and NO sqrt impact (it provides
    liquidity rather than removing it) — only the half-spread is charged as a conservative reference.
    The return is monotone non-decreasing in ``notional`` (only the Bouchaud term moves with size).

    This is ADDITIVE slippage in bps to apply to a fill, complementary to (not overlapping with)
    cost_model.py's commission + 증권거래세. Raises on any malformed (non-finite / negative) input.
    """
    if not _finite_nonneg(spread_bps):
        raise ValueError(f"spread_bps must be finite >= 0, got {spread_bps!r}")
    half_spread = spread_bps / 2.0
    if not is_market_order:
        return half_spread
    impact = model.taker_impact_bps + square_root_impact_bps(
        notional, adv, sigma_daily_bps, coefficient=model.bouchaud_y
    )
    return half_spread + impact



# ── ADV 참여율 cap (유동성 제약 — 이 모듈의 sqrt-law 임팩트와 같은 축) ─────────────────────
# 2026-09-06: 구 위치는 ``stockbot/risk/portfolio_allocator.py`` 였다. 사이저(``stockbot/shared/quant/
# risk_sizer.py``)가 진입 수량을 이 cap 으로 줄여야 하는데 기저 레이어는 ``stockbot/risk`` 를 import
# 할 수 없어(단방향 의존 규칙) 참여율 수식이 두 벌이 될 참이었다 — 그래서 그 primitive 를 이미
# ``square_root_impact_bps`` 를 소유한 여기로 옮겼다(allocator 는 여기서 재export 해 계속 쓴다).
# 상한 1% 의 근거 = 이 모듈 docstring 의 Bouchaud sqrt-law: 임팩트는 √(참여율)에 비례하므로
# 참여율을 낮게 묶는 것이 임팩트를 지배적으로 줄인다(1% → sigma 200bps 가정 시 ~10bps).
DEFAULT_MAX_PARTICIPATION_PCT = 1.0


@dataclass(frozen=True)
class LiquidityCap:
    """유동성 기반 주문 notional cap (소형주 보호).

    ``capped_notional_krw`` = min(base, ADV·max_participation). ``participation_ratio`` = base/ADV.
    ``impact_bps_estimate`` = capped notional 의 Bouchaud sqrt-law impact(sigma 주어질 때만).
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
    max_participation_pct: float = DEFAULT_MAX_PARTICIPATION_PCT,
    sigma_daily_bps: float | None = None,
) -> LiquidityCap:
    """주문 notional 을 ADV 참여율로 cap (소형주 유동성 보호). pure. sqrt-law impact 추정(optional).

    ``adv_krw`` = 평균 일거래대금(> 0 — 0/음수는 유동성 미정의·fail-loud, do not divide by zero).
    ``max_participation_pct`` = ADV 참여 상한(%). ``sigma_daily_bps`` 주어지면 capped notional 의
    sqrt-law impact(bps)를 추정해 진단축으로 보존(가중 아님·진단 전용). 결손/non-finite 입력 fail-loud.
    """
    if not (_finite(base_notional_krw) and base_notional_krw >= 0):
        raise ValueError(f"base_notional_krw must be finite >= 0, got {base_notional_krw!r}")
    if not (_finite(adv_krw) and adv_krw > 0):
        raise ValueError(
            f"adv_krw must be finite > 0 (liquidity undefined otherwise), got {adv_krw!r}"
        )
    if not (_finite(max_participation_pct) and max_participation_pct > 0):
        raise ValueError(f"max_participation_pct must be finite > 0, got {max_participation_pct!r}")

    cap = adv_krw * (max_participation_pct / 100.0)  # 좌결합 adv*pct overflow 회피(Codex MINOR-1)
    if not math.isfinite(cap):
        raise ValueError(
            f"liquidity cap overflow (non-finite): adv={adv_krw!r}, pct={max_participation_pct!r}"
        )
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
    "DEFAULT_MAX_PARTICIPATION_PCT",
    "DEFAULT_SIZE_AWARE_SLIPPAGE",
    "LiquidityCap",
    "SizeAwareSlippageModel",
    "compute_liquidity_cap",
    "size_aware_slippage_bps",
    "square_root_impact_bps",
]
