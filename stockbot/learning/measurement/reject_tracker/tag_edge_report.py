"""Multi-tag, FDR-controlled, day-stratified edge report (trade-inert) — pure core.

Realizes the owner's "edge table" (IN-0005): measure each REGISTERED per-stock signal tag's forward edge
at once (the signal_unit_registry family — NOT every conceivable tag; the non-``_DETECTED`` specialist
signals are a documented deferral there) and surface which ones actually out-perform their same-day peers
— instead of hand-weighting a plausible-looking score (the AUC-0.49 trap). It is the DAY-CLUSTERING-
CORRECT, FDR-CONTROLLED upgrade of ``tag_verdict.build_tag_report``:
  - tag_verdict: per-tag hit-rate lift vs the pooled rate, screened by a one-sided BINOMIAL p (anti-
    conservative under day-clustering, which build_tag_report itself flags) then BHY across tags.
  - this:        per-tag WITHIN-DAY STRATIFIED p (compute_tag_stratified — the day-clustering confound is
    removed) then BHY across tags. Same multiple-testing rigor, sound per-tag p.

Each registered PER_STOCK tag (signal_unit_registry) is measured independently via the shared stratified
core; the tags with a computable stratified p form the FDR family (BHY q-values, dependence-robust — one
candidate fires many tags). A tag is ``significant`` iff its q <= fdr_level — the ONLY kind that should
ever earn ranking weight (원칙 G; raw lift alone chases noise). Pure / trade-inert (family stays empty).

ONE-SIDED (upside): the stratified p tests "did carrying this tag predict reaching the upside threshold
MORE than same-day peers" — long-side edge, consistent with the whole reject_tracker/verdict framework.
A bearish/risk tag (e.g. *_LAGGING, *_DISTRIBUTION, FUND_QUALITY_WEAK) correctly shows NO upside edge
(high p); confirming it predicts UNDER-performance is a separate lower-tail measurement (not done here).
Direction is read from ``edge`` (the MH risk difference) — NOT the naive pooled rates, which can
sign-reverse via Simpson's paradox (see caveats / Codex /codex-quant C).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.learning.measurement.reject_tracker.signal_unit_registry import (
    PER_STOCK_TAGS,
    family_of,
)
from stockbot.learning.measurement.reject_tracker.tag_day_stratified import compute_tag_stratified
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord
from stockbot.learning.multiple_testing import bhy_qvalues
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_EDGE_CAVEATS: tuple[str, ...] = (
    "day-clustering-correct: each tag's p is from a per-forward_date within-day stratified 2x2 (tag vs "
    "same-day other-accepted), so a strong correlated day cannot inflate it — the upgrade over the "
    "binomial lift in tag_verdict.",
    "FDR across the tag family: q-values control false discoveries over ALL simultaneously-tested tags "
    "(BHY, dependence-robust — one candidate fires many tags). Only tags with a COMPUTABLE stratified p "
    "enter the family; un-identifiable tags (too few informative days) are reported with q=None, never "
    "counted as tested.",
    "within-accepted differential, NOT universe edge: control = same-day OTHER ACCEPTED candidates "
    "(scan-funnel survivors). A positive edge means the tag beats its accepted peers that day, not the "
    "un-scanned universe.",
    "one-sided UPSIDE test: bearish/risk tags correctly show no upside edge (high p); proving they "
    "predict UNDER-performance needs a separate lower-tail measurement. Read direction from ``edge`` "
    "(the MH risk difference), not from significance alone.",
    "effect size vs descriptives (Codex /codex-quant C): ``edge`` = the MH stratum-weighted risk "
    "difference, whose sign is GUARANTEED to match a significant p (its numerator IS the test's centered "
    "statistic). The ``pooled_*_rate`` fields are NAIVE descriptives over ALL non-empty strata and CAN "
    "sign-reverse against the test — via dropped no-treatment/no-control/flat days, OR Simpson's paradox "
    "(differing per-stratum base rates). Read the tested effect from ``edge`` / ``odds_ratio_mh``, never "
    "from the pooled rates.",
    "residual non-independence per tag (NOT removed by stratification): within-day sector/theme "
    "co-movement and across-day persistence (trailing-window tags re-fire on the same name) push the "
    "effective N below the row count — see sector_cohort / flow_cohort for the per-domain detail.",
    "screening only: significant != proven edge. Promotion to ranking weight requires cohort "
    "DSR/purged-PBO + >=2 disjoint-cohort probation + F2 held-out (deferred); family stays empty until "
    "then (원칙 G).",
)


@dataclass(frozen=True)
class TagEdgeRow:
    """One tag's day-stratified, FDR-screened edge vs same-day accepted peers (a SCREENING flag)."""

    tag: str
    family: str
    n_days: int                   # forward_date strata with >=1 known-outcome observation
    n_informative: int            # days with within-day treatment-vs-control contrast
    treat_n: int
    treat_hits: int
    control_n: int
    control_hits: int
    pooled_treat_rate: float | None    # naive, over ALL non-empty strata (DESCRIPTIVE only)
    pooled_control_rate: float | None
    edge: float | None            # = risk_diff_mh: the MH stratum-weighted risk difference. Its sign is
                                  # GUARANTEED to agree with a significant p (its numerator IS the test's
                                  # centered statistic Σaᵢ-ΣE[aᵢ]), so — unlike a pooled rate difference —
                                  # it cannot reverse via dropped strata OR Simpson's paradox (Codex
                                  # /codex-quant C). >0 = tag out-performs peers. None if no informative day.
    odds_ratio_mh: float | None
    p_value: float | None         # within-day stratified one-sided (upside) p; None = un-identifiable
    q_value: float | None         # BHY across the computable-p tag family; None if p is None
    significant: bool             # q_value is not None and q_value <= fdr_level
    all_days_zero_treatment: bool # tag never appeared (likely an unwired producer) — see caveats

    def to_dict(self) -> dict:
        return {
            "tag": self.tag,
            "family": self.family,
            "n_days": self.n_days,
            "n_informative": self.n_informative,
            "treat_n": self.treat_n,
            "treat_hits": self.treat_hits,
            "control_n": self.control_n,
            "control_hits": self.control_hits,
            "pooled_treat_rate": self.pooled_treat_rate,
            "pooled_control_rate": self.pooled_control_rate,
            "edge": self.edge,
            "odds_ratio_mh": self.odds_ratio_mh,
            "p_value": self.p_value,
            "q_value": self.q_value,
            "significant": self.significant,
            "all_days_zero_treatment": self.all_days_zero_treatment,
        }


