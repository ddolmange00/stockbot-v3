"""Thesis-cohort measurement substrate (M1, trade-inert) — pure core.

Measures whether the multi-day watchlist thesis (W1/W2 thesis_store) PREDICTS forward edge — the
central 원칙-G hypothesis (design §4): *does a maturing/rising-trajectory thesis (READY, climbing rank)
beat a flat/deteriorating one?* This module is the PURE, testable core: it consumes ThesisRecords +
INJECTED forward daily sessions and emits per-thesis forward outcomes + feature-bucket lift. It never
touches ranking/emission/entry (family stays empty — design §4:108, §5 'M1 ✗ trade-inert'); a
PromotionRecord is calibration evidence only; it does not change any weight.

REUSE (single-source, not reimplemented):
  - net-of-cost hit  = VerdictParams.round_trip_for(turnover) → is_missed(cost_pct=)  (reject_tracker.models)
  - per-session up/dd = compute_eod(reference, high, low)  (reject_tracker.forward)
  - small-sample FDR  = binomial_sf_ge + bhy_qvalues  (trade.shared.quant.multiple_testing)

LOOK-AHEAD (MAJOR-6): the forward window is the trading sessions STRICTLY AFTER the decision anchor
(``measure_from``) — enforced here at day granularity (mirrors forward.py:62 ``ts > ref_dt``). The
caller (a deferred runner) must additionally apply the tag_verdict dual gate (created_at_utc<09:00 KST
∧ scan-date==anchor-date) and ``_forward_session_complete`` (>=15:30 KST) when FETCHING sessions, and
pass the anchor-day turnover (decision-time liquidity, NOT forward-day — sufficiency-bias guard).

DEFERRED (no data yet → small-T no-op, 원칙 D anti-dangling): the live forward-bar runner, and cohort
DSR/purged-PBO + ≥2-disjoint-cohort probation + F2 held-out (reuse run_overfitting_analysis /
improvement_loop when thesis cohorts have accumulated enough distinct trading days).

MEASUREMENT-DESIGN CHOICES (design §4 left these "M1 설계 시 확정"; deep-review-hardened 2026-06-09):
  - FORWARD ANCHOR = the record's ``last_seen`` (its snapshot time), NOT a caller-supplied date. The
    bucketing FEATURES (state, days_tracked, velocity) are finalized at last_seen, so the forward window
    MUST start strictly after last_seen or those features would be read from inside the window (a
    MAJOR-6 look-ahead leak that circularly inflates the "rising" bucket — caught by deep-review). Cohort
    GROUPING by first_seen (design §4) is a SEPARATE axis carried on the record, not the forward anchor.
  - ``thesis_velocity`` = monotone-improve FRACTION of the per-day rank trajectory (rank is 1-based, so
    a DROP in rank = improvement). The design offered "regression slope OR monotone-improve count"; the
    fraction is bounded [0,1], robust to a few days, and needs no scale assumption.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from datetime import date, datetime

from stockbot.learning.measurement.reject_tracker.forward import compute_eod
from stockbot.learning.measurement.reject_tracker.models import VerdictParams
from stockbot.learning.multiple_testing import bh_qvalues, bhy_qvalues, binomial_sf_ge
from stockbot.scenario.thesis_store import ThesisRecord, ThesisState

__all__ = [
    "ForwardSession",
    "ThesisForwardOutcome",
    "ThesisLiftReport",
    "ThesisLiftRow",
    "compute_maturation_lift",
    "compute_thesis_velocity",
    "thesis_forward_outcome",
]


def compute_thesis_velocity(record: ThesisRecord) -> float | None:
    """Monotone-improve fraction of the per-day RANK trajectory, in [0, 1]; None if < 2 distinct days.

    Reads ONLY ``score_history`` (the tracking-period observations, all dated <= last_seen). Because
    ``thesis_forward_outcome`` anchors the forward window at last_seen, every score point is BEFORE the
    forward window → look-ahead-clean by construction. rank is 1-based (1 = best) so rank[i] < rank[i-1]
    means the thesis CLIMBED. Returns the fraction of consecutive-day steps that climbed.

    DEFENSIVE: re-sorts by observed_at_utc here rather than trusting the stored order — the store sorts
    on upsert, but ThesisRecord.from_dict does NOT re-sort, so a hand-edited/foreign file could load
    out of order. We take each trading_date's LATEST observation (max observed_at_utc) as that day's
    final rank, then measure climbs across DISTINCT days in date order.

    The "all dated <= last_seen" claim above is ENFORCED, not merely assumed (cross-validation audit
    MINOR): a malformed/backfilled record could carry a score point dated AFTER last_seen, which would
    otherwise let velocity read from inside the forward window (a look-ahead leak, since velocity is a
    bucketing feature finalized at the anchor). We drop any such point. The comparison is lexicographic
    on the ISO ``YYYY-MM-DD`` strings (chronological for ISO dates) — no parse, so no new failure mode
    on a malformed last_seen; for the realistic valid-but-future-dated case it is exact.
    """
    by_date: dict[str, int] = {}
    for p in sorted(record.score_history, key=lambda q: datetime.fromisoformat(q.observed_at_utc)):
        if p.trading_date > record.last_seen:     # post-anchor point → outside the feature window, drop
            continue
        by_date[p.trading_date] = p.rank          # later observed_at_utc overwrites → day's final rank
    ranks = [by_date[d] for d in sorted(by_date)]  # distinct days, chronological
    if len(ranks) < 2:
        return None
    improved = sum(1 for i in range(1, len(ranks)) if ranks[i] < ranks[i - 1])
    return improved / (len(ranks) - 1)


@dataclass(frozen=True)
class ForwardSession:
    """One COMPLETE post-anchor trading session's daily OHLC extremes (caller-supplied, gated)."""

    trading_date: str
    high: float
    low: float


