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
logic. Its DEFAULTS now derive from the single source trade.shared.quant.cost_model.DEFAULT_KR_COST,
so the paper fill path and the v3_discord forward-verdict net-of-cost path (reject_tracker /
tag_verdict / multi_horizon) cannot silently drift onto different cost assumptions. They are
still conservative placeholders to TUNE to your broker and to confirm against the current
statutory 증권거래세율 -- tune by editing KrCostModel's defaults (both paths move together) or
by injecting an explicit PaperBrokerParams override here. They are not authoritative quoted
rates.

Synthetic MARKET fill price is a SINGLE SOURCE here: ``market_fill_price`` maps a caller-supplied
reference price to a slipped (adverse) fill and — when ``align_tick`` is on — snaps it to the KR
호가단위 grid (buy rounds UP to the next ask tick, sell rounds DOWN to the next bid tick, both
conservative). The slippage fraction is spread-/size-aware when the caller passes live-quote spread
and size context (``spread_bps`` / ``notional`` / ``adv`` / ``sigma_daily_bps``), otherwise it falls
back to the flat ``slippage_bps`` rate. The shadow lifecycle (counterfactual fills) and the paper
loop both route through this ONE primitive so they can never drift onto different fill geometry.
PaperBroker still watches NO market data itself — the caller extracts spread/size from its snapshot
and hands in scalars, keeping the broker a pure, deterministic mapper.

