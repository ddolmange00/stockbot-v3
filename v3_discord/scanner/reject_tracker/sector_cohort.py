"""Sector-strength edge measurement (measure-first, trade-inert) — pure core.

Answers the owner's directed measure-first question (IN-0005): *does SECTOR_LEADING actually make
money, or is it just a plausible-looking score?* It does NOT build a "Sector Strength Score" — it
MEASURES whether the existing SECTOR_LEADING tag (signal_enrichment.momentum.sector_rs_vote) carries
forward edge, with the day-clustering statistical confound removed.

WHY A STRATIFIED TEST (not the tag_verdict binomial lift): candidates sharing a forward_date share a
market regime, so they are NOT independent Bernoulli trials. ``tag_verdict.build_tag_report`` documents
this (tag_verdict.py:277-284) and explicitly DEFERS the fix to "a per-forward_date STRATIFIED test
(CMH), meaningful once many trading days accumulate." This module is that deferred consumer: it builds a
per-forward_date 2x2 (SECTOR_LEADING vs same-day other-accepted) x (hit vs miss) and delegates to
``common.quant.stratified_test.stratified_2x2_test`` (exact conditional CMH). A strong correlated day
(everyone rose) carries NO within-day treatment-vs-control contrast → it drops out instead of inflating
significance. That is the whole point: it can no longer mistake "the market went up" for "sector edge."

REUSE (single-source, not reimplemented):
  - forward hit (net-of-cost) = ``reject_tracker.tag_verdict.run_tag_verdicts`` pairs ONLY. This module
    NEVER calls ``compute_eod`` / fetches snapshots itself — it consumes the (record, hit|None) pairs the
    verdict path already produced (same look-ahead gate, same cost model, single basis).
  - exact stratified test = ``common.quant.stratified_test.stratified_2x2_test``.
  - treatment tag = ``signal_enrichment.momentum.TAG_SECTOR_LEADING`` (SSOT — no literal; 원칙 A).

TRADE-INERT (원칙 G): family stays empty. This is screening evidence only; promoting Sector strength to
ranking weight requires the full promotion gate (DSR/purged-PBO + ≥2 disjoint-cohort probation) — see
caveats. Nothing here touches emission/ranking/entry.
"""
from __future__ import annotations

from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass

from common.quant.stratified_test import (
    DEFAULT_MIN_INFORMATIVE_STRATA,
    stratified_2x2_test,
)
from common.utils.logging import get_logger
from v3_discord.scanner.reject_tracker.tag_verdict import CandidateTagRecord
from v3_discord.scanner.signal_enrichment.momentum import TAG_SECTOR_LEADING

log = get_logger(__name__)


# The day-clustering confound (tag_verdict caveat #1) is REMOVED by the stratification, and the circular
# pooled-baseline confound (caveat #2) is structurally absent (treatment is compared DIRECTLY against
# same-day control, never against a pool that includes itself). So those two are NOT inherited; what
# remains are the test's own honest limits plus the universal 원칙-G promotion gate (carried verbatim).
_SECTOR_CAVEATS = (
    "within-accepted differential, NOT universe edge: the control group is OTHER same-day ACCEPTED "
    "candidates (themselves scan-funnel survivors). A positive result means SECTOR_LEADING out-performs "
    "its accepted peers on the same day — NOT that it beats the un-scanned universe.",
    "day-clustering CORRECTED: per-forward_date stratification removes the within-day market-regime "
    "confound that makes the pooled binomial lift (tag_verdict) anti-conservative. Only days with a "
    "within-day treatment-vs-control contrast contribute; flat days (no control, or all-hit/all-miss) "
    "carry no signal and drop out (surfaced, never silent).",
    "residual within-sector co-movement: stratification removes the WHOLE-MARKET regime, but treatment "
    "names on one day are often the same sector and co-move, so the within-day draws are NOT fully "
    "independent either — the effective sample size is closer to sector-DAYS than treatment-STOCKS. A "
    "tiny p from few days of correlated names can overstate significance (Codex /codex-quant E); the >=2 "
    "disjoint-cohort probation below is what actually guards this.",
    "measurement-gap heuristic, not proof: all_days_zero_treatment=True means NO accepted candidate "
    "carried SECTOR_LEADING on any measured day — usually an unwired sector_rs provider, but possibly a "
    "genuine (rare) sample where no leading-sector name was accepted. Read it as 'check the provider', "
    "NEVER as 'no edge'. (It also can't fire when there is no measurement at all — then n_days=0.)",
    "screening only: significant != proven edge. Promotion requires cohort DSR/purged-PBO + >=2 "
    "disjoint-cohort probation + F2 held-out (deferred); family stays empty until then (원칙 G).",
)


