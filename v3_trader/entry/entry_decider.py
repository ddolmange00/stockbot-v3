"""EntryDecider -- maps (ActivationResult + trigger + RiskResult + SizingResult) to an EntryDecision.

This is the RISK_CHECK -> action node of the state flow
(architecture.md: ARMED -> WATCH_TRIGGER/QUEUE_PULLBACK -> TRIGGERED -> RISK_CHECK
-> ENTER_*). It owns NO market-data watching: the trigger decision (did the level
fire? immediate vs pullback?) is the watcher layer's job and arrives as a
`TriggerIntent`. EntryDecider is a pure, deterministic mapper -- same inputs,
same EntryDecision -- so it is fully unit-testable without a price feed.

Decision precedence (architecture rule H -- enumerate before computing):

  1. RiskResult.hard_block set        -> BLOCK   (hard_block code carried)
  2. activation not ACTIVATED         -> REJECT  (unmet conditions in reason)
  3. trigger == WATCH                 -> WATCH_TRIGGER   (armed, still watching)
  4. trigger == QUEUE                 -> QUEUE_PULLBACK  (live pullback queue; needs target)
  5. sizing not sizable (qty < 1)     -> REJECT  (sizer reason carried)
  6. trigger == PULLBACK_LIMIT        -> ENTER_LIMIT_PULLBACK (needs limit_price)
  7. trigger == IMMEDIATE             -> ENTER_NOW | ENTER_SMALL

The ENTER_NOW vs ENTER_SMALL split is the RiskScoreTracker dynamic threshold
(memory feedback-adaptive-thresholds): risk_score at/below the rolling percentile
-> full size (ENTER_NOW); above it -> reduced size (ENTER_SMALL). The caller
supplies the live threshold so the regime adaptation lives in one place
(the tracker), not duplicated here. small_size_fraction is a reasoned convention
(half size), NOT a market threshold -- expose via env and tune.

We ALSO downsize when RiskResult.rr_checked is False: the RiskResult contract
(risk/models.py) mandates that a skipped R:R check be treated as uncertain.  We
honor that by entering reduced rather than full -- never blocking by rule
(feedback-sl-philosophy), but never entering full size on an unverified R:R.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

from engine.activation.activation.models import ActivationResult
from engine.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import utc_now_iso
from v3_trader.position.risk_sizer import SizingResult
from v3_trader.risk.models import RiskResult

log = get_logger(__name__)


class TriggerIntent(StrEnum):
    """What the watcher layer observed for an ACTIVATED, armed candidate."""

    IMMEDIATE = "immediate"          # entry level fired now -> enter at market
    PULLBACK_LIMIT = "pullback_limit"  # enter via resting limit on a pullback
    QUEUE = "queue"                  # not triggered; keep a live pullback queue
    WATCH = "watch"                  # armed, no trigger yet; keep watching


@dataclass(frozen=True)
class DeciderParams:
    small_size_fraction: float = 0.5  # ENTER_SMALL size vs full; reasoned default, NOT V2

    def __post_init__(self) -> None:
        # P3-1: env-tunable. 0이면 ENTER_SMALL이 math.floor(qty*0)=0주(silent REJECT), >1이면
        # downsize가 아니라 확대(무의미). boot에서 fail-loud; 기본 0.5는 통과.
        if not (math.isfinite(self.small_size_fraction) and 0.0 < self.small_size_fraction <= 1.0):
            raise ValueError(
                f"DeciderParams.small_size_fraction must be in (0, 1], got {self.small_size_fraction!r}"
            )


class EntryDecider:
    def __init__(self, params: DeciderParams | None = None) -> None:
        self._p = params or DeciderParams()

    def decide(
        self,
        *,
        run_id: str,
        trading_date: str,
        symbol: str,
        activation: ActivationResult,
        trigger: TriggerIntent,
        risk: RiskResult,
        sizing: SizingResult,
        entry_price: float,
        enter_small_threshold: float,
        limit_price: float | None = None,
    ) -> EntryDecision:
        """Produce the EntryDecision. `limit_price` is required for PULLBACK_LIMIT/QUEUE."""
        decided_at = utc_now_iso()
        soft_codes = tuple(p.code.value for p in risk.soft_penalties)

        # 1. hard block always wins (kill switch, missing SL, duplicate, daily loss, ...)
        if risk.hard_block is not None:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.BLOCK,
                reason=risk.hard_block_reason or risk.hard_block.value,
                qty=0, entry_price=entry_price, stop_loss=None, limit_price=None,
                per_share_risk=0.0, risk_amount_krw=0.0, risk=risk,
                soft_codes=soft_codes, activation=activation,
                hard_block=risk.hard_block.value,
            )

        # 2. activation gate: not ACTIVATED -> no trade this evaluation
        if not activation.activated:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                reason=f"activation_not_met: unmet={list(activation.unmet)}",
                qty=0, entry_price=entry_price, stop_loss=None, limit_price=None,
                per_share_risk=0.0, risk_amount_krw=0.0, risk=risk,
                soft_codes=soft_codes, activation=activation, hard_block=None,
            )

        # 3/4. activated but no live trigger -> stay in the watch/queue state
        if trigger == TriggerIntent.WATCH:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.WATCH_TRIGGER,
                reason="armed_watching", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=None, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None,
            )
        if trigger == TriggerIntent.QUEUE:
            if limit_price is None:
                raise ValueError("QUEUE trigger requires a limit_price (pullback target)")
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.QUEUE_PULLBACK,
                reason="queued_for_pullback", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=limit_price, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None,
            )

        # 5. a live trigger needs a sizable position
        if not sizing.sizable:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                reason=f"not_sizable: {sizing.reason}", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=None, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None,
            )

        # 5b. consistency guard: the sizer's stop must sit below the entry_price we were
        # handed.  This holds by construction when entry_price matches the price the sizer
        # used, but the two arrive as independent args -- a mismatched caller would otherwise
        # trip EntryDecision.__post_init__ mid-loop.  Convert that latent crash into a no-trade.
        if sizing.stop_loss is None or sizing.stop_loss >= entry_price:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                reason="stop_not_below_entry", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=None, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None,
            )

        # 6/7. ENTER.  Reduce size when risk_score exceeds the dynamic threshold OR when the
        # R:R check was skipped (RiskResult contract: rr_checked=False MUST be treated as
        # uncertain -- we downsize rather than enter full, never block by rule per
        # feedback-sl-philosophy).
        high_risk = risk.risk_score > enter_small_threshold
        rr_uncertain = not risk.rr_checked
        reduced = high_risk or rr_uncertain
        qty = sizing.qty
        if reduced:
            qty = math.floor(sizing.qty * self._p.small_size_fraction)
            if qty < 1:
                # half of a 1-share position rounds to 0 -> nothing to enter
                return self._build(
                    run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                    reason="enter_small_below_one_share", qty=0, entry_price=entry_price,
                    stop_loss=None, limit_price=None, per_share_risk=0.0,
                    risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                    activation=activation, hard_block=None,
                )

        realized_risk = qty * sizing.per_share_risk
        if trigger == TriggerIntent.PULLBACK_LIMIT:
            if limit_price is None:
                raise ValueError("PULLBACK_LIMIT trigger requires a limit_price")
            action = EntryAction.ENTER_LIMIT_PULLBACK
        else:  # IMMEDIATE
            action = EntryAction.ENTER_SMALL if reduced else EntryAction.ENTER_NOW

        if not reduced:
            reason = "full_size"
        elif high_risk and rr_uncertain:
            reason = "reduced_size_high_risk_score_rr_unchecked"
        elif rr_uncertain:
            reason = "reduced_size_rr_unchecked"
        else:
            reason = "reduced_size_high_risk_score"

        return self._build(
            run_id, decided_at, trading_date, symbol, action,
            reason=reason,
            qty=qty, entry_price=entry_price, stop_loss=sizing.stop_loss,
            limit_price=(limit_price if action == EntryAction.ENTER_LIMIT_PULLBACK else None),
            per_share_risk=sizing.per_share_risk, risk_amount_krw=realized_risk,
            risk=risk, soft_codes=soft_codes, activation=activation, hard_block=None,
        )

    def _build(
        self,
        run_id: str,
        decided_at: str,
        trading_date: str,
        symbol: str,
        action: EntryAction,
        *,
        reason: str,
        qty: int,
        entry_price: float,
        stop_loss: float | None,
        limit_price: float | None,
        per_share_risk: float,
        risk_amount_krw: float,
        risk: RiskResult,
        soft_codes: tuple,
        activation: ActivationResult,
        hard_block: str | None,
    ) -> EntryDecision:
        decision = EntryDecision(
            schema_version=SCHEMA_VERSION,
            run_id=run_id,
            decided_at_utc=decided_at,
            trading_date=trading_date,
            symbol=symbol,
            action=action,
            reason=reason,
            qty=qty,
            entry_price=entry_price,
            stop_loss=stop_loss,
            limit_price=limit_price,
            per_share_risk=per_share_risk,
            risk_amount_krw=risk_amount_krw,
            risk_score=risk.risk_score,
            rr_checked=risk.rr_checked,
            hard_block=hard_block,
            soft_penalty_codes=soft_codes,
            activation_state=activation.state.value,
            rvol_band=activation.rvol_band,
        )
        log.info("entry_decision", extra=decision.to_dict())
        return decision
