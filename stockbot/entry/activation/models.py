"""Data models and the condition interface for the ActivationEngine.

State machine (per architecture.md):
    CONTEXT_ONLY        candidate just loaded; not yet evaluated.
    ACTIVATION_PENDING  one or more required conditions not met -> keep watching.
    ACTIVATED           every activation_required condition passed.

A candidate's `activation_required` (from candidate.v1) names exactly which conditions
gate THIS candidate.  The engine evaluates only those; conditions not listed are irrelevant
for that candidate.

ConditionOutcome is tri-state on purpose: NA (data unavailable / condition not wired) must be
distinguishable from FAIL so we never silently treat "couldn't check" as "checked and ok".
Both NA and FAIL keep the candidate in ACTIVATION_PENDING -- only an all-PASS set activates.
"""
from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import StrEnum
from typing import Protocol, runtime_checkable


class ActivationState(StrEnum):
    CONTEXT_ONLY = "context_only"
    ACTIVATION_PENDING = "activation_pending"
    ACTIVATED = "activated"


class ConditionOutcome(StrEnum):
    PASS = "pass"
    FAIL = "fail"
    NA = "na"  # data unavailable or condition not wired -- never counts as a pass


@dataclass(frozen=True)
class ActivationContext:
    """Inputs an activation evaluation needs.

    `candidate_type` is the PRIMARY type (candidate.v1 carries a tuple; the loader picks the
    first as primary) -- it drives both RVOL normalization and SOFT_ZONE corroboration selection.

    `signals` is a free-form map of live market metrics keyed by name.  Individual conditions
    read what they need from it; this seam lets conditions stay pluggable without the context
    enumerating every future field.  The data layer (Phase 3 wiring) populates it.

    `tier` is the market-cap tier (mega/large/mid/small/micro), a categorical that cannot live in
    the float-valued `signals` map.  Tier-sensitive gates (spread_ok, vwap_control) read it; it
    mirrors the RiskSizer tier string so the two stay on one vocabulary.  Defaults to "large".
    """

    symbol: str
    candidate_type: str
    activation_required: tuple[str, ...]
    #: DK-18 S3: ``get_rvol`` 의 **RAW Optional** 그대로. None = 생산자 부재(측정 불가). 구 호출부는
    #: ``_finite_or_zero`` 로 0.0 을 넘겼는데, 그러면 "생산자 없음"과 "거래량 0"이 "RVOL 이 낮다"로
    #: 뭉개져 WEAK 로 강등됐다(invalidation 평가기는 같은 footgun 을 이미 막고 있었다 —
    #: :func:`stockbot.scenario.invalidation._eval_rvol`). 두 축이 같은 규율을 쓰도록 통일한다.
    raw_rvol: float | None
    signals: Mapping[str, float] = field(default_factory=dict)
    tier: str = "large"


@dataclass(frozen=True)
class ActivationResult:
    state: ActivationState
    outcomes: dict[str, ConditionOutcome]
    unmet: tuple[str, ...]  # HARD-blocking conditions that did not PASS (keep candidate PENDING)
    rvol_band: str | None  # the RvolBand value when rvol_confirm was gated, else None
    # Soft-gated conditions that did NOT pass but were configured non-blocking (e.g. the regime
    # gate in paper data-gathering): they do NOT keep the candidate PENDING, but are recorded so an
    # entry made despite them is honest ("entered in a down regime"). Default () = no soft gating.
    soft_unmet: tuple[str, ...] = ()

    @property
    def activated(self) -> bool:
        return self.state is ActivationState.ACTIVATED


@runtime_checkable
class ActivationCondition(Protocol):
    """A pluggable check for a single activation condition.

    Implementations read what they need from ActivationContext.signals (or its typed fields)
    and return a tri-state outcome.  rvol_confirm is handled specially inside the engine
    (it is tri-band, not a plain pass/fail) and is NOT supplied through this interface.
    """

    name: str

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome: ...
