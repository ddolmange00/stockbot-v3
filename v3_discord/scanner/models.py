"""Internal scanner pipeline data models.

Private to v3_discord/scanner/. Never import these from v3_trader.
"""
from __future__ import annotations

from dataclasses import dataclass


@dataclass
class BarData:
    """Per-symbol market data enriched with computed indicators."""
    symbol: str
    trading_date: str
    open: float
    high: float
    low: float
    close: float
    volume: int
    market_cap_krw: float
    avg_volume_20: float  # 20-day avg daily volume
    atr_14: float  # 14-day Average True Range
    rvol: float  # relative volume = volume / avg_volume_20

    prior_high: float | None = None
    prior_low: float | None = None
    vwap: float | None = None
    premarket_high: float | None = None
    premarket_low: float | None = None


@dataclass
class ScoutResult:
    """Symbol that passed cheap scout threshold."""
    symbol: str
    bar: BarData
    scout_score: float  # 0-100
    rvol_score: float
    level_proximity_score: float


@dataclass
class ClassifiedCandidate:
    """Scout result with assigned candidate types."""
    scout: ScoutResult
    candidate_types: list[str]


@dataclass
class SpecialistVote:
    """One specialist engine's assessment."""
    engine_name: str
    family_scores: dict[str, float]  # only families this engine covers
    votes: list[str]
    key_levels: dict[str, float]
    activation_conditions: list[str]
    risk_flags: list[str]
    allowed_playbooks: list[str]


@dataclass
class ScoredCandidate:
    """ClassifiedCandidate after specialist engines have run."""
    classified: ClassifiedCandidate
    specialist_votes: list[SpecialistVote]


@dataclass
class RankedCandidate:
    """Final ranked candidate ready for CandidateFile serialization."""
    scored: ScoredCandidate
    rank: int
    context_score: float
    intraday_potential_score: float
    swing_context_score: float
    engine_family_scores: dict[str, float]
    engine_votes: list[str]
    key_levels: dict[str, float]
    activation_conditions: list[str]
    risk_flags: list[str]
    allowed_playbooks: list[str]
