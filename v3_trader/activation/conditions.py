"""The eight non-RVOL activation conditions.

Each condition is a pluggable ActivationCondition (see models.py): it reads the metrics it needs
from ActivationContext.signals (plus the categorical `tier`) and returns a tri-state outcome.

Tri-state discipline (models.py contract):
    PASS  the gate is satisfied.
    FAIL  checked and not satisfied.
    NA    a required input is absent OR non-finite -- "couldn't check", never a silent pass.
          NA and FAIL both keep the candidate in ACTIVATION_PENDING; only all-PASS activates.

NaN/inf handling mirrors RiskSizer: a non-finite metric from an upstream feed gap is treated as
absent (-> NA), so no comparison silently succeeds against a NaN.

Thresholds live in ActivationParams, defaulting to the Quant-Researcher-reviewed V2 values
(PHASES.md "activation 조건 임계값", 2026-05-29).  [V2검증] values cite a V2 file:line; values
without a V2 anchor are reasoned defaults flagged here and meant to be tuned via env + paper
verification, NOT frozen alpha.  rvol_confirm is NOT here -- it is tri-band and lives in the
engine via RvolBandClassifier.
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, field

from common.utils.logging import get_logger
from v3_trader.activation.models import (
    ActivationCondition,
    ActivationContext,
    ConditionOutcome,
)

log = get_logger(__name__)

_DEFAULT_TIER = "large"


def _signal(ctx: ActivationContext, key: str) -> float | None:
    """Read a finite numeric signal; missing or non-finite -> None (caller maps to NA)."""
    v = ctx.signals.get(key)
    if v is None:
        return None
    fv = float(v)
    if not math.isfinite(fv):
        return None
    return fv


def _tier_value(table: Mapping[str, float], tier: str, fallback: float) -> float:
    return table.get(tier, fallback)


# --------------------------------------------------------------------------- #
# parameters
# --------------------------------------------------------------------------- #

@dataclass(frozen=True)
class ActivationParams:
    """Thresholds for the eight conditions.  Env-overridable; defaults are the Quant-reviewed
    V2 values.  Tier tables key on mega/large/mid/small/micro and fall back when a tier is
    unknown (same vocabulary as RiskSizer)."""

    # spread_ok -- max bid/ask spread in bps, per tier.  [V2검증 microstructure.py:169,
    # orderbook_signal.py:50]: 30bps reject / 50bps toxic.  Single 30bps wipes small caps
    # (their natural spread ~50bps), so the bar widens for smaller tiers up to the toxic ceiling.
    spread_reject_bps_by_tier: dict[str, float] = field(
        default_factory=lambda: {"mega": 25.0, "large": 30.0, "mid": 40.0, "small": 50.0, "micro": 50.0}
    )
    # Unknown-tier fallback = the STRICTEST row (deep-review 2026-06-10: a fallback looser
    # than any real tier would make "unknown rides a conservative fallback" false).
    spread_reject_bps_fallback: float = 25.0

    # vwap_control -- price must be above VWAP and not over-extended beyond a tier cap (%).
    # [V2검증 scoring_model.py:221-224]: large 30 / mid 25 / small 22.
    vwap_overext_cap_pct_by_tier: dict[str, float] = field(
        default_factory=lambda: {"mega": 30.0, "large": 30.0, "mid": 25.0, "small": 22.0, "micro": 22.0}
    )
    vwap_overext_cap_pct_fallback: float = 22.0  # strictest row (= small/micro), same rationale

    # sector_alignment -- sector score on a 0..10 scale [V2검증 style_signals.py:1007,1102].
    # Gate is binary: PASS at/above the strong bar.  Mid-range (3..6) is not strong enough -> FAIL
    # (filter-junk-first; never inflate a borderline sector).
    sector_pass_score: float = 7.0

    # market_regime_ok -- price above its 20-period MA and the fear index below the normal cap;
    # a panic reading hard-fails regardless [V2검증 market_regime.py:428,34,60,47].
    # Defaults are KR (VKOSPI 30/35); a US trader constructs with VIX 28/35.
    regime_fear_normal_max: float = 30.0
    regime_fear_panic: float = 35.0

    # kospi_trend_ok -- the V2 "bull" TREND half: KOSPI index above its 20-day MA AND a
    # positive 20-day index return [V2검증 market_regime.py:428,498] (`above_ma20 and
    # index_20d > 1`). The fear/VKOSPI half is a later slice: as of 2026-06-03 no reliable
    # live VKOSPI source exists (KRX direct 403, yfinance/FDR 404, pykrx has no vol index),
    # so folding fear in here would force every candidate to NA. min return = V2's `> 1` (%).
    kospi_trend_min_20d_return_pct: float = 1.0

    # level_respect [V2검증 trigger_engine.py:80,84]:
    #   support hold tolerance 1.0% (price may dip up to 1% below support and still "respect" it),
    #   breakout buffer 0.1% above resistance (a clean break, not a touch).
    # `level_respect_breakout_types` selects the branch by candidate_type, NOT by which signal key
    # happens to be present (Quant review MAJOR): a breakout candidate that also carries a support
    # level must still be tested against resistance -- otherwise the looser support-hold trivially
    # passes and admits a break that never cleared resistance.
    level_support_tol_pct: float = 1.0
    level_breakout_buffer_pct: float = 0.1
    level_respect_breakout_types: frozenset[str] = field(
        default_factory=lambda: frozenset({"SWING_BREAKOUT", "GAP_FOLLOW"})
    )

    # orb_hold -- price holds at/above the opening-range high [V2검증 orb_scanner.py:192].
    # V2 is strict price>or_high; the re-entry tolerance band is a deferred [기본값] -> 0 (strict).
    orb_tol_pct: float = 0.0

    # pre_range_hold -- premarket-high hold ([기본값] 0.3%, no V2 constant) with an intraday
    # drift cap ([V2_1검증 drift_policy.py:15] DAY 3%): a gap that has already run too far is
    # over-extended for a fresh entry.
    pre_range_pmh_tol_pct: float = 0.3
    pre_range_drift_cap_pct: float = 3.0

    # catalyst_confirm -- catalyst age in seconds.  V2's 5-minute realtime-news window is HFT-tier;
    # for an activation GATE we widen to the session ([기본값], PHASES.md note: 300s is a separate
    # "fresh boost" scoring tier, not the gate).  Default ~ a 6.5h KR session.
    catalyst_max_age_sec: float = 23400.0

    def __post_init__(self) -> None:
        # P3-1/P3-2: scalar 임계가 env-tunable이므로 boot에서 범위검증한다(기본값은 전부 통과).
        # spread/vwap/fear/drift/catalyst는 >0(0이면 게이트가 무의미), sector/tol/buffer는 >=0
        # (0=strict 허용, orb_tol 기본이 0.0), kospi 20d return은 음수 허용(하락장 진입 튜닝)이라
        # finite만. dict tier 테이블·frozenset(breakout types)은 env 미노출이라 검증 제외.
        for _name, _val in (
            ("spread_reject_bps_fallback", self.spread_reject_bps_fallback),
            ("vwap_overext_cap_pct_fallback", self.vwap_overext_cap_pct_fallback),
            ("regime_fear_normal_max", self.regime_fear_normal_max),
            ("regime_fear_panic", self.regime_fear_panic),
            ("pre_range_drift_cap_pct", self.pre_range_drift_cap_pct),
            ("catalyst_max_age_sec", self.catalyst_max_age_sec),
        ):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"ActivationParams.{_name} must be a finite number > 0, got {_val!r}")
        for _name, _val in (
            ("sector_pass_score", self.sector_pass_score),
            ("level_support_tol_pct", self.level_support_tol_pct),
            ("level_breakout_buffer_pct", self.level_breakout_buffer_pct),
            ("orb_tol_pct", self.orb_tol_pct),
            ("pre_range_pmh_tol_pct", self.pre_range_pmh_tol_pct),
        ):
            if not (math.isfinite(_val) and _val >= 0):
                raise ValueError(f"ActivationParams.{_name} must be a finite number >= 0, got {_val!r}")
        if not math.isfinite(self.kospi_trend_min_20d_return_pct):
            raise ValueError(
                f"ActivationParams.kospi_trend_min_20d_return_pct must be finite, "
                f"got {self.kospi_trend_min_20d_return_pct!r}"
            )


# --------------------------------------------------------------------------- #
# conditions
# --------------------------------------------------------------------------- #

class SpreadOk:
    """PASS when the bid/ask spread (bps) is within the tier's reject threshold."""

    name = "spread_ok"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        spread = _signal(ctx, "spread_bps")
        if spread is None:
            return ConditionOutcome.NA
        limit = _tier_value(self._p.spread_reject_bps_by_tier, ctx.tier, self._p.spread_reject_bps_fallback)
        return ConditionOutcome.PASS if spread <= limit else ConditionOutcome.FAIL


