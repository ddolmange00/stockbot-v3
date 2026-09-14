"""Foreign/institutional supply-flow edge measurement (trade-inert) — pure core.

Priority ③ of the owner's measurement plan (IN-0005): *does 외인·기관 수급 (foreign/institutional
accumulation) actually predict forward edge, or is it just a plausible-looking signal?* It does NOT build
a "supply score" — it MEASURES whether each existing per-stock accumulation tag (signal_enrichment.flow)
carries forward edge, with the day-clustering confound removed, using the SAME exact stratified 2x2 method
proven for sector_cohort (shared core: tag_day_stratified.compute_tag_stratified).

PER_STOCK tags measured (foreign/institutional ACCUMULATION — bullish supply/demand; distribution / short
/ credit are SEPARATE axes, measurable by passing their tags but not in the default set):
  - FOREIGN_BROKER_NET_BUY        (broker_flow:   외국계 거래원 순매수)
  - FOREIGN_MEMBER_ACCUMULATION   (foreign_member: 외인 누적)
  - SUPPLY_FOREIGN_INST_STREAK    (supply_flow:   외인+기관 동반 순매수 streak)
  - SUPPLY_ACCELERATING           (supply_flow:   수급 가속)

Each tag is measured INDEPENDENTLY (a symbol can carry one without the others), treatment = candidates
carrying that tag vs SAME-DAY other-accepted control, stratified per forward_date. Pure / trade-inert
(family stays empty; promotion needs the full 원칙-G gate — see caveats).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.learning.measurement.reject_tracker.tag_day_stratified import compute_tag_stratified
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord
from stockbot.learning.stratified_test import DEFAULT_MIN_INFORMATIVE_STRATA
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.enrich.flow import (
    TAG_FOREIGN_BROKER_NET_BUY,
    TAG_FOREIGN_MEMBER_ACCUM,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
)

log = get_logger(__name__)

# foreign/institutional ACCUMULATION tags (bullish 수급). Distribution/short/credit are separate axes.
DEFAULT_FLOW_TAGS: tuple[str, ...] = (
    TAG_FOREIGN_BROKER_NET_BUY,
    TAG_FOREIGN_MEMBER_ACCUM,
    TAG_SUPPLY_STREAK,
    TAG_SUPPLY_ACCEL,
)

# tag → the upstream enrich engine that produces it (signal_enrichment.flow engine_name) — for an honest
# "which provider is unwired" warning when a tag never appears.
_TAG_PROVIDER: dict[str, str] = {
    TAG_FOREIGN_BROKER_NET_BUY: "broker_flow",
    TAG_FOREIGN_MEMBER_ACCUM: "foreign_member",
    TAG_SUPPLY_STREAK: "supply_flow",
    TAG_SUPPLY_ACCEL: "supply_flow",
}

# The day-clustering confound is REMOVED by stratification (whole-market regime), and the circular
# pooled-baseline confound is structurally absent (direct treatment-vs-control). What remains is the
# test's own honest limits — note the foreign-flow-SPECIFIC residual clustering — plus the 원칙-G gate.
_FLOW_CAVEATS: tuple[str, ...] = (
    "within-accepted differential, NOT universe edge: the control group is OTHER same-day ACCEPTED "
    "candidates (themselves scan-funnel survivors). A positive result means the flow tag out-performs its "
    "accepted peers on the same day — NOT that it beats the un-scanned universe.",
    "MARGINAL per-tag test (1-vs-rest), NOT multivariate: each tag is measured against 'not carrying it', "
    "so a tag's lift may be borrowed from a co-firing tag (the flow tags overlap on the same names). The "
    "per-tag p-values are NOT independent of each other and are NOT 'effect of X controlling for Y' "
    "(Codex /codex-quant B).",
    "day-clustering CORRECTED: per-forward_date stratification removes the within-day market-regime "
    "confound that makes a pooled binomial lift anti-conservative. Only days with a within-day "
    "treatment-vs-control contrast contribute; flat days (no control, or all-hit/all-miss) drop out.",
    "residual non-independence (foreign-flow specific, Codex /codex-quant D) — TWO sources the "
    "stratification does NOT remove: (1) ROTATION — foreign/institutional money moves by SECTOR/THEME, so "
    "on a rotation day many same-theme names carry the tag and co-move; (2) PERSISTENCE — these tags come "
    "from TRAILING multi-day accumulation/streak windows, so the same stock carries the tag across "
    "ADJACENT forward_dates (overlapping treatment episodes, serial autocorrelation). Both push the "
    "effective sample size toward flow-episodes / theme-days rather than day-stock rows, so a tiny p from "
    "few episodes overstates significance. The >=2 DISJOINT-cohort probation below is the real guard.",
    "look-ahead basis: safety relies on BOTH the loader premarket gate (candidate file created < 09:00 "
    "KST, tag_verdict.py) AND the upstream provider computing the flow window from sessions <= the prior "
    "close. The premarket gate makes current-day flow structurally unavailable; the provider's window "
    "basis must hold when the KRX authed feed is wired (Monday-gated).",
    "measurement-gap heuristic, not proof: all_days_zero_treatment=True means NO accepted candidate "
    "carried this flow tag on any measured day — usually an unwired upstream provider (KRX authed feed is "
    "Monday-gated), but possibly a genuine (rare) sample. Read it as 'check the provider', NEVER as 'no "
    "edge'. (It also can't fire when there is no measurement at all — then n_days=0.)",
    "screening only: significant != proven edge. Promotion requires cohort DSR/purged-PBO + >=2 "
    "disjoint-cohort probation + F2 held-out (deferred); family stays empty until then (원칙 G).",
)


@dataclass(frozen=True)
class FlowStratifiedReport:
    """One foreign/institutional flow tag's within-accepted, day-stratified edge (a SCREENING flag)."""

    label: str
    treatment_tag: str
    provider: str                 # upstream enrich engine (signal_enrichment.flow engine_name)
    n_days: int
    n_informative: int
    n_dropped_no_treatment: int
    n_dropped_no_control: int
    n_dropped_zero_variance: int
    treat_n: int
    treat_hits: int
    control_n: int
    control_hits: int
    pooled_treat_rate: float | None
    pooled_control_rate: float | None
    odds_ratio_mh: float | None
    p_value: float | None
    flow_share_by_day: tuple[tuple[str, float], ...]   # (forward_date, tag-carrying fraction) sorted
    all_days_zero_treatment: bool
    n_unknown_forward: int
    n_dedup_collisions: int
    git_shas: tuple[str, ...]
    min_informative_strata: int
    caveats: tuple[str, ...] = _FLOW_CAVEATS

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "treatment_tag": self.treatment_tag,
            "provider": self.provider,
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
            "flow_share_by_day": [list(x) for x in self.flow_share_by_day],
            "all_days_zero_treatment": self.all_days_zero_treatment,
            "n_unknown_forward": self.n_unknown_forward,
            "n_dedup_collisions": self.n_dedup_collisions,
            "git_shas": list(self.git_shas),
            "min_informative_strata": self.min_informative_strata,
            "caveats": list(self.caveats),
        }


