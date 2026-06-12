"""RiskSizer -- ATR-based initial stop + risk-budget-fixed position sizing.

Produces the (proposed_stop_loss, proposed_qty) pair that RiskEngine.evaluate() validates.

Two coupled decisions, both anchored to a FIXED risk budget (memory feedback-sl-philosophy:
never block SL/sizing by rule, adjust dynamically around a fixed risk budget):

1. Initial stop distance = atr_mult x ATR, where atr_mult is tier-based (smaller cap -> wider).
   ATR already widens in volatile regimes, so the absolute stop adapts to the market without
   any fitted parameter.  Tier multiples are grounded in V2 (buy_handler.py:223-227, the
   sup_mult_1 column that defines the support-cluster SL basis -- line 259).

2. Position size = floor(risk_budget_krw / per_share_risk).  Because per_share_risk == the
   stop distance, a WIDER stop automatically yields a SMALLER size for the same krw risk
   (architecture.md position rule 3: "SL 폭이 넓어지면 수량 줄임").  This is the whole point:
   we hold krw-at-risk constant and let quantity float, instead of holding quantity constant
   and letting risk float.

Long-only for the KR cash market (no shorting).  This sizes the INITIAL entry stop; the
ratchet-up trailing stop ("SL 올리기만") is a separate later concern (stop_manager).

DEFERRED to Phase 4 (recorded in PHASES.md): making atr_mult itself dynamic via a percentile
of realized adverse-excursion-in-ATR over CLOSED trades.  That needs trade outcomes the paper
loop has not yet produced -- building the tracker now would be dead code running on a permanent
cold-start fallback, and fitting a multiple on zero data invites overfitting.  The tier base
IS the honest current value; the dynamic layer is an extension point, not a present feature.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field

from common.utils.logging import get_logger

log = get_logger(__name__)

# V2-grounded tier ATR multiples (buy_handler.py:223-227, sup_mult_1 column; support cluster
# is the SL basis per line 259).  Smaller cap -> wider stop, matching KR microstructure.
_V2_ATR_SL_MULT_BY_TIER: dict[str, float] = {
    "mega": 1.0,
    "large": 1.2,
    "mid": 1.5,
    "small": 2.0,
    "micro": 2.5,
}
_DEFAULT_TIER = "large"

# V2-grounded KR market-cap tier boundaries (engine/tier_config.py:_BOUNDARIES_KR, USD:
# mega $200B / large $30B / mid $5B / small $500M, micro below).  V2 converted KR caps to
# USD at runtime FX; V3 has no FX feed, so the KRW defaults below freeze a documented
# REFERENCE rate of 1,400 KRW/USD (assumption, not V2-verbatim -- override via
# TierBoundaries if the rate drifts materially).  Note honestly: V2's *scanner-side*
# estimate_tier (scanner_common.py:604) returned a hardcoded "mid" for every KR ticker --
# _BOUNDARIES_KR is the real V2 classification source (engine side).
_V2_KR_TIER_FLOORS_KRW: tuple[tuple[str, float], ...] = (
    ("mega", 280_000_000_000_000),   # $200B x 1400
    ("large", 42_000_000_000_000),   # $30B  x 1400
    ("mid", 7_000_000_000_000),      # $5B   x 1400
    ("small", 700_000_000_000),      # $500M x 1400
    # micro: below small floor
)


@dataclass(frozen=True)
class TierBoundaries:
    """KR market-cap tier floors (KRW), descending.  Defaults = V2 _BOUNDARIES_KR x 1400."""

    floors_krw: tuple[tuple[str, float], ...] = _V2_KR_TIER_FLOORS_KRW

    def __post_init__(self) -> None:
        prev = math.inf
        for name, floor in self.floors_krw:
            if not (isinstance(floor, (int, float)) and math.isfinite(floor) and floor > 0):
                raise ValueError(f"TierBoundaries floor for {name!r} must be positive finite")
            if floor >= prev:
                raise ValueError("TierBoundaries floors must be strictly descending")
            prev = floor


def classify_market_cap_tier(
    market_cap_krw: float | None, boundaries: TierBoundaries | None = None
) -> str:
    """Market cap (KRW) -> tier string (mega/large/mid/small/micro).

    None / non-finite / <=0 -> "unknown" -- NOT a fabricated "large" (audit 2026-06-10 M4:
    every entry was sized as "large" = 1.2xATR, under-stopping small caps ~2x).  "unknown"
    rides each consumer's documented conservative fallback: sizer atr_mult_fallback=2.0
    (wider stop, fewer shares), activation spread_reject_bps_fallback=25 / vwap cap 22
    (= the STRICTEST rows — an unknown cap must never ride a gate looser than any real tier).
    """
    if market_cap_krw is None or not (
        isinstance(market_cap_krw, (int, float)) and not isinstance(market_cap_krw, bool)
        and math.isfinite(market_cap_krw) and market_cap_krw > 0
    ):
        return "unknown"  # bool 포함 — True는 int 서브클래스라 가드를 새면 'micro' 라벨 날조
    b = boundaries or TierBoundaries()
    for name, floor in b.floors_krw:
        if market_cap_krw >= floor:
            return name
    return "micro"


@dataclass(frozen=True)
class SizingParams:
    """Sizing configuration.  risk_per_trade_pct and max_position_pct are reasoned defaults
    (NOT V2-validated) -- expose via env and tune; they bound risk, not alpha."""

    risk_per_trade_pct: float = 1.0   # krw-at-risk per trade as % of account equity
    max_position_pct: float = 20.0    # hard cap on single-position notional vs equity
    atr_mult_by_tier: dict[str, float] = field(
        default_factory=lambda: dict(_V2_ATR_SL_MULT_BY_TIER)
    )
    atr_mult_fallback: float = 2.0    # unknown tier -> V2 default sl_atr_mult (buy_handler.py:72)

    def __post_init__(self) -> None:
        # P3-1: env-tunable이므로 risk%/notional%는 boot에서 범위검증(<=0이면 무포지션/음수 사이징,
        # 비유한이면 NaN 전파). 기본 1.0/20.0은 통과.
        for _name, _val in (
            ("risk_per_trade_pct", self.risk_per_trade_pct),
            ("max_position_pct", self.max_position_pct),
        ):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"SizingParams.{_name} must be a finite number > 0, got {_val!r}")
        # deep-review 2026-06-10: _atr_mult's invalid-multiple guard falls back to THIS value —
        # a non-positive fallback would pass the guard and crash size_long mid-tick
        # (ZeroDivisionError). Validate at construction (fail-loud at boot, not in the order tick).
        if not (isinstance(self.atr_mult_fallback, (int, float))
                and math.isfinite(self.atr_mult_fallback) and self.atr_mult_fallback > 0):
            raise ValueError(f"atr_mult_fallback must be positive finite, got {self.atr_mult_fallback!r}")


@dataclass(frozen=True)
class SizingResult:
    """Outcome of a sizing request.  qty==0 means "do not enter" (RiskEngine will also
    INVALID_PROPOSAL-block a sub-1 qty); `reason` explains a zero or a cap."""

    qty: int
    stop_loss: float
    atr_mult_used: float
    per_share_risk: float
    risk_amount_krw: float
    notional_krw: float
    capped_by: str | None  # "max_position" when notional cap shrank qty, else None
    reason: str | None     # set when qty==0 (why no position), else None

    @property
    def sizable(self) -> bool:
        return self.qty >= 1


class RiskSizer:
    def __init__(self, params: SizingParams | None = None) -> None:
        self._p = params or SizingParams()

    def _atr_mult(self, tier: str) -> float:
        mult = self._p.atr_mult_by_tier.get(tier, self._p.atr_mult_fallback)
        # A non-positive or non-finite multiple would yield a zero/negative stop distance
        # (ZeroDivisionError at sizing, or a stop at/above entry).  Fall back to the V2 default.
        if not math.isfinite(mult) or mult <= 0:
            log.error(
                "risk_sizer_bad_atr_mult",
                extra={"tier": tier, "mult": mult, "fallback": self._p.atr_mult_fallback},
            )
            return self._p.atr_mult_fallback
        return mult

    def size_long(
        self,
        *,
        entry_price: float,
        atr: float,
        account_equity: float,
        tier: str = _DEFAULT_TIER,
    ) -> SizingResult:
        """Compute (stop_loss, qty) for a long entry under a fixed krw risk budget."""
        atr_mult = self._atr_mult(tier)

        # --- boundary cases (architecture rule H: enumerate before computing) ---
        # NaN is unordered: every `<= 0` comparison is False, so a NaN from an upstream feed
        # gap would slip past a bare sign check and crash math.floor() later.  Reject non-finite
        # inputs up front (fold into invalid_inputs) so the sizing path is total.
        if (
            not math.isfinite(entry_price)
            or not math.isfinite(atr)
            or not math.isfinite(account_equity)
            or entry_price <= 0
            or atr <= 0
            or account_equity <= 0
        ):
            return self._no_entry(atr_mult, "invalid_inputs")

        stop_distance = atr_mult * atr
        stop_loss = entry_price - stop_distance
        if stop_loss <= 0:
            # ATR so large the stop sits at/below zero -- cannot place a valid long stop.
            return self._no_entry(atr_mult, "stop_below_zero")

        per_share_risk = stop_distance  # entry_price - stop_loss
        risk_amount = account_equity * self._p.risk_per_trade_pct / 100.0
        raw_qty = math.floor(risk_amount / per_share_risk)
        if raw_qty < 1:
            return self._no_entry(
                atr_mult, "risk_budget_below_one_share", stop_loss=stop_loss,
                per_share_risk=per_share_risk, risk_amount=risk_amount,
            )

        # --- notional cap: never let a single position exceed max_position_pct of equity ---
        max_notional = account_equity * self._p.max_position_pct / 100.0
        capped_by: str | None = None
        qty = raw_qty
        if qty * entry_price > max_notional:
            qty = math.floor(max_notional / entry_price)
            capped_by = "max_position"
            if qty < 1:
                return self._no_entry(
                    atr_mult, "notional_cap_below_one_share", stop_loss=stop_loss,
                    per_share_risk=per_share_risk, risk_amount=risk_amount,
                )

        notional = qty * entry_price
        log.info(
            "risk_sizer_sized",
            extra={
                "tier": tier,
                "atr_mult": atr_mult,
                "entry_price": entry_price,
                "stop_loss": stop_loss,
                "per_share_risk": per_share_risk,
                "qty": qty,
                "risk_amount_krw": risk_amount,
                "notional_krw": notional,
                "capped_by": capped_by,
            },
        )
        return SizingResult(
            qty=qty,
            stop_loss=stop_loss,
            atr_mult_used=atr_mult,
            per_share_risk=per_share_risk,
            risk_amount_krw=risk_amount,
            notional_krw=notional,
            capped_by=capped_by,
            reason=None,
        )

    def _no_entry(
        self,
        atr_mult: float,
        reason: str,
        *,
        stop_loss: float = 0.0,
        per_share_risk: float = 0.0,
        risk_amount: float = 0.0,
    ) -> SizingResult:
        log.info("risk_sizer_no_entry", extra={"reason": reason, "atr_mult": atr_mult})
        return SizingResult(
            qty=0,
            stop_loss=stop_loss,
            atr_mult_used=atr_mult,
            per_share_risk=per_share_risk,
            risk_amount_krw=risk_amount,
            notional_krw=0.0,
            capped_by=None,
            reason=reason,
        )