class VwapControl:
    """PASS when price is above VWAP and not over-extended beyond the tier cap (%)."""

    name = "vwap_control"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        price = _signal(ctx, "price")
        vwap = _signal(ctx, "vwap")
        if price is None or vwap is None or vwap <= 0:
            return ConditionOutcome.NA
        if price <= vwap:
            return ConditionOutcome.FAIL  # not in VWAP control
        ext_pct = (price - vwap) / vwap * 100.0
        cap = _tier_value(self._p.vwap_overext_cap_pct_by_tier, ctx.tier, self._p.vwap_overext_cap_pct_fallback)
        return ConditionOutcome.PASS if ext_pct <= cap else ConditionOutcome.FAIL


class SectorAlignment:
    """PASS when the 0..10 sector score is at/above the strong bar."""

    name = "sector_alignment"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        score = _signal(ctx, "sector_score")
        if score is None:
            return ConditionOutcome.NA
        return ConditionOutcome.PASS if score >= self._p.sector_pass_score else ConditionOutcome.FAIL


class MarketRegimeOk:
    """PASS when price is above its 20MA and the fear index is below the normal cap.

    A panic-level fear reading hard-fails even if price is above its MA -- a market-wide panic
    overrides a single name's trend.
    """

    name = "market_regime_ok"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        price = _signal(ctx, "price")
        ma20 = _signal(ctx, "ma20")
        fear = _signal(ctx, "fear_index")
        if price is None or ma20 is None or fear is None:
            return ConditionOutcome.NA
        if fear >= self._p.regime_fear_panic:
            return ConditionOutcome.FAIL
        if price <= ma20:
            return ConditionOutcome.FAIL
        return ConditionOutcome.PASS if fear < self._p.regime_fear_normal_max else ConditionOutcome.FAIL