def measure_flow_edge(
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    *,
    tags: Sequence[str] = DEFAULT_FLOW_TAGS,
    min_informative_strata: int = DEFAULT_MIN_INFORMATIVE_STRATA,
) -> tuple[FlowStratifiedReport, ...]:
    """``run_tag_verdicts`` pairs → one day-stratified edge report PER foreign/institutional flow tag.

    Each tag is measured independently (treatment=tag-carrying vs same-day other-accepted), reusing the
    shared ``compute_tag_stratified`` core (exact conditional CMH). Returns reports in ``tags`` order.
    Pure / trade-inert (family empty, 원칙 G).
    """
    reports: list[FlowStratifiedReport] = []
    for tag in tags:
        res = compute_tag_stratified(
            pairs, treatment_tag=tag, min_informative_strata=min_informative_strata
        )
        provider = _TAG_PROVIDER.get(tag, "unknown")
        if res.all_days_zero_treatment:
            log.warning(
                "flow_cohort[%s]: no candidate carried %s on any of %d measured day(s) — upstream "
                "provider %r is likely unwired (heuristic; KRX authed feed is Monday-gated). Reading as "
                "'check the provider', not 'no edge'.", tag, tag, res.n_days, provider,
            )
        reports.append(
            FlowStratifiedReport(
                label=f"{tag} within-accepted (day-stratified)",
                treatment_tag=tag,
                provider=provider,
                n_days=res.n_days,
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
                flow_share_by_day=res.share_by_day,
                all_days_zero_treatment=res.all_days_zero_treatment,
                n_unknown_forward=res.n_unknown_forward,
                n_dedup_collisions=res.n_dedup_collisions,
                git_shas=res.git_shas,
                min_informative_strata=res.min_informative_strata,
            )
        )
    return tuple(reports)