@dataclass(frozen=True)
class TagEdgeReport:
    label: str
    fdr_method: str
    fdr_level: float
    n_tags: int                   # tags measured (len of the input tag set)
    n_tags_in_fdr_family: int     # tags with a computable stratified p (entered BHY)
    n_significant: int            # tags with q <= fdr_level
    rows: tuple[TagEdgeRow, ...]  # significant-first, then by edge desc, then tag (deterministic)
    git_shas: tuple[str, ...]
    caveats: tuple[str, ...] = _EDGE_CAVEATS

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "fdr_method": self.fdr_method,
            "fdr_level": self.fdr_level,
            "n_tags": self.n_tags,
            "n_tags_in_fdr_family": self.n_tags_in_fdr_family,
            "n_significant": self.n_significant,
            "rows": [r.to_dict() for r in self.rows],
            "git_shas": list(self.git_shas),
            "caveats": list(self.caveats),
        }


def _sort_key(row: TagEdgeRow) -> tuple:
    # significant first; then larger edge first (None edge last); then tag for determinism.
    return (0 if row.significant else 1, -(row.edge if row.edge is not None else -1e9), row.tag)


def measure_tag_edges(
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    *,
    tags: Sequence[str] = PER_STOCK_TAGS,
    min_informative_strata: int = 2,
    fdr_level: float = 0.10,
    fdr_method: str = "bhy",
    label: str = "per-stock tag edge (day-stratified, FDR-controlled)",
) -> TagEdgeReport:
    """``run_tag_verdicts`` pairs → one day-stratified, FDR-screened edge row per PER_STOCK tag.

    Each tag is measured by the shared ``compute_tag_stratified`` core (exact conditional CMH). Tags with a
    computable stratified p form the FDR family (BHY across them). Pure / trade-inert (family empty, 원칙 G).
    """
    if fdr_method != "bhy":
        # only BHY is wired (dependence-robust, the honest default for co-firing tags); reject silently-
        # wrong methods loudly rather than mis-reporting q-values.
        raise ValueError(f"fdr_method must be 'bhy' (got {fdr_method!r})")
    if not (0.0 < fdr_level < 0.5):
        # < 0.5 is not arbitrary: it makes `significant` ⟹ edge > 0. A negative-edge tag has a one-sided
        # upside p > 0.5, hence q > 0.5, so it can NEVER be flagged significant below this bound — closing
        # the "fdr_level=1.0 ⇒ everything significant" footgun (Codex /codex-quant). Real FDR levels are
        # 0.01-0.20 anyway; above 0.5 means accepting a majority of false discoveries (never sensible).
        raise ValueError(f"fdr_level must be in (0, 0.5) (got {fdr_level!r})")

    # 1) per-tag stratified result (de-dup the tag set, preserve first-seen order).
    seen: set[str] = set()
    ordered_tags = [t for t in tags if not (t in seen or seen.add(t))]
    results = {
        tag: compute_tag_stratified(
            pairs, treatment_tag=tag, min_informative_strata=min_informative_strata
        )
        for tag in ordered_tags
    }

    # 2) FDR family = tags with a computable stratified p. BHY q-values, mapped back by tag.
    fdr_tags = [t for t in ordered_tags if results[t].p_value is not None]
    qvals = bhy_qvalues([results[t].p_value for t in fdr_tags])
    q_by_tag = dict(zip(fdr_tags, qvals, strict=True))  # bhy returns one q per input p

    # 3) rows.
    git_shas: set[str] = set()
    rows: list[TagEdgeRow] = []
    for tag in ordered_tags:
        res = results[tag]
        git_shas.update(res.git_shas)
        tr, cr = res.pooled_treat_rate, res.pooled_control_rate  # naive all-strata (descriptive)
        # effect size = MH stratum-weighted risk difference: sign-consistent with the test (its numerator
        # is the test's centered statistic), so it cannot reverse via dropped strata or Simpson (Codex C).
        edge = res.risk_diff_mh
        q = q_by_tag.get(tag)  # None if tag not in FDR family
        rows.append(
            TagEdgeRow(
                tag=tag,
                family=family_of(tag),
                n_days=res.n_days,
                n_informative=res.n_informative,
                treat_n=res.treat_n,
                treat_hits=res.treat_hits,
                control_n=res.control_n,
                control_hits=res.control_hits,
                pooled_treat_rate=tr,
                pooled_control_rate=cr,
                edge=edge,
                odds_ratio_mh=res.odds_ratio_mh,
                p_value=res.p_value,
                q_value=q,
                significant=(q is not None and q <= fdr_level),
                all_days_zero_treatment=res.all_days_zero_treatment,
            )
        )

    rows.sort(key=_sort_key)
    n_significant = sum(1 for r in rows if r.significant)
    return TagEdgeReport(
        label=label,
        fdr_method=fdr_method,
        fdr_level=fdr_level,
        n_tags=len(ordered_tags),
        n_tags_in_fdr_family=len(fdr_tags),
        n_significant=n_significant,
        rows=tuple(rows),
        git_shas=tuple(sorted(git_shas)),
    )
