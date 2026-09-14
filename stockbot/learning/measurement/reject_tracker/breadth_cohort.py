"""Market-breadth BETWEEN-DAY edge measurement (trade-inert) — pure core.

Priority ② of the owner's measurement plan (IN-0005): *does the market-breadth regime predict forward
edge — do our accepted picks do better on STRONG-breadth days than WEAK/DETERIORATING ones?* This is the
RG-M1 consumer: it reads the per-day breadth label the scanner already stamped on each candidate file
(``provenance.market_regime`` = ``market_breadth`` health, RG-M1 2026-06-11) and measures its association
with that day's forward outcomes. family stays empty (no weighting until proven — 원칙 G).

WHY A DIFFERENT METHOD THAN sector/flow (the unit inverts): breadth is DAY_LEVEL — one value for the whole
market that day, identical on every candidate (breadth.py keeps it OUT of per-candidate engine_votes for
exactly this reason). So there is NO within-day treatment-vs-control contrast to stratify; the contrast is
BETWEEN days. The day is therefore the UNIT OF OBSERVATION: within-day candidate outcomes are correlated
(a strong-breadth day lifts them together), so the effective N is the number of DAYS, not candidates. The
within-day stratified test (sector/flow) exists to REMOVE day-clustering as a confound; here day-clustering
IS the signal, so we cluster ON the day (the permutation null shuffles whole days) instead of conditioning
it away. Measuring it per-candidate would be the day-clustered anti-conservative error inverted.

METHOD: per forward_date → day hit-rate (hits / known accepted outcomes) + breadth ordinal
(DETERIORATING<WEAK<NORMAL<STRONG). Monotone association = Spearman rho over the (one-point-per-day)
series (reuse ``information_coefficient.spearman_ic``, tie-correct). Significance = a DAY-level permutation
test: shuffle the breadth labels across days (day hit-rates fixed) and recompute rho — one-sided
P(rho_perm >= rho_obs) for "better breadth → higher hit-rate". Exact enumeration for few days, seeded
Monte-Carlo beyond (both reproducible — no unseeded randomness).

LOOK-AHEAD (RG-M1 Codex caveat, honored structurally): the breadth label is the SCAN-TIME (premarket)
value READ from provenance — it is NEVER recomputed at verdict time (which would mix post-scan data into a
pre-scan regime). This pure core only consumes a caller-supplied ``day_breadth`` map; the runner that
sources it from ``provenance.market_regime`` is the deferred wiring.

DEFERRED (small-T no-op, 원칙 D): the live runner (read provenance.market_regime per file) + promotion
(this needs MANY distinct trading days to identify — heavily data-gated; below ``min_days`` p is None).
"""
from __future__ import annotations

import itertools
import random
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import get_args

from stockbot.learning.information_coefficient import spearman_ic
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord
from stockbot.market_data.market_context.market_breadth import BreadthHealth
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# Ordinal worst→best. Verified at import to cover EXACTLY the BreadthHealth Literal (원칙 A: SSOT-linked,
# fails loudly if market_breadth adds/renames a level).
_BREADTH_ORDINAL: dict[str, int] = {
    "DETERIORATING": 0,
    "WEAK": 1,
    "NORMAL": 2,
    "STRONG": 3,
}
_EXACT_MAX_DAYS = 8           # n! enumeration up to 8! = 40320; beyond → seeded Monte-Carlo
_MC_SAMPLES = 20000
_MC_SEED = 0

if set(_BREADTH_ORDINAL) != set(get_args(BreadthHealth)):   # SSOT guard at import
    raise RuntimeError(
        f"_BREADTH_ORDINAL {sorted(_BREADTH_ORDINAL)} != BreadthHealth {sorted(get_args(BreadthHealth))}"
    )

