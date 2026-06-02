"""Specialist engine runner — Phase 1 stubs.

Real ORB / VWAP / breakout engines are Phase 2+.
Stubs return plausible scores based on bar data only.
"""
from __future__ import annotations

from collections.abc import Callable

from v3_discord.scanner.models import ClassifiedCandidate, SpecialistVote
from v3_discord.scanner.specialists.adapters import (
    gapdown_reclaim_engine,
    oversold_reversal_engine,
    vcp_engine,
)

EngineFunc = Callable[[ClassifiedCandidate], SpecialistVote]


def run_specialist(engine_name: str, classified: ClassifiedCandidate) -> SpecialistVote:
    """Run named specialist engine, falling back to stub if unregistered."""
    handler = _ENGINES.get(engine_name, _stub_engine)
    return handler(classified)


def run_all_specialists(engines: list[str], classified: ClassifiedCandidate) -> list[SpecialistVote]:
    return [run_specialist(e, classified) for e in engines]


# ---------------------------------------------------------------------------
# Implemented engines (Phase 1)
# ---------------------------------------------------------------------------

def _liquidity_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    bar = classified.scout.bar
    cap_score = min(bar.market_cap_krw / 1e13 * 100.0, 100.0)
    avg_vol_score = min(bar.avg_volume_20 / 1_000_000_000 * 10.0, 100.0)  # 100B KRW = 100
    liq_score = round((cap_score + avg_vol_score) / 2.0, 1)
    risk_flags = ["low_liquidity"] if liq_score < 20.0 else []
    return SpecialistVote(
        engine_name="liquidity_engine",
        family_scores={"liquidity": liq_score},
        votes=["LIQUIDITY_ASSESSED"],
        key_levels={},
        activation_conditions=["spread_ok"],
        risk_flags=risk_flags,
        allowed_playbooks=[],
    )


def _regime_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    # Phase 1 stub — real regime needs market-wide index data
    return SpecialistVote(
        engine_name="regime_engine",
        family_scores={"regime": 50.0},
        votes=["REGIME_NEUTRAL_STUB"],
        key_levels={},
        activation_conditions=["market_regime_ok"],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _stub_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Generic stub for unregistered engines."""
    bar = classified.scout.bar
    return SpecialistVote(
        engine_name="stub",
        family_scores={
            "volume": min(classified.scout.rvol_score, 80.0),
            "trend": 50.0,
            "level": classified.scout.level_proximity_score,
            "event": 30.0,
            "risk": 30.0,
            "playbook": 40.0,
        },
        votes=["STUB_PHASE1"],
        key_levels={
            k: v for k, v in {
                "prior_high": bar.prior_high,
                "prior_low": bar.prior_low,
                "vwap": bar.vwap,
            }.items() if v is not None
        },
        activation_conditions=["rvol_confirm", "spread_ok"],
        risk_flags=[],
        allowed_playbooks=[],
    )


_ENGINES: dict[str, EngineFunc] = {
    "liquidity_engine": _liquidity_engine,
    "regime_engine": _regime_engine,
    # Daily-structure archetype detectors (A-0). Routed only when daily history is
    # attached (see engine_router._DAILY_STRUCTURE_ENGINES). Explicit registration is
    # mandatory: an unregistered name silently falls back to _stub_engine, which would
    # fabricate synthetic family scores.
    "vcp_engine": vcp_engine,
    "oversold_reversal_engine": oversold_reversal_engine,
    "gapdown_reclaim_engine": gapdown_reclaim_engine,
    # orb_engine, vwap_engine, momentum_engine etc. → Phase 2+
}