@dataclass(frozen=True)
class SectorStratifiedReport:
    """Within-accepted, day-stratified SECTOR_LEADING edge (a SCREENING flag — see ``caveats``)."""

    label: str
    treatment_tag: str
    # strata accounting (every day classified — no silent drops)
    n_days: int                   # distinct forward_date strata with >=1 known-outcome observation
    n_informative: int            # days with a real within-day treatment-vs-control x hit-vs-miss contrast
    n_dropped_no_treatment: int   # days with no SECTOR_LEADING candidate (sector_tags_absent)
    n_dropped_no_control: int     # days where ALL accepted carried the tag (no within-day contrast)
    n_dropped_zero_variance: int  # days all-hit or all-miss (no outcome contrast)
    # pooled descriptives (across informative strata)
    treat_n: int
    treat_hits: int
    control_n: int
    control_hits: int
    pooled_treat_rate: float | None
    pooled_control_rate: float | None
    odds_ratio_mh: float | None        # Mantel-Haenszel common odds ratio (None if undefined)
    p_value: float | None              # exact stratified one-sided p; None below floor / un-identifiable
    # provenance / honesty surfaces
    lead_share_by_day: tuple[tuple[str, float], ...]  # (forward_date, treatment fraction) sorted by date
    all_days_zero_treatment: bool      # heuristic: no SECTOR_LEADING on any measured day (likely unwired)
    n_unknown_forward: int             # observations dropped because their forward outcome is unknown
    n_dedup_collisions: int            # same (forward_date, symbol) duplicate observations collapsed
    git_shas: tuple[str, ...]          # distinct cohort git_shas seen (mixed = surfaced)
    min_informative_strata: int
    caveats: tuple[str, ...] = _SECTOR_CAVEATS

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "treatment_tag": self.treatment_tag,
            "n_days": self.n_days,
            "n_informative": self.n_informative,
            "n_dropped_no_treatment": self.n_dropped_no_treatment,
            "n_dropped_no_control": self.n_dropped_no_control,
            "n_dropped_zero_variance": self.n_dropped_zero_variance,
            "treat_n": self.treat_n,
            "treat_hits": self.treat_hits,
            "control_n": self.control_n,
            "control_hits": self.control_hits,
            "pooled_treat_rate": self.pooled_treat_rate,
            "pooled_control_rate": self.pooled_control_rate,
            "odds_ratio_mh": self.odds_ratio_mh,
            "p_value": self.p_value,
            "lead_share_by_day": [list(x) for x in self.lead_share_by_day],
            "all_days_zero_treatment": self.all_days_zero_treatment,
            "n_unknown_forward": self.n_unknown_forward,
            "n_dedup_collisions": self.n_dedup_collisions,
            "git_shas": list(self.git_shas),
            "min_informative_strata": self.min_informative_strata,
            "caveats": list(self.caveats),
        }


@dataclass(frozen=True)
class _DayObs:
    """One (forward_date, symbol) observation after dedup. ``hit`` is None when forward is unknown."""

    is_treatment: bool
    hit: bool | None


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
      - treatment status = OR over same-day records (leading in ANY pre-open snapshot → treated). This is
        order-independent and CONSERVATIVE: a borderline name flickering in/out of the leading rank is
        pulled into treatment, diluting a real effect toward control rather than inflating it.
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


def measure_sector_edge(
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    *,
    treatment_tag: str = TAG_SECTOR_LEADING,
    label: str = "SECTOR_LEADING within-accepted (day-stratified)",
    min_informative_strata: int = DEFAULT_MIN_INFORMATIVE_STRATA,
) -> SectorStratifiedReport:
    """``run_tag_verdicts`` pairs → day-stratified SECTOR_LEADING edge (exact conditional CMH).

    For each forward_date a 2x2 stratum (treatment=SECTOR_LEADING vs control=other-accepted) x
    (hit vs miss) is built from the deduped same-day observations; unknown-forward observations are
    dropped (counted, not silent). The strata are delegated to ``stratified_2x2_test``, which combines
    the within-day evidence exactly and drops degenerate days. Pure / trade-inert (family empty, 원칙 G).
    """
    by_date, collisions = _collapse_observations(pairs, treatment_tag)

    strata: list[tuple[int, int, int, int]] = []
    lead_share: list[tuple[str, float]] = []
    n_unknown = 0
    git_shas: set[str] = set()
    for _rec, _hit in pairs:
        if _rec.git_sha:
            git_shas.add(str(_rec.git_sha))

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
        lead_share.append((fdate, (a + b) / total))

    res = stratified_2x2_test(strata, min_informative_strata=min_informative_strata)
    all_zero_treat = res.n_strata > 0 and res.treat_n == 0
    if all_zero_treat:
        log.warning(
            "%s: no SECTOR_LEADING candidate on any of %d measured day(s) — sector_rs provider is likely "
            "unwired (heuristic). Reading as 'check the provider', not 'no edge'.", label, res.n_strata,
        )

    return SectorStratifiedReport(
        label=label,
        treatment_tag=treatment_tag,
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
        odds_ratio_mh=res.odds_ratio_mh,
        p_value=res.p_value,
        lead_share_by_day=tuple(lead_share),
        all_days_zero_treatment=all_zero_treat,
        n_unknown_forward=n_unknown,
        n_dedup_collisions=collisions,
        git_shas=tuple(sorted(git_shas)),
        min_informative_strata=min_informative_strata,
    )
