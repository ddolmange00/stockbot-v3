"""PaperBroker -- deterministic fill simulator for the paper loop.

This is the ORDER node of the state flow (architecture.md): an ENTER_* EntryDecision
arrives and the broker simulates the fill -- slippage on market orders, KR cash-market
costs (percentage commission, sell-side 증권거래세) -- then hands a PaperFill to the
PositionManager. It watches NO market data: the fill reference price is supplied by the
caller (the watcher that observed the trigger), so PaperBroker is a pure, deterministic
mapper and is fully unit-testable without a feed.

Cost model is KR cash market, NOT US (the env template originally carried US artifacts:
PAPER_COMMISSION_USD per-share + DAILY_LOSS_LIMIT_USD -- corrected to percentage/bps).

  - commission: percentage of notional, charged BOTH sides (buy + sell).
  - 증권거래세 (securities transaction tax): percentage of notional, SELL side ONLY.
  - slippage: bps of the requested price, adverse to the trade direction
              (buy fills higher, sell fills lower). LIMIT fills take no slippage --
              a resting limit fills at its price or better; in paper we fill at the limit.

Rates live in PaperBrokerParams (injected, env-tunable) -- NOT magic numbers baked into
logic. Its DEFAULTS now derive from the single source engine.shared.quant.cost_model.DEFAULT_KR_COST,
so the paper fill path and the v3_discord forward-verdict net-of-cost path (reject_tracker /
tag_verdict / multi_horizon) cannot silently drift onto different cost assumptions. They are
still conservative placeholders to TUNE to your broker and to confirm against the current
statutory 증권거래세율 -- tune by editing KrCostModel's defaults (both paths move together) or
by injecting an explicit PaperBrokerParams override here. They are not authoritative quoted
rates.

Tick-size (호가단위) rounding of fill prices is deliberately NOT applied here: the KR tick
table is price-band dependent and has changed over time, so encoding it now would be
guessing (principle A). Deferred -- see PHASES.md.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from engine.shared.contracts.entry_decision_schema import EntryAction, EntryDecision
from engine.shared.quant.cost_model import DEFAULT_KR_COST, KrCostModel
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)


class Side(StrEnum):
    BUY = "buy"
    SELL = "sell"


class OrderType(StrEnum):
    MARKET = "market"
    LIMIT = "limit"


class PaperBrokerError(ValueError):
    """Raised when a fill is requested with inputs that violate the broker contract."""


# Per-order slippage above this (bps of price) is a config error, not a market condition (see
# PaperBrokerParams.__post_init__). 500 bps = 5% of price.
_MAX_SANE_SLIPPAGE_BPS = 500.0


@dataclass(frozen=True)
class PaperBrokerParams:
    """KR cash-market fill cost rates for the paper broker.

    Defaults derive field-for-field from the single source ``DEFAULT_KR_COST``
    (``engine.shared.quant.cost_model``) -- same names, same units (commission/tax in % of notional,
    slippage in bps of price) -- so the simulated-fill cost and the forward-verdict net-of-cost
    can never drift apart on their default rates. Still injectable for env-tuning: pass an
    explicit ``PaperBrokerParams(...)`` to ``PaperBroker`` to override any leg.
    """

    slippage_bps: float = DEFAULT_KR_COST.slippage_bps            # adverse slippage on MARKET fills, bps of price
    commission_rate_pct: float = DEFAULT_KR_COST.commission_rate_pct  # both sides, % of notional -- TUNE to broker
    tax_rate_pct: float = DEFAULT_KR_COST.tax_rate_pct            # SELL only (증권거래세), % of notional -- CONFIRM rate

    def __post_init__(self) -> None:
        # Reuse KrCostModel's finite/non-negative contract as the single source of the VALIDATION
        # rule too (not just the default rates): it raises ValueError on nan/inf/negative. An
        # injected env-tuned override must not slip a garbage rate into the paper ledger's net_cash.
        KrCostModel(
            commission_rate_pct=self.commission_rate_pct,
            tax_rate_pct=self.tax_rate_pct,
            slippage_bps=self.slippage_bps,
        )
        # Sanity upper bound on slippage: KrCostModel accepts any non-negative value, but per-order
        # slippage above 500 bps (5% of price) on a KR cash equity is not a market condition — it is
        # an env-tuning mistake (e.g. a percent typed as bps). Fail loud so a fat-fingered override
        # cannot silently poison every simulated fill's net_cash. The default (5 bps) sits far below.
        if self.slippage_bps > _MAX_SANE_SLIPPAGE_BPS:
            raise PaperBrokerError(
                f"slippage_bps {self.slippage_bps} exceeds sane upper bound "
                f"{_MAX_SANE_SLIPPAGE_BPS} (5% of price) — likely a config error"
            )


@dataclass(frozen=True)
class PaperFill:
    """A simulated fill. net_cash_krw is signed cash flow: negative on buy (outflow),
    positive on sell (proceeds net of costs)."""

    run_id: str
    filled_at_utc: str
    symbol: str
    side: Side
    order_type: OrderType
    qty: int
    requested_price: float
    fill_price: float
    slippage_krw: float
    commission_krw: float
    tax_krw: float
    gross_notional_krw: float
    net_cash_krw: float

    def to_dict(self) -> dict[str, Any]:
        return {
            "run_id": self.run_id,
            "filled_at_utc": self.filled_at_utc,
            "symbol": self.symbol,
            "side": self.side.value,
            "order_type": self.order_type.value,
            "qty": self.qty,
            "requested_price": self.requested_price,
            "fill_price": self.fill_price,
            "slippage_krw": self.slippage_krw,
            "commission_krw": self.commission_krw,
            "tax_krw": self.tax_krw,
            "gross_notional_krw": self.gross_notional_krw,
            "net_cash_krw": self.net_cash_krw,
        }


class PaperBroker:
    def __init__(self, params: PaperBrokerParams | None = None) -> None:
        self._p = params or PaperBrokerParams()

    def fill_entry(self, decision: EntryDecision) -> PaperFill:
        """Simulate the BUY for an ENTER_* decision (long-only entry).

        ENTER_NOW / ENTER_SMALL -> MARKET at entry_price + adverse slippage.
        ENTER_LIMIT_PULLBACK     -> LIMIT at limit_price (no slippage).
        """
        if not decision.is_entering:
            raise PaperBrokerError(
                f"fill_entry requires an entering action, got {decision.action.value}"
            )
        # Defense-in-depth: EntryDecision guarantees qty >= 1 for entering actions, but the fill
        # path must not trust an upstream caller that built a decision by another route — a qty of
        # 0/negative/non-int would produce a bogus fill. Guard at the broker seam.
        if not isinstance(decision.qty, int) or decision.qty < 1:
            raise PaperBrokerError(f"fill_entry requires qty >= 1 (int), got {decision.qty!r}")

        if decision.action == EntryAction.ENTER_LIMIT_PULLBACK:
            if decision.limit_price is None:  # contract guarantees this, guard anyway
                raise PaperBrokerError("ENTER_LIMIT_PULLBACK fill requires a limit_price")
            # EntryDecision does not validate limit_price finiteness, so a non-finite/<=0 limit would
            # otherwise flow straight into net_cash (the MARKET path is already guarded by _slip).
            if not math.isfinite(decision.limit_price) or decision.limit_price <= 0:
                raise PaperBrokerError(
                    f"ENTER_LIMIT_PULLBACK fill requires a finite positive limit_price, "
                    f"got {decision.limit_price!r}"
                )
            order_type = OrderType.LIMIT
            requested = decision.limit_price
            fill_price = decision.limit_price
        else:  # ENTER_NOW / ENTER_SMALL
            order_type = OrderType.MARKET
            requested = decision.entry_price
            fill_price = self._slip(decision.entry_price, Side.BUY)

        return self._fill(
            run_id=decision.run_id, symbol=decision.symbol, side=Side.BUY,
            order_type=order_type, qty=decision.qty,
            requested_price=requested, fill_price=fill_price,
        )

    def fill_exit(
        self,
        *,
        run_id: str,
        symbol: str,
        qty: int,
        price: float,
        order_type: OrderType = OrderType.MARKET,
    ) -> PaperFill:
        """Simulate a SELL (exit). MARKET takes adverse (downward) slippage; LIMIT fills
        at `price`. Sell incurs both commission and 증권거래세."""
        if qty < 1:
            raise PaperBrokerError(f"fill_exit requires qty >= 1, got {qty}")
        fill_price = price if order_type == OrderType.LIMIT else self._slip(price, Side.SELL)
        return self._fill(
            run_id=run_id, symbol=symbol, side=Side.SELL,
            order_type=order_type, qty=qty,
            requested_price=price, fill_price=fill_price,
        )

    def _slip(self, price: float, side: Side) -> float:
        if not math.isfinite(price) or price <= 0:
            raise PaperBrokerError(f"invalid fill reference price: {price!r}")
        delta = price * (self._p.slippage_bps / 10_000.0)
        return price + delta if side == Side.BUY else price - delta

    def _fill(
        self,
        *,
        run_id: str,
        symbol: str,
        side: Side,
        order_type: OrderType,
        qty: int,
        requested_price: float,
        fill_price: float,
    ) -> PaperFill:
        gross = qty * fill_price
        commission = gross * (self._p.commission_rate_pct / 100.0)
        tax = gross * (self._p.tax_rate_pct / 100.0) if side == Side.SELL else 0.0
        slippage_krw = abs(fill_price - requested_price) * qty
        if side == Side.BUY:
            net_cash = -(gross + commission)
        else:
            net_cash = gross - commission - tax

        fill = PaperFill(
            run_id=run_id,
            filled_at_utc=utc_now_iso(),
            symbol=symbol,
            side=side,
            order_type=order_type,
            qty=qty,
            requested_price=requested_price,
            fill_price=fill_price,
            slippage_krw=slippage_krw,
            commission_krw=commission,
            tax_krw=tax,
            gross_notional_krw=gross,
            net_cash_krw=net_cash,
        )
        log.info("paper_fill", extra=fill.to_dict())
        return fill
