"""KR cash-equity round-trip cost model — single source of truth (T1 measurement primitive).

Why this lives in ``engine/shared/``: the cost of a hypothetical trade must be subtracted in TWO
process-isolated places that cannot import each other — the v3_trader PaperBroker fill path
(real KR costs on a simulated fill) and the v3_discord measurement path (reject_tracker /
tag_verdict, which judge whether a *missed* move was a tradeable edge NET of cost). V3 had a KR
cost model only inside ``engine/entry/execution/paper_broker.py`` (PaperBrokerParams); the scanner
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
should prefer the size-aware model (engine/shared/quant/slippage.py) when ADV/sigma are known.

Pure: stdlib only, no upward imports (engine/shared/ dependency rule).
"""
from __future__ import annotations

import math
from dataclasses import dataclass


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


# Module-level default so callers (verdict runners) get the same number without re-deriving it.
DEFAULT_KR_COST = KrCostModel()
DEFAULT_ROUND_TRIP_PCT = DEFAULT_KR_COST.round_trip_pct()


def realized_costs_krw(
    entry_price: float, exit_price: float, qty: int, model: KrCostModel
) -> tuple[float, float]:
    """(commission both-sides, 증권거래세 sell-side) in KRW for one long round-trip leg.

    commission = rate% * (entry_notional + exit_notional); 증권거래세 = rate% * exit_notional (SELL
    only). Single source for BOTH the shadow book's realized-net accounting (fed to
    ``compute_pnl_attribution``) and the live order loop's realized-net accrual, so the two paths
    can never drift on the cost formula (R3-s2 L2 이원화 금지). Slippage is NOT charged here — it is
    already internalized in the fill prices (entry_price / exit_price), so subtracting it again would
    double-count (shadow ``apply_slippage`` mirror).
    """
    entry_notional = entry_price * qty
    exit_notional = exit_price * qty
    commission = (model.commission_rate_pct / 100.0) * (entry_notional + exit_notional)
    stt = (model.tax_rate_pct / 100.0) * exit_notional
    return commission, stt


def realized_net_krw(
    entry_price: float, exit_price: float, qty: int, model: KrCostModel
) -> float:
    """Net realized P&L (KRW, long) = gross - commission(both sides) - 증권거래세(sell).

    ``gross = qty * (exit_price - entry_price)``; costs from :func:`realized_costs_krw`. Partial
    closes are qty-proportional (the caller passes that leg's ``qty``) and their sum equals a single
    call on the total qty at the VWAP exit (linear in notional). Slippage is internalized in the
    fills (not subtracted — see :func:`realized_costs_krw`).
    """
    gross = qty * (exit_price - entry_price)
    commission, stt = realized_costs_krw(entry_price, exit_price, qty, model)
    return gross - commission - stt
