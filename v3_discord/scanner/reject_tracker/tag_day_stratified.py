"""Generic per-stock-tag, day-stratified forward-edge measurement (measure-first, trade-inert) — core.

The shared COMPUTATION behind sector_cohort / flow_cohort (and any future PER_STOCK tag cohort): given
``run_tag_verdicts`` (record, hit|None) pairs and ONE per-stock treatment tag, measure whether candidates
carrying that tag out-perform their SAME-DAY accepted peers — with the day-clustering confound removed.

WHY (the AUC-0.49 statistical analog): candidates sharing a forward_date share a market regime, so they
are NOT independent Bernoulli trials; a pooled binomial lift is anti-conservative and can mistake "the
market rose" for "this tag has edge". This module builds a per-forward_date 2x2 (tag vs same-day other-
accepted) x (hit vs miss) and delegates to ``stratified_2x2_test`` (exact conditional CMH). A flat
correlated day carries no within-day contrast → it drops out instead of inflating significance.

SCOPE — PER_STOCK ONLY. This stratification is valid only for tags whose value varies BETWEEN stocks on
the same day (sector-leading, foreign accumulation, …). A DAY_LEVEL signal (market breadth: one value for
the whole market) has no within-day treatment/control split and needs a between-day design instead — do
NOT route it here.

This module owns ONLY the tag-agnostic numbers (``TagStratifiedResult``). Each domain wrapper
(sector_cohort.SectorStratifiedReport / flow_cohort.FlowStratifiedReport) presents these with its own
field names, domain caveats, and provider-specific "unwired" warning — keeping their public APIs stable.
Pure / trade-inert (family stays empty; promotion needs the full 원칙-G gate — see the wrappers' caveats).
"""
from __future__ import annotations

from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass

from engine.shared.quant.stratified_test import (
    DEFAULT_MIN_INFORMATIVE_STRATA,
    stratified_2x2_test,
)
from v3_discord.scanner.reject_tracker.tag_verdict import CandidateTagRecord


@dataclass(frozen=True)
class _DayObs:
    """One (forward_date, symbol) observation after dedup. ``hit`` is None when forward is unknown."""

    is_treatment: bool
    hit: bool | None


@dataclass(frozen=True)
class TagStratifiedResult:
    """Tag-agnostic day-stratified numbers (a SCREENING result — domain wrappers add the caveats)."""

    n_days: int                   # distinct forward_date strata with >=1 known-outcome observation
    n_informative: int            # days with a real within-day treatment-vs-control x hit-vs-miss contrast
    n_dropped_no_treatment: int   # days with no tag-carrying candidate (the tag was absent that day)
    n_dropped_no_control: int     # days where ALL accepted carried the tag (no within-day contrast)
    n_dropped_zero_variance: int  # days all-hit or all-miss (no outcome contrast)
    treat_n: int
    treat_hits: int
    control_n: int
    control_hits: int
    pooled_treat_rate: float | None
    pooled_control_rate: float | None
    risk_diff_mh: float | None         # MH stratum-weighted risk difference (sign-consistent with p)
    odds_ratio_mh: float | None        # Mantel-Haenszel common odds ratio (None if undefined)
    p_value: float | None              # exact stratified one-sided p; None below floor / un-identifiable
    share_by_day: tuple[tuple[str, float], ...]  # (forward_date, treatment fraction) sorted by date
    all_days_zero_treatment: bool      # no tag-carrying candidate on ANY measured day (likely unwired)
    n_unknown_forward: int             # observations dropped because their forward outcome is unknown
    n_dedup_collisions: int            # same (forward_date, symbol) duplicate observations collapsed
    git_shas: tuple[str, ...]          # distinct cohort git_shas seen (mixed = surfaced)
    min_informative_strata: int


