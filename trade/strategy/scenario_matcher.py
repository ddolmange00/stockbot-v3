"""Build an exhaustive candidate x playbook scenario match set."""
from __future__ import annotations

import hashlib

from trade.levels.level_map import build_structures_below
from trade.shared.contracts.candidate_schema import CandidateItem
from trade.shared.contracts.scenario_match import (
    PredicateRef,
    ScenarioHypothesis,
    ScenarioLeg,
    ScenarioMatchSet,
    ScenarioMatchStatus,
)
from trade.shared.utils.kr_tick import round_to_kr_tick
from trade.strategy.ranking.thesis_classifier import derive_playbook_invalidation
from trade.strategy.scenario_template import LEG2_OFF, TEMPLATE_BY_ID, resolve_scenario_template
from trade.strategy.strategy_spec import resolve_strategy
from trade.strategy.trade_plan import build_trade_plan, resolve_leg2

_HARD_REJECT_GAPS = frozenset({
    "no_setup_no_price", "no_support_zone", "no_entry_level", "degenerate_entry",
    "stale_breakout", "entry_unreachable", "no_stop_level", "rr_below_floor",
    "evidence_conflict",
})


def _stable_id(prefix: str, *parts: str) -> str:
    digest = hashlib.sha256("\x1f".join(parts).encode("utf-8")).hexdigest()[:24]
    return f"{prefix}_{digest}"


def _legs(item: CandidateItem, entry: float, stop: float, template_id: str) -> tuple[ScenarioLeg, ...]:
    template = TEMPLATE_BY_ID[template_id]
    legs = [ScenarioLeg(leg=1, entry_price=entry, source="trade_plan")]
    if template.leg2_policy == LEG2_OFF:
        return tuple(legs)
    structure = next(
        (
            level
            for level in build_structures_below(item.key_levels, anchor=entry)
            if stop < level < entry
        ),
        None,
    )
    span = entry - stop
    range_px = float(round_to_kr_tick(entry - template.leg2_range_frac * span, "down"))
    resolved = resolve_leg2(
        structure=structure, range_frac_px=range_px, lower=stop, upper=entry
    )
    if resolved is not None:
        legs.append(ScenarioLeg(leg=2, entry_price=float(resolved[0]), source=resolved[1]))
    return tuple(legs)


def build_scenario_match_set(
    item: CandidateItem,
    *,
    expires_at: str,
    strategy_revision: str,
) -> ScenarioMatchSet | None:
    evidence = item.candidate_evidence
    if evidence is None:
        return None
    evidence_keys = tuple(dict.fromkeys(
        value for value in (
            evidence.candidate_id,
            evidence.feature_revision,
            evidence.bar_revision,
            evidence.fundamentals_revision,
            evidence.disclosure_revision,
        ) if value is not None
    ))
    outcomes: list[ScenarioHypothesis] = []
    for playbook in item.allowed_playbooks:
        spec = resolve_strategy(playbook)
        template = resolve_scenario_template(
            scan_strategy=item.scan_strategy, primary_playbook=playbook
        )
        revision = f"scenario.v1:{strategy_revision}:{spec.strategy_id if spec else 'unregistered'}:{template.template_id}"
        scenario_id = _stable_id("scn", evidence.candidate_id, playbook, revision)
        thesis_type, invalidation_ids = derive_playbook_invalidation(playbook, item.engine_votes)
        confirmation = tuple(
            PredicateRef(predicate_id=value, evaluator="activation_policy")
            for value in (spec.activation_required if spec else ())
        )
        invalidation = tuple(
            PredicateRef(predicate_id=value, evaluator="invalidation_policy")
            for value in invalidation_ids
        )
        timeout = PredicateRef(
            predicate_id="scenario_not_expired",
            evaluator="expiry_policy",
        )
        freshness = (
            PredicateRef(
                predicate_id="evidence_keys_present",
                evaluator="freshness_policy",
            ),
            PredicateRef(
                predicate_id="pit_cutoff_not_future",
                evaluator="freshness_policy",
            ),
        )
        plan = build_trade_plan(
            playbook,
            item.key_levels,
            item.playbook_levels.get(playbook),
            item.atr_at_scan,
            price=item.capture_price,
            spec=spec,
            scan_strategy=item.scan_strategy,
        ) if spec is not None else None
        rejection_reason: str | None = None
        if spec is None:
            rejection_reason = "unregistered_playbook"
        elif item.scenario_gap_reason == "evidence_conflict":
            rejection_reason = "evidence_conflict"
        elif plan is None or plan.entry_anchor is None or plan.plan_stop is None:
            rejection_reason = (plan.gap_reason if plan is not None else None) or "no_entry_or_stop_coords"
        elif plan.gap_reason in _HARD_REJECT_GAPS:
            rejection_reason = plan.gap_reason
        supported = rejection_reason is None
        entry = plan.entry_anchor if plan is not None else None
        stop = plan.plan_stop if plan is not None else None
        legs = (
            _legs(item, float(entry), float(stop), template.template_id)
            if supported and entry is not None and stop is not None else ()
        )
        outcomes.append(ScenarioHypothesis(
            scenario_id=scenario_id,
            revision=revision,
            candidate_id=evidence.candidate_id,
            scan_run_id=evidence.scan_run_id,
            symbol=item.symbol,
            playbook=playbook,
            strategy_id=spec.strategy_id if spec else None,
            strategy_revision=strategy_revision,
            template_id=template.template_id if spec else None,
            status=ScenarioMatchStatus.SUPPORTED if supported else ScenarioMatchStatus.REJECTED,
            confirmation=confirmation,
            invalidation=invalidation,
            timeout=timeout,
            freshness=freshness,
            entry=entry,
            stop=stop,
            target=plan.target if plan is not None else None,
            rr=plan.rr if plan is not None else None,
            basis=plan.basis if plan is not None else None,
            legs=legs,
            evidence_keys=evidence_keys,
            pit_cutoff=evidence.pit_cutoff,
            valid_until=expires_at,
            rejection_reason=rejection_reason,
            rejection_evidence=(f"thesis_type:{thesis_type}",) if rejection_reason else (),
        ))
    return ScenarioMatchSet(
        match_set_id=_stable_id(
            "sms", evidence.candidate_id, strategy_revision, *item.allowed_playbooks
        ),
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        symbol=item.symbol,
        evaluated_playbooks=tuple(item.allowed_playbooks),
        outcomes=tuple(outcomes),
    )