``align_tick`` defaults OFF (bare arithmetic contexts / unit fills round nothing); a live-faithful
caller (shadow with slippage on) constructs the broker with ``align_tick=True``.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from stockbot.markets.kr.cost_model import DEFAULT_KR_COST, KrCostModel
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.shared.contracts.entry_decision_schema import EntryAction, EntryDecision
from stockbot.shared.quant.slippage import DEFAULT_SIZE_AWARE_SLIPPAGE, size_aware_slippage_bps
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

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
    (``trade.shared.quant.cost_model``) -- same names, same units (commission/tax in % of notional,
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
    def __init__(
        self,
        params: PaperBrokerParams | None = None,
        *,
        apply_slippage: bool = True,
        align_tick: bool = False,
    ) -> None:
        self._p = params or PaperBrokerParams()
        # apply_slippage=False -> fills at the reference price (byte-identical baseline / test isolation).
        # align_tick=True      -> snap the slipped fill to the KR 호가단위 grid (live-faithful callers).
        self._apply_slippage = bool(apply_slippage)
        self._align_tick = bool(align_tick)

    def market_fill_price(
        self,
        reference_price: float,
        side: Side,
        *,
        spread_bps: float | None = None,
        notional: float | None = None,
        adv: float | None = None,
        sigma_daily_bps: float | None = None,
    ) -> float:
        """Synthetic MARKET fill price = reference + adverse slippage [+ KR tick align]. SINGLE SOURCE.

        BUY fills higher, SELL fills lower (slippage adverse to the trade). ``apply_slippage=False``
        returns the reference unchanged. When ``align_tick`` is on the slipped price is snapped to the
        KR grid (buy UP, sell DOWN — conservative); a non-finite/<=0 slipped value skips alignment
        defensively (``round_to_kr_tick`` raises on those). Callers validate the reference upstream.
        """
        frac = self._slippage_frac(
            spread_bps, notional=notional, adv=adv, sigma_daily_bps=sigma_daily_bps
        )
        raw = reference_price * (1.0 + frac) if side == Side.BUY else reference_price * (1.0 - frac)
        if not self._align_tick:
            return raw
        if not (math.isfinite(raw) and raw > 0.0):
            return raw
        return float(round_to_kr_tick(raw, "up" if side == Side.BUY else "down"))

    def _slippage_frac(
        self,
        spread_bps: float | None,
        *,
        notional: float | None = None,
        adv: float | None = None,
        sigma_daily_bps: float | None = None,
    ) -> float:
        """MARKET one-side slippage fraction (0..). apply_slippage=False -> 0. With a live spread it is
        half-spread + Almgren taker impact; with a valid size context (notional/adv/sigma) it adds the
        Bouchaud √(Q/ADV) size term via ``size_aware_slippage_bps`` (same primitive the allocator sizing
        cap uses -> fill and cap share one impact contract). No quote -> flat ``slippage_bps`` fallback;
        size context requested but ADV/sigma missing -> half-spread+taker fallback (honestly logged)."""
        if not self._apply_slippage:
            return 0.0
        if spread_bps is None:
            if notional is not None:  # size term requested but quote missing -> flat (size-independent) fallback
                log.debug("paper_size_slip_no_quote", extra={"notional": notional})
            return self._p.slippage_bps / 10_000.0
        _size_ok = (
            notional is not None and adv is not None and sigma_daily_bps is not None
            and math.isfinite(notional) and notional >= 0.0
            and math.isfinite(adv) and adv > 0.0
            and math.isfinite(sigma_daily_bps) and sigma_daily_bps >= 0.0
        )
        if _size_ok:
            bps = size_aware_slippage_bps(
                notional=notional, adv=adv, sigma_daily_bps=sigma_daily_bps,
                spread_bps=spread_bps, is_market_order=True,
            )
        else:
            if notional is not None:  # size term requested but ADV/sigma missing -> half-spread+taker fallback
                log.debug("paper_size_slip_no_adv", extra={"notional": notional, "adv": adv})
            bps = spread_bps / 2.0 + DEFAULT_SIZE_AWARE_SLIPPAGE.taker_impact_bps
        return bps / 10_000.0

    def fill_entry(
        self,
        decision: EntryDecision,
        *,
        spread_bps: float | None = None,
        notional: float | None = None,
        adv: float | None = None,
        sigma_daily_bps: float | None = None,
    ) -> PaperFill:
        """Simulate the BUY for an ENTER_* decision (long-only entry).

        ENTER_NOW / ENTER_SMALL -> MARKET at entry_price + adverse slippage.
        ENTER_LIMIT_PULLBACK     -> LIMIT at limit_price (no slippage).

        Optional ``spread_bps``/``notional``/``adv``/``sigma_daily_bps`` feed the spread-/size-aware
        slippage of the MARKET path (defaults -> flat ``slippage_bps``, backward-compatible).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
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
            if not math.isfinite(decision.entry_price) or decision.entry_price <= 0:
                raise PaperBrokerError(f"invalid fill reference price: {decision.entry_price!r}")
            fill_price = self.market_fill_price(
                decision.entry_price, Side.BUY,
                spread_bps=spread_bps, notional=notional, adv=adv, sigma_daily_bps=sigma_daily_bps,
            )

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
        spread_bps: float | None = None,
        notional: float | None = None,
        adv: float | None = None,
        sigma_daily_bps: float | None = None,
    ) -> PaperFill:
        """Simulate a SELL (exit). MARKET takes adverse (downward) slippage; LIMIT fills
        at `price`. Sell incurs both commission and 증권거래세.

        Optional ``spread_bps``/``notional``/``adv``/``sigma_daily_bps`` feed the spread-/size-aware
        slippage of the MARKET path (defaults -> flat ``slippage_bps``, backward-compatible)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if qty < 1:
            raise PaperBrokerError(f"fill_exit requires qty >= 1, got {qty}")
        if order_type == OrderType.LIMIT:
            fill_price = price
        else:
            if not math.isfinite(price) or price <= 0:
                raise PaperBrokerError(f"invalid fill reference price: {price!r}")
            fill_price = self.market_fill_price(
                price, Side.SELL,
                spread_bps=spread_bps, notional=notional, adv=adv, sigma_daily_bps=sigma_daily_bps,
            )
        return self._fill(
            run_id=run_id, symbol=symbol, side=Side.SELL,
            order_type=order_type, qty=qty,
            requested_price=price, fill_price=fill_price,
        )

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