@dataclass(frozen=True)
class ThesisForwardOutcome:
    """A thesis's net-of-cost forward outcome over the post-anchor N-trading-day window."""

    symbol: str
    first_seen: str
    measure_from: str
    state: ThesisState
    days_tracked: int
    velocity: float | None
    sessions_measured: int
    gross_upside_pct: float
    max_drawdown_pct: float
    cost_pct: float
    hit: bool                # net-of-cost: (gross_upside - cost) >= params.missed_upside_pct


def thesis_forward_outcome(
    record: ThesisRecord,
    *,
    reference_close: float,
    forward_sessions: list[ForwardSession],
    params: VerdictParams,
    turnover_krw: float | None,
) -> ThesisForwardOutcome | None:
    """Net-of-cost forward outcome: max upside over sessions STRICTLY AFTER the record's ``last_seen``
    (the decision/snapshot anchor) vs the anchor-day ``reference_close``. Returns None if no usable
    post-anchor session.

    ANCHOR = last_seen, NOT a caller-supplied date (look-ahead correctness): the ThesisRecord is a
    snapshot finalized at last_seen — its state, days_tracked, and velocity reflect observations up to
    and including last_seen. Anchoring the forward window at last_seen (sessions strictly after) is the
    ONLY choice that keeps those bucketing FEATURES out of the forward window (a first_seen anchor would
    let velocity/state — finalized at last_seen — be read from inside the forward window = MAJOR-6 leak,
    which is exactly the circular-inflation deep-review caught). Cohort GROUPING still uses first_seen
    (design §4) — that is a separate axis carried on the record, not the forward anchor.

    Look-ahead: sessions with ``trading_date <= last_seen`` are dropped here (day-granularity strict-
    after gate). ``reference_close`` must be the last_seen-day close and ``turnover_krw`` the last_seen-day
    (decision-time) liquidity — both the CALLER's responsibility (this stays a pure function).
    """
    anchor = date.fromisoformat(record.last_seen)
    ups: list[float] = []
    dds: list[float] = []
    used = 0
    for s in forward_sessions:
        if date.fromisoformat(s.trading_date) <= anchor:   # strict-after look-ahead gate
            continue
        eod = compute_eod(reference_close, s.high, s.low)
        if eod is None:                                     # broken OHLC → skip (honest-None)
            continue
        ups.append(eod[0])
        dds.append(eod[1])
        used += 1
    if not ups:
        return None
    gross_up = max(ups)
    cost = params.round_trip_for(turnover_krw)
    return ThesisForwardOutcome(
        symbol=record.symbol,
        first_seen=record.first_seen,
        measure_from=record.last_seen,
        state=record.state,
        days_tracked=record.days_tracked,
        velocity=compute_thesis_velocity(record),
        sessions_measured=used,
        gross_upside_pct=gross_up,
        max_drawdown_pct=min(dds),
        cost_pct=cost,
        hit=params.is_missed(gross_up, cost_pct=cost),
    )


