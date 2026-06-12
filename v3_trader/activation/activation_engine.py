"""ActivationEngine -- promotes a watch candidate to ACTIVATED when its required conditions pass.

Scope (Q2 decision: state machine + condition interface): this module owns the state transition
and the orchestration of pluggable conditions.  The 8 non-RVOL conditions are injected as
ActivationCondition objects (real implementations land later, with thresholds from the Quant
Researcher); rvol_confirm is wired here to the RvolBandClassifier because it is tri-band.

rvol_confirm resolution:
    CONFIRMED  -> PASS
    WEAK       -> FAIL
    SOFT_ZONE  -> PASS only if this candidate_type's corroboration condition also PASSes;
                  otherwise FAIL.  The corroboration condition is chosen per candidate_type
                  (대표님 decision) and supplied via `corroboration_map`.  When no corroboration
                  is configured for a type, a SOFT_ZONE RVOL cannot self-confirm -> FAIL
                  (conservative: filter junk first, never inflate a borderline signal).

State decision: ACTIVATED iff every condition in activation_required is PASS; any FAIL or NA
keeps the candidate in ACTIVATION_PENDING.
"""
from __future__ import annotations

from collections.abc import Mapping

from common.utils.logging import get_logger
from v3_trader.activation.models import (
    ActivationCondition,
    ActivationContext,
    ActivationResult,
    ActivationState,
    ConditionOutcome,
)
from v3_trader.activation.rvol_band import RvolBand, RvolBandClassifier

log = get_logger(__name__)

_RVOL_CONFIRM = "rvol_confirm"


class ActivationEngine:
    def __init__(
        self,
        rvol_classifier: RvolBandClassifier,
        conditions: Mapping[str, ActivationCondition],
        corroboration_map: Mapping[str, str],
        soft_conditions: frozenset[str] = frozenset(),
    ) -> None:
        """
        Args:
            rvol_classifier: drives the rvol_confirm tri-band.
            conditions: name -> ActivationCondition for the 8 non-RVOL conditions.
            corroboration_map: candidate_type -> condition name used to confirm a SOFT_ZONE RVOL.
            soft_conditions: condition names treated as NON-BLOCKING — a FAIL/NA on one of these
                does NOT keep the candidate PENDING; it is recorded in ``soft_unmet`` instead. Used
                for paper-only regime data-gathering (e.g. {"kospi_trend_ok"} → enter in down markets
                so forward edge accrues across regimes). Default frozenset() = current strict gating
                (every required condition hard-blocks), so existing callers are unchanged.
        """
        self._rvol = rvol_classifier
        self._conditions = dict(conditions)
        self._corroboration = dict(corroboration_map)
        self._soft_conditions = frozenset(soft_conditions)

    def evaluate(self, ctx: ActivationContext) -> ActivationResult:
        outcomes: dict[str, ConditionOutcome] = {}
        rvol_band: str | None = None

        for name in ctx.activation_required:
            if name == _RVOL_CONFIRM:
                outcome, rvol_band = self._eval_rvol_confirm(ctx)
                outcomes[name] = outcome
            else:
                outcomes[name] = self._eval_plain(name, ctx)

        not_passing = tuple(
            name for name in ctx.activation_required
            if outcomes[name] is not ConditionOutcome.PASS
        )
        # Split the failures: soft-gated conditions do NOT block activation (recorded for honesty);
        # everything else hard-blocks. With no soft_conditions configured, soft_unmet is empty and
        # ``unmet`` == every non-PASS condition (identical to the prior strict behaviour).
        unmet = tuple(n for n in not_passing if n not in self._soft_conditions)
        soft_unmet = tuple(n for n in not_passing if n in self._soft_conditions)
        state = (
            ActivationState.ACTIVATED if not unmet
            else ActivationState.ACTIVATION_PENDING
        )

        log.info(
            "activation_evaluated",
            extra={
                "symbol": ctx.symbol,
                "candidate_type": ctx.candidate_type,
                "state": state.value,
                "unmet": list(unmet),
                "soft_unmet": list(soft_unmet),
                "rvol_band": rvol_band,
            },
        )
        return ActivationResult(
            state=state,
            outcomes=outcomes,
            unmet=unmet,
            rvol_band=rvol_band,
            soft_unmet=soft_unmet,
        )

    # ------------------------------------------------------------------ #
    # condition resolution
    # ------------------------------------------------------------------ #

    def _eval_plain(self, name: str, ctx: ActivationContext) -> ConditionOutcome:
        cond = self._conditions.get(name)
        if cond is None:
            log.error(
                "activation_condition_not_wired",
                extra={"condition": name, "symbol": ctx.symbol, "outcome": "NA"},
            )
            return ConditionOutcome.NA
        return cond.evaluate(ctx)

    def _eval_rvol_confirm(
        self, ctx: ActivationContext
    ) -> tuple[ConditionOutcome, str]:
        result = self._rvol.classify(ctx.raw_rvol, ctx.candidate_type)
        band = result.band

        if band is RvolBand.CONFIRMED:
            return ConditionOutcome.PASS, band.value
        if band is RvolBand.WEAK:
            return ConditionOutcome.FAIL, band.value

        # SOFT_ZONE -> needs the candidate_type's corroboration condition.
        corr_name = self._corroboration.get(ctx.candidate_type)
        if corr_name is None:
            log.info(
                "activation_rvol_soft_zone_no_corroboration",
                extra={
                    "symbol": ctx.symbol,
                    "candidate_type": ctx.candidate_type,
                    "outcome": "FAIL",
                },
            )
            return ConditionOutcome.FAIL, band.value

        corr_outcome = self._eval_plain(corr_name, ctx)
        confirmed = corr_outcome is ConditionOutcome.PASS
        log.info(
            "activation_rvol_soft_zone_corroboration",
            extra={
                "symbol": ctx.symbol,
                "candidate_type": ctx.candidate_type,
                "corroboration_condition": corr_name,
                "corroboration_outcome": corr_outcome.value,
                "rvol_confirm": "PASS" if confirmed else "FAIL",
            },
        )
        return (ConditionOutcome.PASS if confirmed else ConditionOutcome.FAIL), band.value
