"""KR cash-equity round-trip cost model — single source of truth (T1 measurement primitive).

Why this lives in ``common/``: the cost of a hypothetical trade must be subtracted in TWO
process-isolated places that cannot import each other — the v3_trader PaperBroker fill path
(real KR costs on a simulated fill) and the v3_discord measurement path (reject_tracker /
tag_verdict, which judge whether a *missed* move was a tradeable edge NET of cost). V3 had a KR
cost model only inside ``v3_trader/execution/paper_broker.py`` (PaperBrokerParams); the scanner
side could not reach it (process isolation), so the forward verdict measured GROSS upside —
optimistic. This module is the shared, pure primitive both sides use.

KR cash market cost components (PaperBroker now consolidated onto this model: its
``PaperBrokerParams`` defaults derive field-for-field from ``DEFAULT_KR_COST``, so the two paths
share one default rate source — Codex parity reviewed 2026-06-08):
  - commission: % of notional, charged BOTH sides (buy + sell).
  - 증권거래세 (securities transaction tax): % of notional, SELL side ONLY.
  - slippage: bps of price, adverse to the trade, per MARKET fill side. LIMIT fills take none.

``tax_rate_pct`` is the VERIFIED 2026 statutory 증권거래세 rate (see field comment) — no longer a
placeholder. ``commission_rate_pct`` (a KIS broker-schedule rate) and the FLAT ``slippage_bps``
remain to-be-tuned: the flat slippage is the conservative fallback only — the measurement path
should prefer the size-aware model (common/quant/slippage.py) when ADV/sigma are known.

Pure: stdlib + sibling ``slippage`` (same common/quant layer); no upward imports (common/ rule).
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from common.quant.slippage import (
    DEFAULT_SIZE_AWARE_SLIPPAGE,
    SizeAwareSlippageModel,
    size_aware_slippage_bps,
)


def _finite_nonneg(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and x >= 0.0


@dataclass(frozen=True)
class KrCostModel:
    """KR cash-equity transaction cost rates (single source — PaperBrokerParams derives its
    defaults from this; tuning these defaults moves both the verdict and paper-fill paths).

    All three rates are non-negative finite. ``commission_rate_pct`` / ``tax_rate_pct`` are in
    PERCENT of notional; ``slippage_bps`` is in BASIS POINTS of price (1 bp = 0.01%).
    """

    commission_rate_pct: float = 0.015  # both sides, % of notional
    tax_rate_pct: float = 0.20          # SELL only, % of notional — 2026 statutory 증권거래세(농특세 포함): KOSPI 0.05%+농특세 0.15%, KOSDAQ 0.20%; 양 시장 총 0.20% (2026-01-01 시행)
    slippage_bps: float = 5.0           # per MARKET side, bps of price

    def __post_init__(self) -> None:
        for name in ("commission_rate_pct", "tax_rate_pct", "slippage_bps"):
            v = getattr(self, name)
            if not _finite_nonneg(v):
                raise ValueError(f"{name} must be a finite number >= 0, got {v!r}")

    def slippage_pct(self) -> float:
        """Per-side MARKET slippage as % of price (bps → %)."""
        return self.slippage_bps / 100.0

    def round_trip_pct(
        self,
        *,
        market_entry: bool = True,
        market_exit: bool = True,
    ) -> float:
        """Round-trip cost as % of notional for a buy→sell cycle.

        commission (both sides) + 증권거래세 (sell) + slippage on each MARKET side.
        Set ``market_entry``/``market_exit`` False for a LIMIT fill on that leg (no slippage).

        This is the amount to SUBTRACT from a gross % move to get the net % a real round trip
        would have captured — the honest basis for "was this a missed opportunity".

        NB (Codex review): this is a FIRST-ORDER additive approximation. The PaperBroker applies
        fees multiplicatively on each leg's notional, so the exact gross needed to net X% differs
        by a second-order term (~1bp on a 5% threshold) — immaterial for a daily-bar screening
        verdict measured to whole percents. If an exact net is ever needed, add a dedicated
        gross→net method rather than tightening this additive primitive.
        """
        commission = self.commission_rate_pct * 2.0
        tax = self.tax_rate_pct
        slip = self.slippage_pct()
        slippage = slip * ((1.0 if market_entry else 0.0) + (1.0 if market_exit else 0.0))
        return commission + tax + slippage


def size_aware_round_trip_pct(
    cost: KrCostModel,
    *,
    notional: float,
    adv: float,
    sigma_daily_bps: float,
    spread_bps: float,
    market_entry: bool = True,
    market_exit: bool = True,
    slippage_model: SizeAwareSlippageModel = DEFAULT_SIZE_AWARE_SLIPPAGE,
) -> float:
    """Round-trip cost % using DEPTH/SIZE-AWARE slippage instead of ``cost``'s flat slippage_bps.

    Commission (both sides) + 증권거래세 (sell) come from ``cost`` UNCHANGED; the slippage on each
    MARKET leg is replaced by ``size_aware_slippage_bps`` (grows with notional/ADV — a large order
    pays more). This is the opt-in honest-cost basis for a measurement that knows the order's size
    and the name's liquidity; callers without size/ADV keep using ``cost.round_trip_pct()`` (flat).

    Returns the % to SUBTRACT from a gross move (same meaning as ``KrCostModel.round_trip_pct``).
    Does NOT mutate ``cost`` — ``KrCostModel`` behavior is unchanged (slippage is additive).
    Raises via the underlying validators on malformed size/liquidity inputs.
    """
    commission = cost.commission_rate_pct * 2.0
    tax = cost.tax_rate_pct
    slip_pct = 0.0
    for is_market in (market_entry, market_exit):
        if is_market:
            bps = size_aware_slippage_bps(
                notional=notional, adv=adv, sigma_daily_bps=sigma_daily_bps,
                spread_bps=spread_bps, is_market_order=True, model=slippage_model,
            )
            slip_pct += bps / 100.0  # bps → %
    return commission + tax + slip_pct


# Module-level default so callers (verdict runners) get the same number without re-deriving it.
DEFAULT_KR_COST = KrCostModel()
DEFAULT_ROUND_TRIP_PCT = DEFAULT_KR_COST.round_trip_pct()