_BREADTH_CAVEATS: tuple[str, ...] = (
    "DAY is the unit (NOT the candidate): breadth is one market-wide value per day, so within-day "
    "outcomes are correlated and the effective N is the number of DAYS. The permutation null shuffles "
    "whole days — measuring breadth per-candidate would be the day-clustered anti-conservative error.",
    "regime / EXPOSURE-timing, NOT stock selection: this asks whether a market-wide regime predicts the "
    "accepted cohort's AGGREGATE forward edge — a 'when to be exposed' signal, not a 'which stock' one. "
    "A positive result argues for regime-gated exposure, never for picking a specific name.",
    "look-ahead-safe by construction: the breadth label is the SCAN-TIME (premarket) value read from "
    "provenance.market_regime — never recomputed at verdict time (RG-M1 Codex caveat).",
    "heavily data-gated: each day is ONE observation, so identification needs MANY distinct trading days "
    "(below min_days, p_value is None — un-identifiable, NOT a null result).",
    "screening only: significant != proven edge. Promotion to regime-gated weighting requires the full "
    "원칙-G gate (cohort DSR/purged-PBO + >=2 disjoint-cohort probation); family stays empty until then. "
    "Breadth metric (4-level health) and bucketing are owner-tunable defaults, not tuned parameters.",
)


@dataclass(frozen=True)
class BreadthBucketRow:
    """One breadth level's day-aggregated forward outcomes (descriptive)."""

    breadth: str
    ordinal: int
    n_days: int
    total_hits: int
    total_known: int
    pooled_rate: float | None      # total_hits / total_known (candidate-weighted, descriptive)
    mean_day_rate: float | None    # unweighted mean of the per-day hit-rates (the test's unit)


@dataclass(frozen=True)
class BreadthEdgeReport:
    label: str
    n_days: int                    # days with a known breadth label AND >=1 known outcome
    spearman_rho: float | None     # breadth-ordinal vs day-hit-rate monotone association (None if undef)
    p_value: float | None          # one-sided permutation P(rho_perm >= rho_obs); None below floor / undef
    p_method: str                  # "exact" | "monte_carlo:N" | "unidentifiable"
    buckets: tuple[BreadthBucketRow, ...]
    n_dropped_no_breadth: int      # days whose breadth label was missing / unrecognized
    n_dropped_no_outcome: int      # days with a breadth label but no known forward outcome
    min_days: int
    git_shas: tuple[str, ...]
    caveats: tuple[str, ...] = _BREADTH_CAVEATS

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "n_days": self.n_days,
            "spearman_rho": self.spearman_rho,
            "p_value": self.p_value,
            "p_method": self.p_method,
            "buckets": [
                {
                    "breadth": b.breadth, "ordinal": b.ordinal, "n_days": b.n_days,
                    "total_hits": b.total_hits, "total_known": b.total_known,
                    "pooled_rate": b.pooled_rate, "mean_day_rate": b.mean_day_rate,
                }
                for b in self.buckets
            ],
            "n_dropped_no_breadth": self.n_dropped_no_breadth,
            "n_dropped_no_outcome": self.n_dropped_no_outcome,
            "min_days": self.min_days,
            "git_shas": list(self.git_shas),
            "caveats": list(self.caveats),
        }


def _permutation_p(ordinals: list[int], day_rates: list[float], rho_obs: float) -> tuple[float, str]:
    """One-sided P(rho_perm >= rho_obs) under the day-level null (shuffle breadth labels across days).

    Exact (enumerate all n! label arrangements) for few days — the observed arrangement is included, so
    p >= 1/n! (never 0). Seeded Monte-Carlo beyond (add-one smoothed). Both fully reproducible.
    """
    n = len(ordinals)
    # tiny tolerance so the observed permutation counts itself despite float recomputation noise.
    tol = 1e-12
    if n <= _EXACT_MAX_DAYS:
        total = 0
        ge = 0
        for perm in itertools.permutations(ordinals):
            r = spearman_ic(list(perm), day_rates)
            total += 1
            if r is not None and r >= rho_obs - tol:
                ge += 1
        return ge / total, "exact"
    rng = random.Random(_MC_SEED)
    pool = list(ordinals)
    ge = 0
    for _ in range(_MC_SAMPLES):
        rng.shuffle(pool)
        r = spearman_ic(pool, day_rates)
        if r is not None and r >= rho_obs - tol:
            ge += 1
    return (ge + 1) / (_MC_SAMPLES + 1), f"monte_carlo:{_MC_SAMPLES}"