def _collapse_observations(
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    treatment_tag: str,
) -> tuple[dict[str, dict[str, _DayObs]], int]:
    """Collapse pairs to one observation per (forward_date, symbol).

    A symbol can appear in multiple candidate files for the same forward_date (e.g. two premarket scan
    runs). Counting it twice in the same day's 2x2 would inflate n. ``load_candidate_tags`` already gates
    EVERY record to ``created_at_utc < 09:00 KST`` (tag_verdict.py), so all colliding records are pre-open
    snapshots of the SAME session — collapsing is look-ahead-safe (not an intraday/post-open leak). Both
    same-day records also share the IDENTICAL forward outcome (the hit is derived purely from the
    forward_date snapshot), so only ``tags`` could differ across scans. Rule (ORDER-INDEPENDENT, so the
    estimate is reproducible regardless of how the caller concatenates files — Codex /codex-quant B):
      - treatment status = OR over same-day records (carries the tag in ANY pre-open snapshot → treated).
        Order-independent and CONSERVATIVE: a borderline name flickering in/out of the tag is pulled into
        treatment, diluting a real effect toward control rather than inflating it.
      - outcome = the first KNOWN hit; an early unknown is upgraded by a later known one so a real outcome
        is never lost to ordering. All known hits for a (date, symbol) are equal by construction, so this
        is order-independent too.
    Returns (by_date[date][symbol] -> _DayObs, n_dedup_collisions).
    """
    by_date: dict[str, dict[str, _DayObs]] = defaultdict(dict)
    collisions = 0
    for rec, hit in pairs:
        date_obs = by_date[rec.forward_date]
        prior = date_obs.get(rec.symbol)
        is_treat = treatment_tag in rec.tags
        if prior is None:
            date_obs[rec.symbol] = _DayObs(is_treatment=is_treat, hit=hit)
            continue
        collisions += 1
        # OR treatment status (order-independent) + upgrade an unknown outcome to a later known one
        merged_hit = prior.hit if prior.hit is not None else hit
        date_obs[rec.symbol] = _DayObs(
            is_treatment=prior.is_treatment or is_treat, hit=merged_hit
        )
    return by_date, collisions


def compute_tag_stratified(
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    *,
    treatment_tag: str,
    min_informative_strata: int = DEFAULT_MIN_INFORMATIVE_STRATA,
) -> TagStratifiedResult:
    """``run_tag_verdicts`` pairs + one per-stock tag → day-stratified edge numbers (exact conditional CMH).

    For each forward_date a 2x2 stratum (treatment=tag-carrying vs control=other-accepted) x (hit vs miss)
    is built from the deduped same-day observations; unknown-forward observations are dropped (counted,
    not silent). The strata are delegated to ``stratified_2x2_test``, which combines the within-day
    evidence exactly and drops degenerate days. NO logging / NO caveats here — those belong to the domain
    wrapper (provider name, clustering story). Pure / trade-inert.
    """
    by_date, collisions = _collapse_observations(pairs, treatment_tag)

    strata: list[tuple[int, int, int, int]] = []
    share_by_day: list[tuple[str, float]] = []
    n_unknown = 0
    git_shas: set[str] = {str(rec.git_sha) for rec, _ in pairs if rec.git_sha}

    for fdate in sorted(by_date):
        a = b = c = d = 0  # treat_hit, treat_miss, control_hit, control_miss
        for obs in by_date[fdate].values():
            if obs.hit is None:
                n_unknown += 1
                continue
            if obs.is_treatment:
                a += 1 if obs.hit else 0
                b += 0 if obs.hit else 1
            else:
                c += 1 if obs.hit else 0
                d += 0 if obs.hit else 1
        total = a + b + c + d
        if total == 0:
            continue  # the whole day is unknown — no stratum (stratified_test would ignore it anyway)
        strata.append((a, b, c, d))
        share_by_day.append((fdate, (a + b) / total))

    res = stratified_2x2_test(strata, min_informative_strata=min_informative_strata)
    return TagStratifiedResult(
        n_days=res.n_strata,
        n_informative=res.n_informative,
        n_dropped_no_treatment=res.n_dropped_no_treatment,
        n_dropped_no_control=res.n_dropped_no_control,
        n_dropped_zero_variance=res.n_dropped_zero_variance,
        treat_n=res.treat_n,
        treat_hits=res.treat_hits,
        control_n=res.control_n,
        control_hits=res.control_hits,
        pooled_treat_rate=res.pooled_treat_rate,
        pooled_control_rate=res.pooled_control_rate,
        risk_diff_mh=res.risk_diff_mh,
        odds_ratio_mh=res.odds_ratio_mh,
        p_value=res.p_value,
        share_by_day=tuple(share_by_day),
        all_days_zero_treatment=(res.n_strata > 0 and res.treat_n == 0),
        n_unknown_forward=n_unknown,
        n_dedup_collisions=collisions,
        git_shas=tuple(sorted(git_shas)),
        min_informative_strata=min_informative_strata,
    )