class KospiTrendOk:
    """PASS when the KOSPI index is in an uptrend: index above its 20-day MA AND a positive
    20-day index return above the min threshold.

    This is the V2 "bull" TREND half (market_regime.py:498 `above_ma20 and index_20d > 1`),
    with the fear/VKOSPI half deliberately split off (no live VKOSPI source as of 2026-06-03).
    The three inputs are market-wide (identical for every candidate this tick) — the loop
    computes one KospiRegime per tick and injects kospi_price / kospi_ma20 /
    kospi_return_20d_pct into every candidate's signals. Any absent or non-finite input -> NA
    (a regime we couldn't read is never a silent pass).
    """

    name = "kospi_trend_ok"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        price = _signal(ctx, "kospi_price")
        ma20 = _signal(ctx, "kospi_ma20")
        ret = _signal(ctx, "kospi_return_20d_pct")
        if price is None or ma20 is None or ret is None:
            return ConditionOutcome.NA
        if price > ma20 and ret > self._p.kospi_trend_min_20d_return_pct:
            return ConditionOutcome.PASS
        return ConditionOutcome.FAIL


class LevelRespect:
    """PASS when price respects its key level.

    Two setups share this gate (see DEFAULT_CORROBORATION_MAP), and the branch is chosen by
    candidate_type, not by which signal key is present (Quant review MAJOR):
      - breakout type (level_respect_breakout_types): price must CLEAR resistance by the breakout
        buffer (a clean break, not a touch).  Resistance is the primary level even when a support
        level is also present, because for a breakout the support-hold test is the looser one and
        would let an un-cleared break through.
      - pullback / other type: price must HOLD within tolerance above support (it may dip up to
        support_tol_pct% below and still respect it).
    When the primary level for the chosen branch is absent, fall back to the other level if it is
    present; if neither is present -> NA.
    """

    name = "level_respect"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        price = _signal(ctx, "price")
        if price is None:
            return ConditionOutcome.NA
        support = _signal(ctx, "support")
        resistance = _signal(ctx, "resistance")
        # 지지 confluence zone(L3): support hold-test의 기준 레벨을 단일선이 아니라 지지 구간 하단
        # (zone_lo)으로 쓴다 — watcher 진입(zone_hi)·sizer stop(zone_lo)이 쓰는 같은 지지 영역과 정합.
        zone_lo = _signal(ctx, "support_zone_lo")
        zone_hi = _signal(ctx, "support_zone_hi")
        is_breakout = ctx.candidate_type in self._p.level_respect_breakout_types
        # ("resistance", value) is the breakout-clear test; ("support", value) is the hold test.
        candidates = [("resistance", resistance), ("support", support)]
        if not is_breakout:
            candidates.reverse()  # pullback/other -> try support first
        for kind, level in candidates:
            if kind == "resistance":
                if level is None or level <= 0:
                    continue
                trigger = level * (1.0 + self._p.level_breakout_buffer_pct / 100.0)
                return ConditionOutcome.PASS if price >= trigger else ConditionOutcome.FAIL
            # support hold-test. zone이 이 support 앵커를 포함할 때만(watcher 진입 게이트와 **동일** 조건:
            # zone_lo<=support<=zone_hi) 기준을 zone 하단으로 — 그래야 활성화와 진입이 같은 영역을 쓴다.
            # .support 없거나 zone이 다른(더 낮은) 클러스터면 단일선 verbatim(watcher도 단일선/무트리거).
            # 이 정합성이 L3의 본취지(불일치 = 활성화는 zone, 진입은 단일선 = 비정합, Codex MINOR).
            if level is None or level <= 0:
                continue
            ref = level
            if (
                zone_lo is not None and zone_lo > 0
                and zone_hi is not None
                and zone_lo <= level <= zone_hi
            ):
                ref = zone_lo
            floor = ref * (1.0 - self._p.level_support_tol_pct / 100.0)
            return ConditionOutcome.PASS if price >= floor else ConditionOutcome.FAIL
        return ConditionOutcome.NA