def measure_breadth_edge(
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    day_breadth: Mapping[str, str | None],
    *,
    min_days: int = 5,
    label: str = "market-breadth regime edge (between-day)",
) -> BreadthEdgeReport:
    """``run_tag_verdicts`` pairs + per-forward_date breadth labels → between-day breadth edge.

    ``day_breadth`` maps forward_date (YYYYMMDD) → the SCAN-TIME breadth health label (from
    provenance.market_regime; caller-sourced, never recomputed). Pure / trade-inert (family empty, 원칙 G).
    """
    if not (isinstance(min_days, int) and not isinstance(min_days, bool) and min_days >= 2):
        raise ValueError(f"min_days must be an int >= 2, got {min_days!r}")

    # 1) dedup by (forward_date, symbol) BEFORE aggregating — a symbol appearing in two premarket scan
    # files is ONE observation sharing the IDENTICAL forward outcome (same look-ahead-safe rationale as
    # tag_day_stratified._collapse_observations); counting it twice would inflate that day's hit-rate
    # (Codex /codex-quant D). Resolve to the first KNOWN hit (an early unknown is upgraded by a later
    # known one — order-independent since all known same-day outcomes are equal by construction).
    resolved: dict[tuple[str, str], bool | None] = {}
    git_shas: set[str] = set()
    for rec, hit in pairs:
        if rec.git_sha:
            git_shas.add(str(rec.git_sha))
        key = (rec.forward_date, rec.symbol)
        if key not in resolved or (resolved[key] is None and hit is not None):
            resolved[key] = hit

    # per-day known-outcome aggregation (drop unknown forward; the day is the unit).
    by_date_hits: dict[str, int] = defaultdict(int)
    by_date_known: dict[str, int] = defaultdict(int)
    for (date, _symbol), hit in resolved.items():
        if hit is None:
            continue
        by_date_known[date] += 1
        if hit:
            by_date_hits[date] += 1

    # 2) keep days with BOTH a recognized breadth label and >=1 known outcome.
    all_dates = set(by_date_known) | {d for d, b in day_breadth.items() if b}
    no_breadth = no_outcome = 0
    days: list[tuple[str, int, int, float]] = []  # (date, ordinal, hits, known) sorted later
    for date in all_dates:
        ordinal = _BREADTH_ORDINAL.get(str(day_breadth.get(date) or ""))
        known = by_date_known.get(date, 0)
        if ordinal is None:
            if known > 0:
                no_breadth += 1
            continue
        if known == 0:
            no_outcome += 1
            continue
        days.append((date, ordinal, by_date_hits.get(date, 0), known))
    days.sort()

    # 3) per-bucket descriptives.
    bucket_days: dict[str, list[float]] = defaultdict(list)
    bucket_hits: dict[str, int] = defaultdict(int)
    bucket_known: dict[str, int] = defaultdict(int)
    ordinals: list[int] = []
    day_rates: list[float] = []
    for _date, ordinal, hits, known in days:
        rate = hits / known
        ordinals.append(ordinal)
        day_rates.append(rate)
        # label back from ordinal (stable inverse — ordinals are unique per label)
        lbl = next(k for k, v in _BREADTH_ORDINAL.items() if v == ordinal)
        bucket_days[lbl].append(rate)
        bucket_hits[lbl] += hits
        bucket_known[lbl] += known

    buckets = tuple(
        BreadthBucketRow(
            breadth=lbl,
            ordinal=_BREADTH_ORDINAL[lbl],
            n_days=len(bucket_days[lbl]),
            total_hits=bucket_hits[lbl],
            total_known=bucket_known[lbl],
            pooled_rate=(bucket_hits[lbl] / bucket_known[lbl]) if bucket_known[lbl] else None,
            mean_day_rate=(sum(bucket_days[lbl]) / len(bucket_days[lbl])) if bucket_days[lbl] else None,
        )
        for lbl in sorted(_BREADTH_ORDINAL, key=_BREADTH_ORDINAL.get)
        if bucket_days[lbl]
    )

    # 4) association + day-level permutation significance.
    n_days = len(days)
    rho = spearman_ic([float(o) for o in ordinals], day_rates)
    p_value: float | None = None
    p_method = "unidentifiable"
    if rho is not None and n_days >= min_days:
        p_value, p_method = _permutation_p(ordinals, day_rates, rho)

    return BreadthEdgeReport(
        label=label,
        n_days=n_days,
        spearman_rho=rho,
        p_value=p_value,
        p_method=p_method,
        buckets=buckets,
        n_dropped_no_breadth=no_breadth,
        n_dropped_no_outcome=no_outcome,
        min_days=min_days,
        git_shas=tuple(sorted(git_shas)),
    )