@dataclass(frozen=True)
class ThesisLiftRow:
    """One feature bucket's net-of-cost forward hit-rate vs the overall cohort (a SCREENING flag)."""

    bucket: str
    n: int
    hits: int
    hit_rate: float
    lift: float              # hit_rate / overall_rate (1.0 = no edge vs cohort baseline)
    p_value: float           # one-sided binomial P(>= hits | n, overall_rate)
    q_value: float           # FDR-adjusted across buckets
    significant: bool        # q_value <= fdr_level (screening only — see report caveats)


@dataclass(frozen=True)
class ThesisLiftReport:
    label: str
    overall_n: int
    overall_hits: int
    overall_rate: float
    rows: tuple[ThesisLiftRow, ...]
    fdr_method: str
    fdr_level: float
    caveats: tuple[str, ...]
    input_n: int = 0          # total outcomes passed in (before bucketing)
    excluded_n: int = 0       # outcomes the bucket fn mapped to "" (e.g. velocity n/a) — NOT silent


# The two inherited statistical caveats (tag_verdict.py:271-281) apply VERBATIM — carried so M1 output
# is read as a SCREENING FLAG, not a proven edge (원칙 G; promotion needs DSR/PBO + ≥2-cohort probation).
_LIFT_CAVEATS = (
    "intra-cohort day-clustering: theses sharing a forward date share market regime → not independent "
    "Bernoulli trials → the binomial p-value is ANTI-conservative (real significance is weaker).",
    "circular pooled baseline: each bucket is part of the overall_rate it is compared against → the "
    "lift test is CONSERVATIVE for the dominant bucket.",
    "screening only: significant != proven edge. Promotion requires cohort DSR/purged-PBO + >=2 "
    "disjoint-cohort probation + F2 held-out (deferred); family stays empty until then (원칙 G).",
)


def compute_maturation_lift(
    outcomes: list[ThesisForwardOutcome],
    *,
    bucket: Callable[[ThesisForwardOutcome], str],
    label: str,
    fdr_method: str = "bhy",
    fdr_level: float = 0.10,
) -> ThesisLiftReport:
    """Per-feature-bucket net-of-cost forward hit-rate vs the overall cohort + one-sided binomial p +
    FDR q (BHY by default — buckets of the same theses are correlated tests). Mirrors
    reject_tracker.tag_verdict.build_tag_report, carrying its two caveats verbatim. ``bucket`` maps an
    outcome to a bucket label (or "" to exclude, e.g. velocity n/a). Deterministic (rows sorted by bucket).
    """
    by_bucket: dict[str, list[ThesisForwardOutcome]] = {}
    excluded = 0
    for o in outcomes:
        b = bucket(o)
        if b:
            by_bucket.setdefault(b, []).append(o)
        else:
            excluded += 1            # surfaced as excluded_n — never silently dropped
    overall_n = sum(len(v) for v in by_bucket.values())
    overall_hits = sum(1 for v in by_bucket.values() for o in v if o.hit)
    overall_rate = overall_hits / overall_n if overall_n else 0.0

    names = sorted(by_bucket)
    pvals = [
        binomial_sf_ge(sum(1 for o in by_bucket[b] if o.hit), len(by_bucket[b]), overall_rate)
        for b in names
    ]
    qvals = bhy_qvalues(pvals) if fdr_method == "bhy" else bh_qvalues(pvals)
    rows: list[ThesisLiftRow] = []
    for b, p, q in zip(names, pvals, qvals, strict=True):
        items = by_bucket[b]
        hits = sum(1 for o in items if o.hit)
        rate = hits / len(items)
        rows.append(ThesisLiftRow(
            bucket=b, n=len(items), hits=hits, hit_rate=rate,
            lift=(rate / overall_rate) if overall_rate > 0 else 0.0,
            p_value=p, q_value=q, significant=q <= fdr_level,
        ))
    return ThesisLiftReport(
        label=label, overall_n=overall_n, overall_hits=overall_hits, overall_rate=overall_rate,
        rows=tuple(rows), fdr_method=fdr_method, fdr_level=fdr_level, caveats=_LIFT_CAVEATS,
        input_n=len(outcomes), excluded_n=excluded,
    )


# ---- bucket helpers (the features whose forward edge M1 measures; all label-only, 원칙 G) ----

def bucket_by_state(o: ThesisForwardOutcome) -> str:
    """READY / WATCHING / RETIRED — the central maturation hypothesis."""
    return o.state.value


def bucket_by_velocity(o: ThesisForwardOutcome) -> str:
    """rising (climbed > half the days) vs flat_or_down vs "" (n/a, < 2 days tracked)."""
    if o.velocity is None:
        return ""
    return "rising" if o.velocity > 0.5 else "flat_or_down"