class OrbHold:
    """PASS when price holds at/above the opening-range high (within orb_tol_pct, default strict)."""

    name = "orb_hold"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        price = _signal(ctx, "price")
        orb_high = _signal(ctx, "orb_high")
        if price is None or orb_high is None or orb_high <= 0:
            return ConditionOutcome.NA
        floor = orb_high * (1.0 - self._p.orb_tol_pct / 100.0)
        return ConditionOutcome.PASS if price >= floor else ConditionOutcome.FAIL


class PreRangeHold:
    """PASS when price holds the premarket high (within tolerance) and has not drifted past the cap.

    `drift_pct` (intraday move from the reference) is optional: when present and beyond the cap the
    gap has already run too far for a fresh entry -> FAIL.  When absent, only the PMH hold is tested.
    """

    name = "pre_range_hold"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        price = _signal(ctx, "price")
        pmh = _signal(ctx, "premarket_high")
        if price is None or pmh is None or pmh <= 0:
            return ConditionOutcome.NA
        floor = pmh * (1.0 - self._p.pre_range_pmh_tol_pct / 100.0)
        if price < floor:
            return ConditionOutcome.FAIL
        drift = _signal(ctx, "drift_pct")
        if drift is not None and drift > self._p.pre_range_drift_cap_pct:
            return ConditionOutcome.FAIL  # over-extended gap
        return ConditionOutcome.PASS


class CatalystConfirm:
    """PASS when a catalyst exists and is fresh enough (age <= session window)."""

    name = "catalyst_confirm"

    def __init__(self, params: ActivationParams) -> None:
        self._p = params

    def evaluate(self, ctx: ActivationContext) -> ConditionOutcome:
        age = _signal(ctx, "catalyst_age_sec")
        if age is None:
            return ConditionOutcome.NA
        if age < 0:
            return ConditionOutcome.NA  # nonsensical age -> couldn't check
        return ConditionOutcome.PASS if age <= self._p.catalyst_max_age_sec else ConditionOutcome.FAIL


def build_default_conditions(
    params: ActivationParams | None = None,
) -> dict[str, ActivationCondition]:
    """The non-RVOL conditions keyed by name, ready to inject into ActivationEngine.

    Both MarketRegimeOk and KospiTrendOk are registered: the scanner now emits
    ``kospi_trend_ok`` (live KOSPI index trend, no VKOSPI dependency), but MarketRegimeOk is
    kept so any older candidate still requiring ``market_regime_ok`` resolves to a real
    condition (it returns NA without ma20/fear_index — the honest no-entry path) rather than
    a missing-condition KeyError in the engine.
    """
    p = params or ActivationParams()
    built: list[ActivationCondition] = [
        SpreadOk(p), VwapControl(p), SectorAlignment(p), MarketRegimeOk(p), KospiTrendOk(p),
        LevelRespect(p), OrbHold(p), PreRangeHold(p), CatalystConfirm(p),
    ]
    return {c.name: c for c in built}
