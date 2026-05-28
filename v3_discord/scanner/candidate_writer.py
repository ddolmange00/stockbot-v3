"""Write ranked candidates as candidate.v1 JSON to shared/candidates/."""
from __future__ import annotations

from pathlib import Path

from common.contracts.candidate_schema import (
    ACTIVATION_CONDITIONS,
    PLAYBOOKS,
    RISK_FLAGS,
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from common.utils.atomic_json import write_json
from common.utils.time_utils import candidate_expires_at, utc_now_iso
from v3_discord.scanner.models import RankedCandidate


def write_candidate_file(
    ranked: list[RankedCandidate],
    trading_date: str,
    market: str,
    scan_mode: str,
    data_quality: DataQuality,
    output_dir: Path,
    top_n: int = 10,
    expires_hours_from_open: float = 7.0,
) -> Path:
    """Build CandidateFile and atomic-write to output_dir.

    Returns the Path of the written file.
    Raises AtomicWriteError on write failure.
    """
    output_dir.mkdir(parents=True, exist_ok=True)

    items = [_to_candidate_item(r) for r in ranked[:top_n]]

    candidate_file = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market=market,
        scan_mode=scan_mode,
        created_at_utc=utc_now_iso(),
        expires_at=candidate_expires_at(trading_date, expires_hours_from_open),
        data_quality=data_quality,
        candidates=tuple(items),
    )

    filename = f"{market}_{scan_mode}_{trading_date}.json"
    dest = output_dir / filename
    write_json(dest, candidate_file.to_dict())
    return dest


def _to_candidate_item(ranked: RankedCandidate) -> CandidateItem:
    bar = ranked.scored.classified.scout.bar

    key_levels = KeyLevels(
        prior_high=ranked.key_levels.get("prior_high") or bar.prior_high,
        prior_low=ranked.key_levels.get("prior_low") or bar.prior_low,
        premarket_high=ranked.key_levels.get("premarket_high") or bar.premarket_high,
        premarket_low=ranked.key_levels.get("premarket_low") or bar.premarket_low,
        support=ranked.key_levels.get("support"),
        resistance=ranked.key_levels.get("resistance"),
        vwap=ranked.key_levels.get("vwap") or bar.vwap,
        orb_high=ranked.key_levels.get("orb_high"),
        orb_low=ranked.key_levels.get("orb_low"),
    )

    efs = ranked.engine_family_scores
    engine_family_scores = EngineFamilyScores(
        liquidity=efs.get("liquidity", 0.0),
        volume=efs.get("volume", 0.0),
        trend=efs.get("trend", 0.0),
        level=efs.get("level", 0.0),
        event=efs.get("event", 0.0),
        regime=efs.get("regime", 0.0),
        risk=efs.get("risk", 0.0),
        playbook=efs.get("playbook", 0.0),
    )

    # Filter to valid schema values only
    valid_activation = [c for c in ranked.activation_conditions if c in ACTIVATION_CONDITIONS]
    valid_risk_flags = [f for f in ranked.risk_flags if f in RISK_FLAGS]
    valid_playbooks = [p for p in ranked.allowed_playbooks if p in PLAYBOOKS]

    return CandidateItem(
        symbol=bar.symbol,
        rank=ranked.rank,
        context_score=ranked.context_score,
        intraday_potential_score=ranked.intraday_potential_score,
        swing_context_score=ranked.swing_context_score,
        candidate_types=tuple(ranked.scored.classified.candidate_types),
        engine_family_scores=engine_family_scores,
        allowed_playbooks=tuple(valid_playbooks),
        key_levels=key_levels,
        activation_required=tuple(valid_activation),
        risk_flags=tuple(valid_risk_flags),
        engine_votes=tuple(ranked.engine_votes),
    )
